//! CPU readback for a single Windows Graphics Capture item approved in RustCord.
//! The caller owns the MTA and paces reads. No source is selected here.

use super::{
  FrameRate, Main, active, authorize,
  readback::{Readback, Reduction},
};
use std::{
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
  },
  time::{Duration, Instant},
};

use ::windows::{
  Foundation::{TimeSpan, TypedEventHandler},
  Graphics::{
    Capture::{
      Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureAccess,
      GraphicsCaptureAccessKind, GraphicsCaptureItem, GraphicsCaptureSession,
    },
    DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    SizeInt32,
  },
  Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus,
  Win32::{
    Foundation::{
      E_BOUNDS, E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, HMODULE, RO_E_CLOSED,
    },
    Graphics::{
      Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
      Direct3D11::{
        D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
      },
      Dxgi::{
        Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
        DXGI_ERROR_DRIVER_INTERNAL_ERROR, DXGI_ERROR_UNSUPPORTED, IDXGIDevice,
      },
    },
    System::WinRT::Direct3D11::{
      CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
    },
  },
  core::{Error, HRESULT, IInspectable, Interface, Result},
};

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const BUFFERS: i32 = 2;
const FIRST_FRAME_GRACE: Duration = Duration::from_secs(2);

pub(super) struct Reader {
  capture: Capture,
  source: Source,
  borderless: bool,
  // Only present while awaiting the very first image on hardware.
  warp_after: Option<Instant>,
}

struct Source {
  item: GraphicsCaptureItem,
  closed: Arc<AtomicBool>,
  token: i64,
}

struct Capture {
  session: GraphicsCaptureSession,
  pool: Direct3D11CaptureFramePool,
  graphics: Graphics,
}

struct Graphics {
  winrt: IDirect3DDevice,
  device: ID3D11Device,
  context: ID3D11DeviceContext,
  staging: Readback<ID3D11Texture2D>,
  staging_size: SizeInt32,
  reduction: Reduction,
  hardware: bool,
  size: SizeInt32,
}

fn stage<T>(name: &'static str, result: Result<T>) -> Result<T> {
  result.inspect_err(|error| {
    crate::log!("RustCord share {name} 0x{:08X}", error.code().0 as u32);
  })
}

// Only the MTA worker waits. Leaving the document or stopping the share
// invalidates the outstanding request, even if Windows answers late.
fn wait_for_access<T>(
  rx: mpsc::Receiver<T>,
  deadline: Instant,
  current: impl Fn() -> bool,
) -> Option<T> {
  while current() {
    let remaining = deadline.checked_duration_since(Instant::now())?;
    match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
      Ok(value) => return (current() && Instant::now() < deadline).then_some(value),
      Err(mpsc::RecvTimeoutError::Disconnected) => return None,
      Err(mpsc::RecvTimeoutError::Timeout) => (),
    }
  }
  None
}

fn borderless_allowed(status: Result<AppCapabilityAccessStatus>) -> bool {
  matches!(status, Ok(AppCapabilityAccessStatus::Allowed))
}

/// Request the optional Windows permission once, after the private chooser.
/// This request grants no access to a source. The current document still has
/// to ask for its first frame before the worker can create a capture session.
pub(super) fn request_borderless(window: &Main, id: &str) -> bool {
  // The picker can take 130 s and mapping another 5 s out of the 150 s
  // allotted by the WebView. Keep both waits within a single deadline.
  let deadline = Instant::now() + Duration::from_secs(12);
  let (tx, rx) = mpsc::channel();
  let key = id.to_owned();
  let owner = window.clone();
  let dispatched = window.run_on_main_thread(move || {
    if Instant::now() >= deadline || !active(&key) || authorize(&owner).is_err() {
      return;
    }
    let request = stage(
      "wgc.border.access",
      GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless),
    );
    if let Ok(request) = request
      && let Err(late) = tx.send(request)
    {
      let _ = late.0.Cancel();
    }
  });
  if dispatched.is_err() {
    return false;
  }
  let Some(request) = wait_for_access(rx, deadline, || active(id)) else {
    return false;
  };
  let (done, ready) = mpsc::channel();
  let registered = request.when(move |status| {
    let _ = done.send(borderless_allowed(status));
  });
  if registered.is_ok()
    && let Some(allowed) = wait_for_access(ready, deadline, || active(id))
  {
    return allowed;
  }
  let _ = request.Cancel();
  false
}

