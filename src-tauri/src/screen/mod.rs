//! The isolated, app-owned panel is the only place where the user can
//! select a source. The remote document never sees titles or handles.
mod audio;
mod monitor;
mod options;
mod paint;
mod pixels;
#[cfg(test)]
mod preview;
mod readback;
mod scale;
mod sources;
mod windows;
use self::audio::AudioReader;
use self::monitor::Reader;
use self::sources::Target;
use ::windows::{
  Graphics::Capture::GraphicsCaptureSession,
  Win32::{
    Foundation::HANDLE,
    System::{
      Memory::{FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, UnmapViewOfFile},
      WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
  },
  core::{HSTRING, Interface, PWSTR},
};
use std::{
  sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc::{self, Receiver, SyncSender, TrySendError},
  },
  time::{Duration, Instant},
};
use tauri::{Manager, WebviewWindow};
use tokio::sync::oneshot;
use webview2_com::Microsoft::Web::WebView2::Win32::{
  COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY, ICoreWebView2_17, ICoreWebView2Environment12,
};

type Main = WebviewWindow<crate::Runtime>;
type Reply<T> = Result<T, &'static str>;
type FrameInfo = (u32, u32, i32);
type Response = tauri::ipc::Response;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FrameRate(u32);

impl FrameRate {
  fn new(fps: u32) -> Reply<Self> {
    match fps {
      15 | 30 | 60 | 120 => Ok(Self(fps)),
      _ => Err("request"),
    }
  }

  fn interval(self) -> Duration {
    Duration::from_secs_f64(1.0 / self.0 as f64)
  }

  fn update(&mut self, requested: Option<Self>) -> bool {
    if let Some(rate) = requested
      && *self != rate
    {
      *self = rate;
      return true;
    }
    false
  }
}

struct Frame {
  raw: bool,
  fps: Option<FrameRate>,
  resolution: Option<u32>,
  refresh: bool,
  reply: oneshot::Sender<Reply<Response>>,
}
// Keep a failing request alive until the worker has released its resources
// and reservation. A retry in the JS rejection handler can then start at once.
struct Replies {
  choice: Option<oneshot::Sender<Reply<Choice>>>,
  frame: Option<oneshot::Sender<Reply<Response>>>,
}
#[derive(Clone, Copy, serde::Serialize)]
pub struct Choice {
  resolution: u32,
  fps: u32,
  sound: bool,
  shared: bool,
  desktop: bool,
  #[serde(skip)]
  filter_discord: bool,
  #[serde(skip)]
  application_only: bool,
  #[serde(skip)]
  light: bool,
}
// One second of interleaved stereo PCM16 at 48 kHz. Only allocate the
// extra space after explicit native confirmation for this share.
const AUDIO_BYTES: usize = 48_000 * 2 * 2;
const IDLE: Duration = Duration::from_secs(5);
const REPLACE_AFTER: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
  Choosing(Instant),
  Selected,
  Starting,
  Live,
}

impl Phase {
  fn owns_reader(self) -> bool {
    matches!(self, Self::Starting | Self::Live)
  }
}

struct Session {
  // The client UUID routes IPC. The private key identifies exactly one
  // worker and its panel, even if a document reuses a previous UUID.
  id: String,
  key: String,
  phase: Phase,
  sender: Option<SyncSender<Frame>>,
  muted: bool,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

impl Session {
  fn allow_next(&self, id: &str, now: Instant) -> Reply<()> {
    match self.phase {
      Phase::Live if self.sender.is_some() => Err("busy"),
      Phase::Choosing(start)
        if self.id != id && now.saturating_duration_since(start) > REPLACE_AFTER =>
      {
        Ok(())
      }
      _ => Err("pending"),
    }
  }

  fn stop(slot: &mut Option<Self>, id: Option<&str>) {
    if let Some(session) = slot.as_mut()
      && id.is_none_or(|id| id == session.id)
    {
      // Disconnecting wakes the worker. Once reader construction has begun
      // only that worker may free the slot, after closing the device.
      session.sender.take();
      if !session.phase.owns_reader() {
        *slot = None;
      }
    }
  }

  fn release(slot: &mut Option<Self>, key: &str) {
    slot.take_if(|session| session.key == key);
  }

  fn advance(&mut self, key: &str, phase: Phase) -> Reply<()> {
    if self.key != key || self.sender.is_none() {
      return Err("cancelled");
    }
    if !matches!(
      (self.phase, phase),
      (Phase::Choosing(_), Phase::Selected)
        | (Phase::Selected, Phase::Starting)
        | (Phase::Starting, Phase::Live)
    ) {
      return Err("closed");
    }
    self.phase = phase;
    Ok(())
  }

