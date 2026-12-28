//! CPU readback for a single Windows Graphics Capture item approved in RustCord.
//! The caller owns the MTA and paces reads. No source is selected here.

use super::FrameRate;
use std::{
  sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
  },
  time::{Duration, Instant},
};

use ::windows::{
  Foundation::{TimeSpan, TypedEventHandler},
  Graphics::{
    Capture::{
      Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
      GraphicsCaptureSession,
    },
    DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    SizeInt32,
  },
  Win32::{
    Foundation::{
      E_BOUNDS, E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, HMODULE, RO_E_CLOSED,
    },
    Graphics::{
      Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
      Direct3D11::{
        D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION, D3D11_SDK_VERSION,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
        ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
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
  staging: ID3D11Texture2D,
  size: SizeInt32,
}

fn stage<T>(name: &'static str, result: Result<T>) -> Result<T> {
  result.inspect_err(|error| {
    crate::log!("RustCord share {name} 0x{:08X}", error.code().0 as u32);
  })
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
  let (w, h) = (size.Width as u32, size.Height as u32);
  let valid = 1..=D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION;
  if !valid.contains(&w) || !valid.contains(&h) {
    return Err(E_BOUNDS.into());
  }
  // Both axes are at most 16384, so even a 32-bit slice can hold w*h*4.
  Ok((w, h, w as usize * h as usize * 4))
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
    let staging = stage("d3d.staging", staging_texture(&device, size))?;
    Ok(Self {
      winrt,
      device,
      context,
      staging,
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

  fn require_border(&self) -> Result<()> {
    if !self.session.IsBorderRequired()? {
      self.session.SetIsBorderRequired(true)?;
      if !self.session.IsBorderRequired()? {
        return Err(E_FAIL.into());
      }
    }
    Ok(())
  }

  fn set_fps(&self, fps: FrameRate) {
    // The hint is optional on older systems. Keep the existing session and
    // let the worker enforce the requested rate even if Windows rejects it.
    let _ = self.session.SetMinUpdateInterval(rate_hint(fps));
  }
}

impl Reader {
  pub(super) fn new(item: GraphicsCaptureItem, fps: FrameRate) -> Result<Self> {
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
      // Never retry on errors checking the security indicator.
      stage("wgc.border", capture.require_border())?;
      capture.set_fps(fps);
      source.ensure_open()?;
      let started = capture
        .graphics
        .ensure_live()
        .and_then(|()| stage("wgc.start", capture.session.StartCapture()));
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
      warp_after,
    })
  }

  pub(super) fn set_fps(&self, fps: FrameRate) {
    self.capture.set_fps(fps);
  }

  pub(super) fn read(&mut self, data: &mut [u8]) -> Result<Option<(u32, u32)>> {
    self.source.ensure_open()?;
    let frame = self.read_frame(data);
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
      // system border, Closed handler and exact item selected by the user.
      let size = self.capture.graphics.size;
      let warp = Graphics::new(D3D_DRIVER_TYPE_WARP, size)?;
      self.source.ensure_open()?;
      stage("wgc.border", self.capture.require_border())?;
      stage(
        "warp.recreate",
        self
          .capture
          .pool
          .Recreate(&warp.winrt, FORMAT, BUFFERS, size),
      )?;
      self.capture.graphics = warp;
      self.source.ensure_open()?;
      return Ok(None);
    }
    if matches!(frame, Ok(Some(_))) {
      self.warp_after = None;
    }
    frame
  }

  pub(super) fn size(&self) -> SizeInt32 {
    self.capture.graphics.size
  }

  fn read_frame(&mut self, data: &mut [u8]) -> Result<Option<(u32, u32)>> {
    let graphics = &mut self.capture.graphics;
    graphics.ensure_live()?;
    let frame = match self.capture.pool.TryGetNextFrame() {
      Ok(frame) => Frame(frame),
      // windows-core translates a successful null WinRT interface to Error::empty.
      Err(e) if e.code() == Error::empty().code() => return Ok(None),
      Err(e) => return stage("wgc.next", Err(e)),
    };
    let size = stage("wgc.content", frame.0.ContentSize())?;
    if size.Width == 0 || size.Height == 0 {
      return Ok(None);
    }
    let (width, height, bytes) = stage("wgc.dimensions", dimensions(size))?;
    if size != graphics.size {
      // A resized frame can be clipped or contain undefined pixels. Return it
      // before recreating the pool, and wait for a complete frame of this size.
      drop(frame);
      super::capacity(size.Width, size.Height).map_err(|_| Error::from(E_BOUNDS))?;
      stage(
        "wgc.resize",
        self
          .capture
          .pool
          .Recreate(&graphics.winrt, FORMAT, BUFFERS, size),
      )?;
      graphics.staging = stage("d3d.resize", staging_texture(&graphics.device, size))?;
      graphics.size = size;
      return Ok(None);
    }
    let out = stage(
      "wgc.capacity",
      data.get_mut(..bytes).ok_or_else(|| E_BOUNDS.into()),
    )?;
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
    let region = D3D11_BOX {
      right: width,
      bottom: height,
      back: 1,
      ..Default::default()
    };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: the region fits both single-sample BGRA textures on this device.
    // Map waits for the GPU copy before we read the staging allocation.
    unsafe {
      graphics.context.CopySubresourceRegion(
        &graphics.staging,
        0,
        0,
        0,
        0,
        &source,
        0,
        Some(&region),
      );
      stage(
        "d3d.map",
        graphics
          .context
          .Map(&graphics.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)),
      )?;
    }
    let _mapping = Mapping(&graphics.context, &graphics.staging);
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