// Use an allowlist. Denial, invalid handles, a closed item and invalid input
// must never be treated as reasons to try capturing again.
fn device_failure(code: HRESULT) -> bool {
  matches!(
    code,
    DXGI_ERROR_DEVICE_HUNG
      | DXGI_ERROR_DEVICE_REMOVED
      | DXGI_ERROR_DEVICE_RESET
      | DXGI_ERROR_DRIVER_INTERNAL_ERROR
      | DXGI_ERROR_UNSUPPORTED
  )
}

fn initialization_failure(code: HRESULT) -> bool {
  device_failure(code) || matches!(code, E_FAIL | E_NOINTERFACE | E_NOTIMPL | E_OUTOFMEMORY)
}

fn retry_before_first_frame(
  deadline: Option<Instant>,
  now: Instant,
  frame: &Result<Option<(u32, u32)>>,
) -> bool {
  deadline.is_some_and(|deadline| match frame {
    Ok(None) => now >= deadline,
    Err(error) => device_failure(error.code()),
    Ok(Some(_)) => false,
  })
}

fn dimensions(size: SizeInt32) -> Result<(u32, u32, usize)> {
  // The item can resize between the picker and Reader::new. Recheck both
  // D3D11's per-axis limit and the transport budget before creating a pool.
  let bytes = super::capacity(size.Width, size.Height).map_err(|_| Error::from(E_BOUNDS))?;
  Ok((size.Width as u32, size.Height as u32, bytes))
}

fn create_device(driver: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
  let (mut device, mut context) = (None, None);
  // SAFETY: the two output slots live through this call. No borrowed adapter,
  // software module or feature-level array is supplied.
  unsafe {
    D3D11CreateDevice(
      None,
      driver,
      HMODULE::default(),
      D3D11_CREATE_DEVICE_BGRA_SUPPORT,
      None,
      D3D11_SDK_VERSION,
      Some(&mut device),
      None,
      Some(&mut context),
    )?;
  }
  Ok((device.ok_or(E_POINTER)?, context.ok_or(E_POINTER)?))
}

fn staging_texture(device: &ID3D11Device, size: SizeInt32) -> Result<ID3D11Texture2D> {
  staging_texture_for(device, size, DXGI_FORMAT_B8G8R8A8_UNORM)
}

pub(super) fn staging_texture_for(
  device: &ID3D11Device,
  size: SizeInt32,
  format: DXGI_FORMAT,
) -> Result<ID3D11Texture2D> {
  let (width, height, _) = dimensions(size)?;
  let desc = D3D11_TEXTURE2D_DESC {
    Width: width,
    Height: height,
    Format: format,
    MipLevels: 1,
    ArraySize: 1,
    SampleDesc: DXGI_SAMPLE_DESC {
      Count: 1,
      Quality: 0,
    },
    Usage: D3D11_USAGE_STAGING,
    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
    ..Default::default()
  };
  let mut texture = None;
  // SAFETY: D3D copies the descriptor and returns an owned texture reference.
  unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
  texture.ok_or_else(|| E_POINTER.into())
}

impl Source {
  fn new(item: GraphicsCaptureItem) -> Result<Self> {
    let closed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&closed);
    let token = stage(
      "source.closed",
      item.Closed(
        &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
          flag.store(true, Ordering::Release);
          Ok(())
        }),
      ),
    )?;
    Ok(Self {
      item,
      closed,
      token,
    })
  }

  fn ensure_open(&self) -> Result<()> {
    if self.closed.load(Ordering::Acquire) {
      return Err(RO_E_CLOSED.into());
    }
    Ok(())
  }
}