  fn queue(&self, frame: Frame) -> Reply<()> {
    if matches!(self.phase, Phase::Choosing(_)) {
      return Err("closed");
    }
    self
      .sender
      .as_ref()
      .ok_or("closed")?
      .try_send(frame)
      .map_err(|error| match error {
        TrySendError::Disconnected(_) => "closed",
        TrySendError::Full(_) => "transport",
      })
  }
}

pub fn busy() -> bool {
  SESSION.lock().map_or(true, |session| session.is_some())
}

pub fn stop_active() {
  if let Ok(mut slot) = SESSION.lock() {
    Session::stop(&mut slot, None);
  }
}

fn advance(key: &str, phase: Phase) -> Reply<()> {
  let mut slot = SESSION.lock().map_err(|_| "closed")?;
  slot.as_mut().ok_or("cancelled")?.advance(key, phase)
}

struct Lease {
  key: String,
  id: String,
}

impl Drop for Lease {
  fn drop(&mut self) {
    // A superseded panel never owned the tray. Starting/Live cannot be
    // displaced, so reset their indicators before releasing the slot and
    // without holding the session mutex across UI dispatch.
    if SESSION.lock().is_ok_and(|slot| {
      slot
        .as_ref()
        .is_some_and(|s| s.key == self.key && s.phase.owns_reader())
    }) {
      crate::functionality::tray::set_pc_audio_active(false);
      crate::functionality::tray::set_screen_active(false);
    }
    if let Ok(mut slot) = SESSION.lock() {
      Session::release(&mut slot, &self.key);
    }
  }
}

fn trusted(label: &str, url: &tauri::Url) -> bool {
  label == "main"
    && url.scheme() == "https"
    && url.port().is_none()
    && matches!(
      url.host_str(),
      Some("discord.com" | "ptb.discord.com" | "canary.discord.com")
    )
}

fn authorize(window: &Main) -> Reply<()> {
  window
    .url()
    .ok()
    .filter(|url| trusted(window.label(), url))
    .map(|_| ())
    .ok_or("origin")
}

fn capacity(w: i32, h: i32) -> Reply<usize> {
  if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || w * h > 8192 * 4320 {
    return Err("size");
  }
  Ok(w as usize * h as usize * 4)
}

fn valid_height(value: u32) -> bool {
  matches!(value, 0 | 480 | 720 | 1080 | 1440 | 2160)
}

// Called only with positive dimensions validated by capacity(). Match
// WebCodecs' display aspect ratio, including portrait and ultrawide sources.
fn output_size(
  input: ::windows::Graphics::SizeInt32,
  height: u32,
) -> ::windows::Graphics::SizeInt32 {
  if height == 0 || height >= input.Height as u32 {
    return input;
  }
  ::windows::Graphics::SizeInt32 {
    Width: ((input.Width * height as i32 + input.Height / 2) / input.Height).max(1),
    Height: height as i32,
  }
}

#[tauri::command]
pub fn rustcord_screen_supported(window: Main) -> bool {
  use ::windows::{
    Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW,
  };
  let mut info = OSVERSIONINFOW {
    dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
    ..Default::default()
  };
  // IsBorderRequired is available from 20348. On earlier runtimes retain
  // the existing WebView2 picker rather than offering an unusable choice.
  // SAFETY: RtlGetVersion writes to the initialized OSVERSIONINFOW above.
  window.label() == "main"
    && unsafe { RtlGetVersion(&mut info) }.is_ok()
    && info.dwBuildNumber >= 20348
    && GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

type Selection = (Target, Choice, Option<(u32, u64)>);

fn pick(window: &Main, id: &str, defaults: Choice) -> Reply<Selection> {
  authorize(window)?;
  let sources = sources::available()?;
  if sources.is_empty() {
    return Err("sources");
  }
  let (index, choice) = options::choose(window, id, &sources, defaults)?;
  // This transition and any competing replacement are serialized under
  // SESSION. Only the winner can resolve a source or start the reader.
  advance(id, Phase::Selected)?;
  authorize(window)?;
  if !active(id) {
    return Err("cancelled");
  }
  // Resolve only the source approved in the private panel, on the same
  // worker apartment as the reader. No cross-apartment picker operation.
  let source = sources.into_iter().nth(index).ok_or("selection")?;
  let mut choice = choice;
  let app = if choice.application_only && choice.sound {
    let identity = source.audio_identity();
    // An inaccessible process cannot authorize the PC mix.
    choice.sound = identity.is_some();
    identity
  } else {
    None
  };
  Ok((source.open()?, choice, app))
}

// Independent writable mapping of the read-only buffer posted to WebView2.
// The worker owns this view and never carries an apartment-bound COM object.
struct Mapping {
  address: usize,
  length: usize,
}
impl Mapping {
  fn bytes(&mut self) -> &mut [u8] {
    // SAFETY: MapViewOfFile mapped exactly length bytes and there is a
    // single producer. JS receives a separate read-only view and copies the
    // frame into VideoFrame before requesting the next write.
    unsafe { std::slice::from_raw_parts_mut(self.address as *mut u8, self.length) }
  }
}
impl Drop for Mapping {
  fn drop(&mut self) {
    self.bytes().fill(0);
    // SAFETY: successful MapViewOfFile is paired once, including error paths.
    unsafe {
      let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
        Value: self.address as _,
      });
    }
  }
}