impl Graphics {
  fn new(driver: D3D_DRIVER_TYPE, size: SizeInt32) -> Result<Self> {
    let (device, context) = stage("d3d.create", create_device(driver))?;
    let multithread: ID3D11Multithread = stage("d3d.multithread", context.cast())?;
    let dxgi: IDXGIDevice = stage("d3d.dxgi", device.cast())?;
    // SAFETY: WGC uses this device on its worker thread. Enable D3D's context
    // locking before handing a reference to WinRT.
    let winrt: IDirect3DDevice = unsafe {
      let _ = multithread.SetMultithreadProtected(true);
      stage(
        "d3d.winrt",
        CreateDirect3D11DeviceFromDXGIDevice(&dxgi).and_then(|d| d.cast()),
      )?
    };
    Ok(Self {
      winrt,
      device,
      context,
      staging: Readback::new(None),
      staging_size: size,
      reduction: Reduction::default(),
      hardware: driver == D3D_DRIVER_TYPE_HARDWARE,
      size,
    })
  }

  fn ensure_live(&self) -> Result<()> {
    // SAFETY: the device stays alive for the lifetime of this reader.
    stage("d3d.status", unsafe {
      self.device.GetDeviceRemovedReason()
    })
  }
}

fn rate_hint(fps: FrameRate) -> TimeSpan {
  TimeSpan {
    Duration: 10_000_000u32.div_ceil(fps.0) as i64,
  }
}

impl Capture {
  fn new(source: &Source, driver: D3D_DRIVER_TYPE, size: SizeInt32) -> Result<Self> {
    let graphics = Graphics::new(driver, size)?;
    let pool = stage(
      "wgc.pool",
      Direct3D11CaptureFramePool::CreateFreeThreaded(&graphics.winrt, FORMAT, BUFFERS, size),
    )?;
    source.ensure_open()?;
    let session = stage("wgc.session", pool.CreateCaptureSession(&source.item))?;
    Ok(Self {
      session,
      pool,
      graphics,
    })
  }

  fn apply_border_preference(&self, borderless: bool) {
    if borderless {
      // The OS remains authoritative. Never fail a share or change the
      // capture method just because the default indicator must stay on.
      let _ = stage("wgc.border", self.session.SetIsBorderRequired(false));
    }
  }

  fn set_fps(&self, fps: FrameRate) {
    // The hint is optional on older systems. Keep the existing session and
    // let the worker enforce the requested rate even if Windows rejects it.
    let _ = self.session.SetMinUpdateInterval(rate_hint(fps));
  }
}

impl Reader {
  pub(super) fn new(
    item: GraphicsCaptureItem,
    fps: FrameRate,
    borderless: bool,
    id: &str,
  ) -> Result<Self> {
    if !stage("wgc.support", GraphicsCaptureSession::IsSupported())? {
      return Err(E_NOTIMPL.into());
    }
    let source = Source::new(item)?;
    let size = stage("source.size", source.item.Size())?;
    stage("source.dimensions", dimensions(size))?;
    let mut driver = D3D_DRIVER_TYPE_HARDWARE;
    let capture = loop {
      source.ensure_open()?;
      let hardware = driver == D3D_DRIVER_TYPE_HARDWARE;
      let capture = match Capture::new(&source, driver, size) {
        Ok(capture) => capture,
        Err(error) if hardware && initialization_failure(error.code()) => {
          crate::log!("RustCord share warp.init 0x{:08X}", error.code().0 as u32);
          driver = D3D_DRIVER_TYPE_WARP;
          continue;
        }
        Err(error) => return Err(error),
      };
      capture.apply_border_preference(borderless);
      capture.set_fps(fps);
      source.ensure_open()?;
      let started = capture.graphics.ensure_live().and_then(|()| {
        if !active(id) {
          return Err(RO_E_CLOSED.into());
        }
        stage("wgc.start", capture.session.StartCapture())
      });
      match started {
        Ok(()) => break capture,
        Err(error) if hardware && initialization_failure(error.code()) => {
          crate::log!("RustCord share warp.start 0x{:08X}", error.code().0 as u32);
          driver = D3D_DRIVER_TYPE_WARP;
        }
        Err(error) => return Err(error),
      }
    };
    let warp_after =
      (driver == D3D_DRIVER_TYPE_HARDWARE).then(|| Instant::now() + FIRST_FRAME_GRACE);
    Ok(Self {
      capture,
      source,
      borderless,
      warp_after,
    })
  }