fn share_buffer(window: &Main, lease: &Lease, length: usize, resize: bool) -> Reply<Mapping> {
  authorize(window)?;
  let (tx, rx) = mpsc::channel();
  let data = HSTRING::from(
    serde_json::json!({"rustcordScreen":lease.id, "rustcordResize":resize}).to_string(),
  );
  let key = lease.key.clone();
  window
    .with_webview(move |webview| {
      let post = || -> ::windows::core::Result<Mapping> {
        // SAFETY: all WebView2 interfaces stay in this UI apartment. The
        // handle is borrowed only while mapping, and only the main frame gets
        // the read-only view. Re-check the URL immediately before posting.
        unsafe {
          let view = webview
            .controller()
            .CoreWebView2()?
            .cast::<ICoreWebView2_17>()?;
          let mut source = PWSTR::null();
          view.Source(&mut source)?;
          let url = webview2_com::take_pwstr(source);
          if !active(&key) || !tauri::Url::parse(&url).is_ok_and(|url| trusted("main", &url)) {
            return Err(::windows::Win32::Foundation::E_ACCESSDENIED.into());
          }
          let env = view.Environment()?.cast::<ICoreWebView2Environment12>()?;
          let buffer = env.CreateSharedBuffer(length as u64)?;
          let mut handle = HANDLE::default();
          buffer.FileMappingHandle(&mut handle)?;
          let mapped = MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, length);
          if mapped.Value.is_null() {
            return Err(::windows::core::Error::from_thread());
          }
          let view_bytes = Mapping {
            address: mapped.Value as usize,
            length,
          };
          view.PostSharedBufferToScript(
            &buffer,
            COREWEBVIEW2_SHARED_BUFFER_ACCESS_READ_ONLY,
            &data,
          )?;
          Ok(view_bytes)
        }
      };
      let _ = tx.send(post().map_err(|e| {
        crate::log!("RustCord share buffer 0x{:08X}", e.code().0);
        "buffer"
      }));
    })
    .map_err(|_| "window")?;
  rx.recv_timeout(IDLE).map_err(|_| "window")?
}

struct Apartment;
impl Drop for Apartment {
  fn drop(&mut self) {
    // SAFETY: constructed only after successful RoInitialize on this thread.
    unsafe { RoUninitialize() };
  }
}

enum PcSound {
  Off,
  Pending {
    filter_discord: bool,
    app: Option<(u32, u64)>,
  },
  Live(AudioReader),
  Ended,
}

impl PcSound {
  fn end(&mut self, output: &mut [u8]) -> i32 {
    if !matches!(self, Self::Ended) {
      *self = Self::Ended;
      crate::functionality::tray::set_pc_audio_active(false);
      output.fill(0);
    }
    -1
  }

  // The reader is created only after the first usable image. An audio
  // failure or mute is final for this session and leaves video untouched.
  fn copy(&mut self, id: &str, output: &mut [u8], have_picture: bool) -> i32 {
    if matches!(self, Self::Off) || !have_picture {
      return 0;
    }
    if matches!(self, Self::Ended) {
      return -1;
    }
    if !audio_allowed(id) || output.len() != AUDIO_BYTES {
      return self.end(output);
    }
    if let Self::Pending {
      filter_discord,
      app,
    } = self
    {
      let Ok(reader) = AudioReader::new(id, *filter_discord, *app) else {
        return self.end(output);
      };
      *self = Self::Live(reader);
      if !audio_allowed(id) {
        return self.end(output);
      }
      crate::functionality::tray::set_pc_audio_active(true);
    }
    let Self::Live(reader) = self else {
      return -1;
    };
    match reader.read(output) {
      Ok(n) if n <= output.len() && n % 4 == 0 && audio_allowed(id) => n as i32,
      _ => self.end(output),
    }
  }
}

// If shared memory is unavailable, return only the active image and PCM
// bytes in a single binary response. Never send padding or previous samples.
fn packet(info: FrameInfo, video: &[u8], pcm: &[u8], source: Option<(u32, u32)>) -> Reply<Vec<u8>> {
  let (w, h, n) = info;
  let pixels = (w as usize)
    .checked_mul(h as usize)
    .and_then(|v| v.checked_mul(4))
    .ok_or("size")?;
  let pixels = video.get(..pixels).ok_or("size")?;
  let samples = pcm.get(..n.max(0) as usize).ok_or("size")?;
  let mut out = Vec::new();
  out
    .try_reserve_exact(12 + pixels.len() + samples.len() + if source.is_some() { 8 } else { 0 })
    .map_err(|_| "memory")?;
  out.extend_from_slice(&w.to_le_bytes());
  out.extend_from_slice(&h.to_le_bytes());
  out.extend_from_slice(&n.to_le_bytes());
  out.extend_from_slice(pixels);
  out.extend_from_slice(samples);
  if let Some((width, height)) = source {
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
  }
  Ok(out)
}

fn frame_error(e: ::windows::core::Error) -> &'static str {
  use ::windows::Win32::{
    Foundation::{E_ACCESSDENIED, E_BOUNDS, RO_E_CLOSED},
    Graphics::Dxgi::DXGI_ERROR_UNSUPPORTED,
  };
  crate::log!("RustCord share read 0x{:08X}", e.code().0);
  match e.code() {
    E_ACCESSDENIED => "denied",
    E_BOUNDS => "size",
    RO_E_CLOSED => "closed",
    DXGI_ERROR_UNSUPPORTED => "unsupported",
    _ => "read",
  }
}

// On a static source the video bytes stay valid until the buffer grows or
// a new image arrives. Reuse just those pixels, never the previous audio.
fn repeat_frame(last: Option<(u32, u32)>, refresh: bool, elapsed: Duration) -> Option<(u32, u32)> {
  last.filter(|_| refresh || elapsed >= Duration::from_secs(1))
}

// Absorb small consecutive resizes. A large jump (e.g. maximize) gets just
// the requested size. Stay within the same pixel budget as capacity().
fn grown_capacity(previous: usize, needed: usize) -> usize {
  needed.max(previous + previous / 8).min(8192 * 4320 * 4)
}

// Wait for a complete image at the smaller size and for resizing to stop.
// Avoid remapping for minor changes, or retrying failed allocations every poll.
#[derive(Default)]
struct Reclaim(Option<((u32, u32), Instant)>);

impl Reclaim {
  fn due(
    &mut self,
    now: Instant,
    allocated: usize,
    size: (u32, u32),
    last: Option<(u32, u32)>,
  ) -> bool {
    let needed = size.0 as usize * size.1 as usize * 4;
    let unused = allocated.saturating_sub(needed);
    if last != Some(size) || unused < 4 * 1024 * 1024 || unused < allocated.div_ceil(4) {
      self.0 = None;
      return false;
    }
    // Keep the existing fast path for large reductions. Wait longer for
    // intermediate sizes so the 12.5% growth allowance still absorbs drags.
    let delay = if needed <= allocated / 2 { 3 } else { 10 };
    if let Some((candidate, since)) = self.0
      && candidate == size
    {
      if now.saturating_duration_since(since) < Duration::from_secs(delay) {
        return false;
      }
      self.0 = None;
      return true;
    }
    self.0 = Some((size, now));
    false
  }
}

// A static source may never send another frame. Preserve just its current
// pixels, never the unused tail of the old buffer or any previous sound.
fn compact_frame(old: &[u8], new: &mut [u8], needed: usize) {
  new[..needed].copy_from_slice(&old[..needed]);
  new[needed..].fill(0);
}