  pub(super) fn set_fps(&self, fps: FrameRate) {
    self.capture.set_fps(fps);
  }

  pub(super) fn read(&mut self, data: &mut [u8], resolution: u32) -> Result<Option<(u32, u32)>> {
    self.source.ensure_open()?;
    let frame = self.read_frame(data, resolution);
    self.source.ensure_open()?;
    if retry_before_first_frame(self.warp_after, Instant::now(), &frame) {
      self.warp_after = None;
      if let Err(error) = frame {
        crate::log!("RustCord share warp.device 0x{:08X}", error.code().0 as u32);
      } else {
        crate::log!("RustCord share warp.wait 0x00000000");
      }
      // No frame or mapping is checked out here. Recreate replaces only the
      // D3D resources on the existing pool, preserving the original session,
      // border permission, Closed handler and exact item selected by the user.
      let size = self.capture.graphics.size;
      self.capture.graphics.staging = Readback::new(None);
      let warp = Graphics::new(D3D_DRIVER_TYPE_WARP, size)?;
      self.source.ensure_open()?;
      stage(
        "warp.recreate",
        self
          .capture
          .pool
          .Recreate(&warp.winrt, FORMAT, BUFFERS, size),
      )?;
      self.capture.graphics = warp;
      self.capture.apply_border_preference(self.borderless);
      self.source.ensure_open()?;
      return Ok(None);
    }
    match frame {
      Ok(Some(_)) => self.warp_after = None,
      Ok(None) => {
        let g = &mut self.capture.graphics;
        g.staging.idle(Instant::now());
        if g.staging.get().is_none() {
          g.reduction.clear();
        }
      }
      Err(_) => (),
    }
    frame
  }

  pub(super) fn size(&self) -> SizeInt32 {
    self.capture.graphics.size
  }