fn serve(
  window: Main,
  lease: &Lease,
  defaults: Choice,
  frames: Receiver<Frame>,
  replies: &mut Replies,
) -> Reply<()> {
  let id = lease.key.as_str();
  // SAFETY: the worker is a fresh dedicated thread. All WinRT objects drop
  // before the apartment guard.
  unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| "runtime")?;
  let _apartment = Apartment;
  if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
    return Err("unsupported");
  }
  let (item, mut choice, app) = pick(&window, id, defaults)?;
  let mut fps = FrameRate::new(choice.fps)?;
  if !active(id) {
    return Err("closed");
  }
  // Only after validating the exact source. The optional Windows prompt
  // must finish before the WebView starts its first-frame timeout.
  let borderless = matches!(&item, Target::Item(_)) && windows::request_borderless(&window, id);
  if !active(id) {
    return Err("cancelled");
  }
  authorize(&window)?;
  // Show the local stop control for either borderless capture path.
  choice.desktop = borderless || matches!(&item, Target::Desktop(_));
  let size = item.size().map_err(|e| {
    crate::log!("RustCord share size 0x{:08X}", e.code().0);
    "size"
  })?;
  let mut video_len = capacity(size.Width, size.Height)?;
  let sound = choice.sound && audio_allowed(id);
  let extra = if sound { AUDIO_BYTES } else { 0 };
  let mut mapping = if choice.shared {
    match share_buffer(&window, lease, video_len + extra, false) {
      Ok(m) => Some(m),
      Err("buffer") => None,
      Err(reason) => return Err(reason),
    }
  } else {
    None
  };
  choice.shared = mapping.is_some();
  choice.sound = sound;
  let mut local = Vec::new();
  if mapping.is_none() {
    authorize(&window)?;
    local
      .try_reserve_exact(video_len + extra)
      .map_err(|_| "memory")?;
    local.resize(video_len + extra, 0u8);
  }
  if !active(id) {
    return Err("cancelled");
  }
  replies
    .choice
    .take()
    .ok_or("closed")?
    .send(Ok(choice))
    .map_err(|_| "closed")?;
  // No capture before both picker consent and the first request from the
  // same live document. A stopped consumer closes the session automatically.
  let first = frames.recv_timeout(IDLE).map_err(|_| "closed")?;
  let mut raw = first.raw;
  let mut refresh = first.refresh;
  let mut resolution = first.resolution.unwrap_or(choice.resolution);
  fps.update(first.fps);
  replies.frame = Some(first.reply);
  if replies.frame.as_ref().is_none_or(|tx| tx.is_closed()) {
    return Err("closed");
  }
  advance(id, Phase::Starting)?;
  let mut reader = match Reader::new(item, fps, borderless, id) {
    Ok(reader) => reader,
    Err(e) => {
      crate::log!("RustCord share device 0x{:08X}", e.code().0);
      let reason = if e.code() == ::windows::Win32::Foundation::RO_E_CLOSED {
        "closed"
      } else if e.code() == ::windows::Win32::Foundation::E_ACCESSDENIED {
        "denied"
      } else {
        "device"
      };
      return Err(reason);
    }
  };
  if !active(id) {
    return Err("closed");
  }
  crate::functionality::tray::set_screen_active(true);
  crate::window::background::communication_changed(window.app_handle(), true);
  let mut pc = if sound {
    PcSound::Pending {
      filter_discord: choice.filter_discord,
      app,
    }
  } else {
    PcSound::Off
  };
  let mut next = Instant::now();
  let mut last_frame = None;
  let mut last_source = None;
  let mut sent = next;
  let mut waiting_since = next;
  let mut live = false;
  let mut reclaim = Reclaim::default();
  loop {
    std::thread::sleep(next.saturating_duration_since(Instant::now()));
    let polled_at = Instant::now();
    if replies.frame.as_ref().is_none_or(|tx| tx.is_closed()) || !active(id) {
      return Err("closed");
    }
    // The size of the selected item can differ
    // from the very first image (restored or maximized window, DPI change).
    // Keep using shared memory on growth when the consumer supports it.
    // DXGI holds on to this very image while we prepare its destination.
    // The logical monitor rectangle need not match the texture in pixels.
    let size = reader.prepare(resolution).map_err(frame_error)?;
    let needed = capacity(size.Width, size.Height)?;
    let shrink = reclaim.due(
      polled_at,
      video_len,
      (size.Width as u32, size.Height as u32),
      last_source,
    );
    if needed > video_len || shrink {
      authorize(&window)?;
      let remap = mapping.is_some() && !raw;
      if !shrink {
        mapping = None;
        last_frame = None;
        last_source = None;
        // WGC can take another poll to deliver a complete resized image.
        waiting_since = Instant::now();
      }
      if remap {
        let length = if shrink {
          needed
        } else {
          grown_capacity(video_len, needed)
        } + extra;
        match share_buffer(&window, lease, length, true) {
          Ok(mut view) => {
            // The previous request handed its frame to the writer. JS will
            // not consume pixels from this mapping until the next reply.
            if let Some(old) = &mut mapping {
              compact_frame(old.bytes(), view.bytes(), needed);
            }
            // The event and IPC response may arrive in either order. The
            // next request can still opt into binary IPC on a lost event.
            mapping = Some(view);
            video_len = length - extra;
            replies
              .frame
              .take()
              .ok_or("closed")?
              .send(Ok(Response::new(format!("[0,0,0,{length}]"))))
              .map_err(|_| "closed")?;
            let request = frames.recv_timeout(IDLE).map_err(|_| "closed")?;
            replies.frame = Some(request.reply);
            raw = request.raw;
            resolution = request.resolution.unwrap_or(resolution);
            refresh = shrink || request.refresh;
            if fps.update(request.fps) {
              reader.set_fps(fps);
            }
            // No frame was read yet. DXGI still owns the pending image.
            continue;
          }
          Err("buffer") => (),
          Err(reason) => return Err(reason),
        }
      }
      if !shrink {
        choice.shared = false;
        video_len = needed;
        local
          .try_reserve_exact(video_len + extra - local.len())
          .map_err(|_| "memory")?;
        local.resize(video_len + extra, 0);
      } else if !remap {
        // If a smaller shared allocation failed, leave the original intact.
        // Binary replies can instead move to a smaller local backing store.
        let mut smaller = Vec::new();
        if smaller.try_reserve_exact(needed + extra).is_ok() {
          let old = mapping
            .as_mut()
            .map_or(local.as_mut_slice(), Mapping::bytes);
          smaller.extend_from_slice(&old[..needed]);
          smaller.resize(needed + extra, 0);
          mapping = None;
          local = smaller;
          video_len = needed;
          choice.shared = false;
        }
      }
    }
    let bytes = match &mut mapping {
      Some(view) => view.bytes(),
      None => local.as_mut_slice(),
    };
    let (video, audio) = bytes.split_at_mut(video_len);
    let frame = match reader.read(video, resolution) {
      Ok(Some(dims)) => {
        last_frame = Some(dims);
        last_source = Some((size.Width as u32, size.Height as u32));
        sent = Instant::now();
        Ok(dims)
      }
      Ok(None) if last_frame.is_none() && waiting_since.elapsed() >= IDLE => Err("timeout"),
      Ok(None) => match repeat_frame(last_frame, refresh, sent.elapsed()) {
        Some(dims) => {
          sent = Instant::now();
          Ok(dims)
        }
        None => Ok((0, 0)),
      },
      Err(e) => Err(frame_error(e)),
    };
    // Audio keeps flowing even when WGC has no new pixels to deliver.
    let frame = frame.and_then(|(w, h)| {
      let n = pc.copy(id, audio, last_frame.is_some());
      let original = last_source.filter(|&dims| w != 0 && dims != (w, h));
      if raw || !choice.shared {
        packet((w, h, n), video, audio, original).map(Response::new)
      } else if let Some((sw, sh)) = original {
        Ok(Response::new(format!("[{w},{h},{n},{sw},{sh}]")))
      } else {
        Ok(Response::new(format!("[{w},{h},{n}]")))
      }
    })?;
    if !active(id) {
      return Err("closed");
    }
    if !live && last_frame.is_some() {
      advance(id, Phase::Live)?;
      live = true;
    }
    replies
      .frame
      .take()
      .ok_or("closed")?
      .send(Ok(frame))
      .map_err(|_| "closed")?;
    let Ok(request) = frames.recv_timeout(IDLE) else {
      break;
    };
    raw = request.raw;
    refresh = request.refresh;
    if let Some(height) = request.resolution {
      refresh |= resolution != height;
      resolution = height;
    }
    replies.frame = Some(request.reply);
    if fps.update(request.fps) {
      reader.set_fps(fps);
      refresh = true;
    }
    // Measure from the previous poll so a higher rate takes effect on this
    // request and a repeated refresh cannot bypass the worker's rate limit.
    next = polled_at + fps.interval();
  }
  Ok(())
}