  fn read_frame(&mut self, data: &mut [u8], resolution: u32) -> Result<Option<(u32, u32)>> {
    let graphics = &mut self.capture.graphics;
    graphics.ensure_live()?;
    let mut frame = match self.capture.pool.TryGetNextFrame() {
      Ok(frame) => Frame(frame),
      // windows-core translates a successful null WinRT interface to Error::empty.
      Err(e) if e.code() == Error::empty().code() => return Ok(None),
      Err(e) => return stage("wgc.next", Err(e)),
    };
    // The pool holds two images. After a slow write, use the most recent
    // one without mapping the older image or spinning on a fast producer.
    match self.capture.pool.TryGetNextFrame() {
      Ok(newer) => frame = Frame(newer),
      Err(e) if e.code() == Error::empty().code() => (),
      Err(e) => return stage("wgc.next", Err(e)),
    }
    let size = stage("wgc.content", frame.0.ContentSize())?;
    if size.Width == 0 || size.Height == 0 {
      return Ok(None);
    }
    let (width, height, _) = stage("wgc.dimensions", dimensions(size))?;
    if size != graphics.size {
      // A resized frame can be clipped or contain undefined pixels. Return it
      // before recreating the pool, and wait for a complete frame of this size.
      drop(frame);
      // The old staging texture was unmapped before this poll. Drop it
      // before recreating the pool. Consecutive resizes need no readback
      // texture at all until a matching, complete frame arrives.
      graphics.staging = Readback::new(None);
      graphics.reduction.clear();
      stage(
        "wgc.resize",
        self
          .capture
          .pool
          .Recreate(&graphics.winrt, FORMAT, BUFFERS, size),
      )?;
      graphics.size = size;
      return Ok(None);
    }
    let access: IDirect3DDxgiInterfaceAccess =
      stage("wgc.surface", frame.0.Surface().and_then(|s| s.cast()))?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: the frame pins the WinRT surface while the D3D texture is in use.
    let source: ID3D11Texture2D = stage("d3d.texture", unsafe { access.GetInterface() })?;
    unsafe { source.GetDesc(&mut desc) };
    if desc.Width < width
      || desc.Height < height
      || desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
      || desc.SampleDesc.Count != 1
    {
      return stage("d3d.format", Err(E_FAIL.into()));
    }
    let target = super::output_size(size, resolution);
    let scaled = if graphics.hardware {
      graphics
        .reduction
        .run(&graphics.device, &graphics.context, &source, size, target)
    } else {
      None
    };
    let size = if scaled.is_some() { target } else { size };
    let source = scaled.as_ref().unwrap_or(&source);
    let (width, height, bytes) = dimensions(size)?;
    let out = stage(
      "wgc.capacity",
      data.get_mut(..bytes).ok_or_else(|| E_BOUNDS.into()),
    )?;
    if graphics.staging_size != size {
      graphics.staging = Readback::new(None);
      graphics.staging_size = size;
    }
    let region = D3D11_BOX {
      right: width,
      bottom: height,
      back: 1,
      ..Default::default()
    };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    graphics
      .staging
      .prepare(|| stage("d3d.staging", staging_texture(&graphics.device, size)))?;
    let staging = graphics.staging.get().ok_or(E_POINTER)?;
    // SAFETY: the region fits both single-sample BGRA textures on this device.
    // Map waits for the GPU copy before we read the staging allocation.
    unsafe {
      graphics
        .context
        .CopySubresourceRegion(staging, 0, 0, 0, 0, source, 0, Some(&region));
      stage(
        "d3d.map",
        graphics
          .context
          .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)),
      )?;
    }
    let _mapping = Mapping(&graphics.context, staging);
    let row = width as usize * 4;
    let stride = mapped.RowPitch as usize;
    if mapped.pData.is_null() || stride < row || stride > isize::MAX as usize / height as usize {
      return stage("d3d.stride", Err(E_BOUNDS.into()));
    }
    self.source.ensure_open()?;
    graphics.ensure_live()?;
    for (y, dest) in out.chunks_exact_mut(row).enumerate() {
      // SAFETY: mapped for read until Mapping drops. Each row fits RowPitch,
      // y < height and the offset is bounded above. Never expose row padding.
      let pixels =
        unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>().add(y * stride), row) };
      dest.copy_from_slice(pixels);
    }
    graphics.ensure_live()?;
    Ok(Some((width, height)))
  }
}

struct Mapping<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);

impl Drop for Mapping<'_> {
  fn drop(&mut self) {
    // SAFETY: created only after a successful Map of subresource zero.
    unsafe { self.0.Unmap(self.1, 0) };
  }
}

struct Frame(Direct3D11CaptureFrame);

impl Drop for Frame {
  fn drop(&mut self) {
    let _ = self.0.Close();
  }
}

impl Drop for Capture {
  fn drop(&mut self) {
    let _ = self.session.Close();
    let _ = self.pool.Close();
  }
}

impl Drop for Source {
  fn drop(&mut self) {
    let _ = self.item.RemoveClosed(self.token);
  }
}

impl Drop for Graphics {
  fn drop(&mut self) {
    let _ = self.winrt.Close();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use ::windows::Win32::{
    Foundation::{E_ABORT, E_ACCESSDENIED, E_HANDLE, E_INVALIDARG, ERROR_CANCELLED},
    Graphics::Dxgi::{
      DXGI_ERROR_ACCESS_DENIED, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_SESSION_DISCONNECTED,
    },
  };

  #[test]
  #[ignore = "requires Windows borderless capture API registration"]
  fn borderless_api_is_registered_without_prompting_or_opening_a_source() {
    use ::windows::{
      Graphics::Capture::IGraphicsCaptureAccessStatics,
      Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
      core::factory,
    };
    // SAFETY: a fresh test thread, paired with RoUninitialize by Apartment.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
    let _apartment = crate::screen::Apartment;
    let _factory = factory::<GraphicsCaptureAccess, IGraphicsCaptureAccessStatics>().unwrap();
  }

  #[test]
  fn source_dimensions_enforce_the_transport_limit_before_pool_creation() {
    let size = |width, height| {
      dimensions(SizeInt32 {
        Width: width,
        Height: height,
      })
    };
    assert_eq!(size(8192, 4320).unwrap().2, 141_557_760);
    assert_eq!(size(4320, 8192).unwrap().2, 141_557_760);
    for (width, height) in [(0, 1), (-1, 1), (16385, 1), (8192, 4321), (16384, 16384)] {
      assert_eq!(size(width, height).unwrap_err().code(), E_BOUNDS);
    }
  }

  #[test]
  fn only_explicit_windows_approval_allows_borderless_capture() {
    use AppCapabilityAccessStatus as Access;
    assert!(borderless_allowed(Ok(Access::Allowed)));
    for status in [
      Access::DeniedByUser,
      Access::DeniedBySystem,
      Access::NotDeclaredByApp,
      Access::UserPromptRequired,
      Access(99),
    ] {
      assert!(!borderless_allowed(Ok(status)));
    }
    assert!(!borderless_allowed(Err(E_ACCESSDENIED.into())));
    assert!(!borderless_allowed(Err(E_NOTIMPL.into())));
  }

  #[test]
  fn border_permission_cannot_outlive_a_share_or_its_deadline() {
    let pending = || {
      let (tx, rx) = mpsc::channel();
      tx.send(true).unwrap();
      rx
    };
    let until = Instant::now() + Duration::from_secs(1);
    assert_eq!(wait_for_access(pending(), until, || true), Some(true));
    assert_eq!(wait_for_access(pending(), until, || false), None);
    let cancelled = std::cell::Cell::new(false);
    assert_eq!(
      wait_for_access(pending(), until, || !cancelled.replace(true)),
      None
    );
    assert_eq!(wait_for_access(pending(), Instant::now(), || true), None);
    let (tx, rx) = mpsc::channel::<bool>();
    drop(tx);
    assert_eq!(wait_for_access(rx, until, || true), None);
  }

  #[test]
  fn startup_and_live_rate_hints_use_rounded_up_hundred_nanosecond_ticks() {
    for (fps, ticks) in [(15, 666_667), (30, 333_334), (60, 166_667), (120, 83_334)] {
      assert_eq!(rate_hint(FrameRate::new(fps).unwrap()).Duration, ticks);
    }
  }

  #[test]
  fn fallback_never_retries_consent_closure_or_invalid_input() {
    for code in [
      E_ACCESSDENIED,
      E_ABORT,
      ERROR_CANCELLED.to_hresult(),
      RO_E_CLOSED,
      E_HANDLE,
      E_POINTER,
      E_INVALIDARG,
      E_BOUNDS,
      DXGI_ERROR_ACCESS_DENIED,
      DXGI_ERROR_ACCESS_LOST,
      DXGI_ERROR_SESSION_DISCONNECTED,
    ] {
      assert!(!initialization_failure(code));
      assert!(!device_failure(code));
    }
    assert!(initialization_failure(E_FAIL));
    assert!(!device_failure(E_FAIL));
  }

  #[test]
  fn fallback_allows_one_attempt_only_before_a_valid_frame() {
    let now = Instant::now();
    let deadline = now + FIRST_FRAME_GRACE;
    let lost = Err(DXGI_ERROR_DEVICE_REMOVED.into());
    assert!(retry_before_first_frame(Some(deadline), now, &lost));
    assert!(!retry_before_first_frame(Some(deadline), now, &Ok(None)));
    assert!(retry_before_first_frame(
      Some(deadline),
      deadline,
      &Ok(None)
    ));
    assert!(!retry_before_first_frame(
      Some(deadline),
      deadline,
      &Ok(Some((1, 1)))
    ));
    assert!(!retry_before_first_frame(None, deadline, &Ok(None)));
    assert!(!retry_before_first_frame(None, deadline, &lost));
  }
}