fn active(key: &str) -> bool {
  SESSION.lock().is_ok_and(|slot| {
    slot
      .as_ref()
      .is_some_and(|s| s.key == key && s.sender.is_some())
  })
}

fn audio_allowed(key: &str) -> bool {
  SESSION.lock().is_ok_and(|slot| {
    slot
      .as_ref()
      .is_some_and(|s| s.key == key && s.sender.is_some() && !s.muted)
  })
}

pub fn mute_active() {
  if let Ok(mut slot) = SESSION.lock()
    && let Some(s) = slot.as_mut()
  {
    s.muted = true;
  }
}

fn valid_request(id: &str, fps: u32) -> bool {
  FrameRate::new(fps).is_ok()
    && id.len() == 36
    && id.bytes().enumerate().all(|(i, b)| {
      if matches!(i, 8 | 13 | 18 | 23) {
        b == b'-'
      } else {
        b.is_ascii_hexdigit()
      }
    })
}

#[tauri::command]
pub async fn rustcord_screen_pick(
  window: Main,
  id: String,
  fps: u32,
  sound: Option<bool>,
  resolution: Option<u32>,
  shared: Option<bool>,
  light: Option<bool>,
) -> Reply<Choice> {
  if !valid_request(&id, fps) {
    return Err("request");
  }
  authorize(&window)?;
  let requested = sound.unwrap_or(false);
  let defaults = Choice {
    sound: requested,
    application_only: false,
    filter_discord: true,
    fps,
    shared: shared.unwrap_or(true),
    desktop: false,
    light: light.unwrap_or(false),
    resolution: resolution.filter(|&v| valid_height(v)).unwrap_or(0),
  };
  let (sender, frames) = mpsc::sync_channel(1);
  let (tx, rx) = oneshot::channel();
  let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed).to_string();
  {
    let mut slot = SESSION.lock().map_err(|_| "closed")?;
    let now = Instant::now();
    if let Some(current) = slot.as_ref() {
      current.allow_next(&id, now)?;
    }
    *slot = Some(Session {
      id: id.clone(),
      key: key.clone(),
      phase: Phase::Choosing(now),
      sender: Some(sender),
      muted: !requested,
    });
  }
  let lease = Lease { key, id };
  std::thread::Builder::new()
    .name("rustcord-video".into())
    .spawn(move || {
      let mut replies = Replies {
        choice: Some(tx),
        frame: None,
      };
      let app = window.app_handle().clone();
      let result = serve(window, &lease, defaults, frames, &mut replies);
      drop(lease);
      crate::window::background::communication_changed(&app, false);
      let reason = result.err().unwrap_or("closed");
      if let Some(tx) = replies.choice {
        let _ = tx.send(Err(reason));
      }
      if let Some(tx) = replies.frame {
        let _ = tx.send(Err(reason));
      }
    })
    .map_err(|_| "thread")?;
  rx.await.map_err(|_| "closed")?
}

#[tauri::command]
pub async fn rustcord_screen_frame(
  window: Main,
  id: String,
  raw: Option<bool>,
  fps: Option<u32>,
  resolution: Option<u32>,
  refresh: Option<bool>,
) -> Reply<Response> {
  if window.label() != "main" {
    return Err("origin");
  }
  let fps = fps.map(FrameRate::new).transpose()?;
  if resolution.is_some_and(|v| !valid_height(v)) {
    return Err("request");
  }
  let raw = raw.unwrap_or(false);
  if raw {
    authorize(&window)?;
  }
  let (tx, rx) = oneshot::channel();
  {
    let slot = SESSION.lock().map_err(|_| "closed")?;
    let session = slot.as_ref().filter(|s| s.id == id).ok_or("closed")?;
    session.queue(Frame {
      raw,
      fps,
      resolution,
      refresh: refresh.unwrap_or(false),
      reply: tx,
    })?;
  }
  rx.await.map_err(|_| "closed")?
}

#[tauri::command]
pub fn rustcord_screen_mute(window: Main, id: String) {
  if window.label() == "main"
    && let Ok(mut slot) = SESSION.lock()
    && let Some(s) = slot.as_mut().filter(|s| s.id == id)
  {
    s.muted = true;
  }
}

#[tauri::command]
pub fn rustcord_screen_stop(window: Main, id: String) {
  if window.label() == "main"
    && let Ok(mut slot) = SESSION.lock()
  {
    Session::stop(&mut slot, Some(&id));
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn reservation(id: &str, key: &str, start: Instant) -> (Session, Receiver<Frame>) {
    let (sender, frames) = mpsc::sync_channel(1);
    (
      Session {
        id: id.into(),
        key: key.into(),
        phase: Phase::Choosing(start),
        sender: Some(sender),
        muted: true,
      },
      frames,
    )
  }

  #[test]
  fn only_an_unconfirmed_stale_picker_can_be_replaced() {
    let start = Instant::now();
    let limit = start + REPLACE_AFTER;
    let later = limit + Duration::from_millis(1);
    let (mut current, _frames) = reservation("one", "first", start);
    assert_eq!(current.allow_next("two", limit), Err("pending"));
    assert_eq!(current.allow_next("one", later), Err("pending"));
    assert_eq!(current.allow_next("two", later), Ok(()));
    current.advance("first", Phase::Selected).unwrap();
    assert_eq!(current.allow_next("two", later), Err("pending"));
    current.advance("first", Phase::Starting).unwrap();
    assert_eq!(current.allow_next("two", later), Err("pending"));
    current.advance("first", Phase::Live).unwrap();
    assert_eq!(current.allow_next("two", later), Err("busy"));
    let mut slot = Some(current);
    Session::stop(&mut slot, None);
    // Let the reader finish before another reservation can start.
    assert_eq!(
      slot.as_ref().unwrap().allow_next("two", later),
      Err("pending")
    );
    Session::release(&mut slot, "first");
    assert!(slot.is_none());
  }

  #[test]
  fn pending_stop_releases_immediately_and_old_cleanup_cannot_touch_a_retry() {
    let start = Instant::now();
    let (old, _old_frames) = reservation("one", "old", start);
    let mut slot = Some(old);
    Session::stop(&mut slot, Some("one"));
    assert!(slot.is_none());
    let (new, _new_frames) = reservation("two", "new", start);
    slot = Some(new);
    Session::release(&mut slot, "old");
    Session::stop(&mut slot, Some("one"));
    let session = slot.as_mut().unwrap();
    assert_eq!(session.advance("old", Phase::Selected), Err("cancelled"));
    session.advance("new", Phase::Selected).unwrap();
    Session::stop(&mut slot, None);
    assert!(slot.is_none());
  }

  #[test]
  fn live_frame_rate_is_validated_and_persists_across_requests() {
    for fps in [0, 1, 24, 59, 90, 121, u32::MAX] {
      assert_eq!(FrameRate::new(fps), Err("request"));
    }
    let mut current = FrameRate::new(30).unwrap();
    for (fps, nanos) in [
      (120, 8_333_333),
      (15, 66_666_667),
      (60, 16_666_667),
      (30, 33_333_333),
    ] {
      let requested = FrameRate::new(fps).unwrap();
      assert!(current.update(Some(requested)));
      assert!(!current.update(None));
      assert!(!current.update(Some(requested)));
      assert_eq!(current.interval(), Duration::from_nanos(nanos));
    }
  }

  #[test]
  fn static_refresh_reuses_only_valid_pixels_and_is_not_sticky() {
    let last = Some((1920, 1080));
    let mut rate = FrameRate::new(30).unwrap();
    let changed = rate.update(Some(FrameRate::new(60).unwrap()));
    assert_eq!(repeat_frame(last, changed, Duration::ZERO), last);
    assert_eq!(repeat_frame(last, true, Duration::ZERO), last);
    assert_eq!(repeat_frame(last, false, rate.interval()), None);
    assert_eq!(repeat_frame(last, false, Duration::from_secs(1)), last);
    assert_eq!(repeat_frame(None, true, Duration::from_secs(2)), None);
  }

  #[test]
  fn frame_transport_errors_do_not_report_another_live_share() {
    let (mut session, frames) = reservation("one", "owner", Instant::now());
    let request = || Frame {
      raw: false,
      fps: None,
      resolution: None,
      refresh: false,
      reply: oneshot::channel().0,
    };
    assert_eq!(session.queue(request()), Err("closed"));
    session.advance("owner", Phase::Selected).unwrap();
    assert_eq!(session.queue(request()), Ok(()));
    assert_eq!(session.queue(request()), Err("transport"));
    drop(frames);
    assert_eq!(session.queue(request()), Err("closed"));
  }

  #[test]
  fn resize_is_bounded_even_for_many_small_steps() {
    let mut bytes = capacity(1280, 720).unwrap();
    let mut changes = 0;
    for w in 1281..=1920 {
      let required = capacity(w, 1080).unwrap();
      if required > bytes {
        bytes = grown_capacity(bytes, required);
        changes += 1;
      }
      assert!(bytes >= required);
    }
    assert!(changes < 6);
    let limit = capacity(8192, 4320).unwrap();
    assert_eq!(grown_capacity(limit - 4, limit), limit);
    assert_eq!(grown_capacity(bytes, limit), limit);
  }

  #[test]
  fn binary_frames_exclude_unused_pixels_and_audio() {
    let raw = packet((1, 1, 4), &[1, 2, 3, 4, 99], &[5, 6, 7, 8, 99], None).unwrap();
    assert_eq!(
      raw,
      [1, 0, 0, 0, 1, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(packet((0, 0, -1), &[99], &[99], None).unwrap().len(), 12);
    assert!(packet((4, 4, 0), &[0; 4], &[], None).is_err());
    assert!(packet((0, 0, 8), &[], &[0; 4], None).is_err());
    let scaled = packet(
      (1, 1, 4),
      &[1, 2, 3, 4, 99],
      &[5, 6, 7, 8, 99],
      Some((4, 3)),
    )
    .unwrap();
    assert_eq!(&scaled[..raw.len()], &raw);
    assert_eq!(&scaled[raw.len()..], &[4, 0, 0, 0, 3, 0, 0, 0]);
  }

  #[test]
  fn gpu_size_is_bounded_and_preserves_orientation() {
    let size = |x, y| ::windows::Graphics::SizeInt32 {
      Width: x,
      Height: y,
    };
    for (input, height, output) in [
      (size(3840, 2160), 1080, size(1920, 1080)),
      (size(3840, 2160), 720, size(1280, 720)),
      (size(2560, 1440), 0, size(2560, 1440)),
      (size(1080, 1920), 720, size(405, 720)),
      (size(1280, 720), 1080, size(1280, 720)),
      (size(1, 8192), 480, size(1, 480)),
      (size(1366, 768), 480, size(854, 480)),
    ] {
      assert!(valid_height(height));
      assert_eq!(output_size(input, height), output);
    }
    assert!(!valid_height(721));
    assert!(!valid_height(u32::MAX));
  }
  #[test]
  fn sound_requires_an_active_session_consent_and_video() {
    let mut pcm = vec![3; AUDIO_BYTES];
    let mut off = PcSound::Off;
    assert_eq!(off.copy("test", &mut pcm, true), 0);
    let mut pending = PcSound::Pending {
      app: Some((99, 10)),
      filter_discord: true,
    };
    assert_eq!(pending.copy("test", &mut pcm, false), 0);
    // No session. Even with a picture the reader must never be opened.
    assert_eq!(pending.copy("test", &mut pcm, true), -1);
    assert!(matches!(pending, PcSound::Ended));
    assert!(pcm.iter().all(|b| *b == 0));
    assert_eq!(pending.copy("test", &mut pcm, true), -1);
  }
  #[test]
  fn native_share_is_for_the_main_discord_document_only() {
    for host in ["discord.com", "canary.discord.com", "ptb.discord.com"] {
      let u = tauri::Url::parse(&format!("https://{host}/channels/@me")).unwrap();
      assert!(trusted("main", &u));
      assert!(!trusted("popup", &u));
    }
    for raw in [
      "https://discord.com.invalid/",
      "http://discord.com/",
      "https://discord.com:1234/",
      "https://discord.com@other.example/",
    ] {
      assert!(!trusted("main", &tauri::Url::parse(raw).unwrap()));
    }
  }
  #[test]
  fn intermediate_video_shrink_waits_for_stable_dimensions() {
    let initial = capacity(3840, 2160).unwrap();
    let size = (3200, 1800);
    let reduced = capacity(3200, 1800).unwrap();
    assert!(reduced > initial / 2);
    let start = Instant::now();
    let mut reclaim = Reclaim::default();
    let mut due = |second: u64, dims| {
      reclaim.due(
        start + Duration::from_secs(second),
        initial,
        dims,
        Some(dims),
      )
    };
    assert!(!due(0, size));
    assert!(!due(3, size));
    assert!(!due(9, (3199, 1800)));
    assert!(!due(10, size));
    assert!(!due(19, size));
    assert!(due(20, size));
    assert!(!due(21, (3600, 2000)));
    assert!(!due(60, (3600, 2000)));
    assert!(!due(61, (4096, 2160)));
    assert_eq!(initial - reduced, 10_137_600);
    println!("video buffer bytes after stable resize: {initial} -> {reduced}");
  }

  #[test]
  fn smaller_buffers_wait_for_stable_video_and_do_not_replay_audio() {
    let large = capacity(3840, 2160).unwrap();
    let small = capacity(1280, 720).unwrap();
    let size = (1280, 720);
    let now = Instant::now();
    let later = now + Duration::from_secs(3);
    let mut reclaim = Reclaim::default();
    assert!(!reclaim.due(now, large, size, None));
    assert!(!reclaim.due(later, large, size, Some((3840, 2160))));
    assert!(!reclaim.due(later, large, size, Some(size)));
    assert!(!reclaim.due(later + Duration::from_millis(2999), large, size, Some(size)));
    let changed = (1920, 1080);
    assert!(!reclaim.due(
      later + Duration::from_secs(3),
      large,
      changed,
      Some(changed)
    ));
    assert!(!reclaim.due(later + Duration::from_secs(4), large, size, Some(size)));
    assert!(reclaim.due(later + Duration::from_secs(7), large, size, Some(size)));
    assert!(!reclaim.due(later + Duration::from_secs(8), small, size, Some(size)));
    for allocated in [small + 1024, small * 2] {
      assert!(!reclaim.due(now, allocated, size, Some(size)));
      assert!(!reclaim.due(later, allocated, size, Some(size)));
    }

    let before = vec![37; large + AUDIO_BYTES];
    let mut after = vec![42; small + AUDIO_BYTES];
    compact_frame(&before, &mut after, small);
    assert_eq!(before.len() - after.len(), 29_491_200);
    assert_eq!(&after[..small], &before[..small]);
    assert!(after[small..].iter().all(|b| *b == 0));
    println!("video+audio bytes: {} -> {}", before.len(), after.len());
  }

  #[test]
  fn bound_video_memory_and_requests() {
    assert_eq!(capacity(3440, 1440), Ok(3440 * 1440 * 4));
    assert_eq!(capacity(7680, 4320), Ok(7680 * 4320 * 4));
    for (w, h) in [(0, 1), (12, -1), (16384, 16384), (i32::MAX, 1)] {
      assert!(capacity(w, h).is_err());
    }
    let id = "79549fbc-ac78-4bc7-a80b-2f1e26308769";
    assert!(valid_request(id, 120));
    assert!(!valid_request(id, 0));
    assert!(!valid_request("main", 30));
  }
}
