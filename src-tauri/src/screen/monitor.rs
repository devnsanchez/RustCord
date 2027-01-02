//! Windows Graphics Capture remains the default. Some Windows installations
//! accept window items but reject a valid HMONITOR with E_INVALIDARG. Only
//! that specific case uses the duplication interface of the selected output.
//! No display is opened here until consent and the first frame request.
use super::{
  FrameRate, pixels,
  readback::{Readback, Reduction},
  sources::{Source, Target},
  windows as wgc,
};
use ::windows::{
  Graphics::SizeInt32,
  Win32::{
    Foundation::{
      E_ACCESSDENIED, E_BOUNDS, E_FAIL, E_INVALIDARG, E_POINTER, HMODULE, RECT, RO_E_CLOSED,
    },
    Graphics::{
      Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
      Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11CreateDevice, ID3D11Device,
        ID3D11DeviceContext, ID3D11Texture2D,
      },
      Dxgi::{
        Common::{
          DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
          DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
          DXGI_MODE_ROTATION_UNSPECIFIED,
        },
        CreateDXGIFactory1, DXGI_ERROR_ACCESS_DENIED, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND,
        DXGI_ERROR_SESSION_DISCONNECTED, DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource,
      },
      Gdi::HMONITOR,
    },
  },
  core::{Error, Interface, Result},
};

impl Target {
  pub(super) fn size(&self) -> Result<SizeInt32> {
    match self {
      Self::Item(item) => item.Size(),
      Self::Desktop(source) => {
        let (_, _, bounds) = source.screen_details().ok_or(RO_E_CLOSED)?;
        logical_size(bounds)
      }
    }
  }
}

pub(super) enum Reader {
  Item(wgc::Reader),
  Desktop(Box<Desktop>),
}

impl Reader {
  pub(super) fn new(target: Target, fps: FrameRate, borderless: bool, id: &str) -> Result<Self> {
    match target {
      Target::Item(item) => wgc::Reader::new(item, fps, borderless, id).map(Self::Item),
      Target::Desktop(source) => Desktop::new(source)
        .map(Box::new)
        .map(Self::Desktop)
        .map_err(classify),
    }
  }
  pub(super) fn set_fps(&self, fps: FrameRate) {
    // DXGI is polled directly at the worker's cadence.
    if let Self::Item(reader) = self {
      reader.set_fps(fps);
    }
  }
  /// Resolve the actual size before the worker chooses a video/PCM split.
  pub(super) fn prepare(&mut self, resolution: u32) -> Result<SizeInt32> {
    match self {
      Self::Item(reader) => Ok(reader.size()),
      Self::Desktop(reader) => reader.prepare(resolution).map_err(classify),
    }
  }
  pub(super) fn read(&mut self, out: &mut [u8], resolution: u32) -> Result<Option<(u32, u32)>> {
    match self {
      Self::Item(reader) => reader.read(out, resolution),
      Self::Desktop(reader) => reader.read(out).map_err(classify),
    }
  }
}

fn classify(err: Error) -> Error {
  crate::log!("RustCord share duplication 0x{:08X}", err.code().0);
  match err.code() {
    DXGI_ERROR_ACCESS_LOST | DXGI_ERROR_SESSION_DISCONNECTED => RO_E_CLOSED.into(),
    DXGI_ERROR_ACCESS_DENIED => E_ACCESSDENIED.into(),
    _ => err,
  }
}

fn logical_size(rect: RECT) -> Result<SizeInt32> {
  let width = rect.right.checked_sub(rect.left).ok_or(E_BOUNDS)?;
  let height = rect.bottom.checked_sub(rect.top).ok_or(E_BOUNDS)?;
  super::capacity(width, height).map_err(|_| Error::from(E_BOUNDS))?;
  Ok(SizeInt32 {
    Width: width,
    Height: height,
  })
}

fn oriented_size(size: SizeInt32, rotation: DXGI_MODE_ROTATION) -> Result<SizeInt32> {
  match rotation {
    DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED | DXGI_MODE_ROTATION_ROTATE180 => {
      Ok(size)
    }
    DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270 => Ok(SizeInt32 {
      Width: size.Height,
      Height: size.Width,
    }),
    _ => Err(E_INVALIDARG.into()),
  }
}

fn name(s: &[u16; 32]) -> &[u16] {
  &s[..s.iter().position(|v| *v == 0).unwrap_or(s.len())]
}

// Never select the first output, a screen with the same resolution, or
// another output after a disconnect. Verify only the chosen output's identity.
fn belongs_to(desc: &DXGI_OUTPUT_DESC, handle: HMONITOR, device: &[u16; 32], bounds: RECT) -> bool {
  desc.AttachedToDesktop.as_bool()
    && !handle.0.is_null()
    && desc.Monitor == handle
    && !name(device).is_empty()
    && name(&desc.DeviceName) == name(device)
    && desc.DesktopCoordinates == bounds
}

fn find_output(factory: &IDXGIFactory1, source: &Source) -> Result<(IDXGIAdapter, IDXGIOutput1)> {
  let (handle, device, bounds) = source.screen_details().ok_or(RO_E_CLOSED)?;
  // SAFETY: factory and returned interfaces stay on the worker MTA. Only
  // metadata is read here. This also handles displays on a secondary GPU.
  unsafe {
    for ai in 0..u32::MAX {
      let adapter = match factory.EnumAdapters1(ai) {
        Ok(a) => a,
        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
        Err(e) => return Err(e),
      };
      for oi in 0..u32::MAX {
        let output = match adapter.EnumOutputs(oi) {
          Ok(o) => o,
          Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
          Err(e) => return Err(e),
        };
        if let Ok(desc) = output.GetDesc()
          && belongs_to(&desc, handle, device, bounds)
        {
          return Ok((adapter.cast()?, output.cast()?));
        }
      }
    }
  }
  Err(RO_E_CLOSED.into())
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Layout {
  raw: SizeInt32,
  display: SizeInt32,
  format: DXGI_FORMAT,
}

impl Layout {
  fn from_texture(desc: &D3D11_TEXTURE2D_DESC, rotation: DXGI_MODE_ROTATION) -> Result<Self> {
    // DesktopCoordinates identifies the chosen output, not the storage
    // resolution. A GPU may scale the surface independently of Windows.
    let raw = SizeInt32 {
      Width: desc.Width as i32,
      Height: desc.Height as i32,
    };
    super::capacity(raw.Width, raw.Height).map_err(|_| Error::from(E_BOUNDS))?;
    if desc.SampleDesc.Count != 1 || desc.ArraySize == 0 {
      return Err(DXGI_ERROR_UNSUPPORTED.into());
    }
    pixels::pixel_bytes(desc.Format)?;
    Ok(Self {
      raw,
      display: oriented_size(raw, rotation)?,
      format: desc.Format,
    })
  }
}

// DXGI can report a hardware pointer update without a new desktop bitmap.
// Only skip an unambiguous duplicate after a complete image was staged.
fn pointer_only(info: &DXGI_OUTDUPL_FRAME_INFO) -> bool {
  info.LastMouseUpdateTime != 0
    && info.LastPresentTime == 0
    && info.AccumulatedFrames == 0
    && info.TotalMetadataBufferSize == 0
    && !info.ProtectedContentMaskedOut.as_bool()
}

pub(super) struct Desktop {
  duplication: IDXGIOutputDuplication,
  staging: Readback<ID3D11Texture2D>,
  reduction: Reduction,
  input: Option<Layout>,
  // Keep the last complete layout even while the readback cache is empty.
  layout: Option<Layout>,
  pending: bool,
  context: ID3D11DeviceContext,
  device: ID3D11Device,
  factory: IDXGIFactory1,
  output: IDXGIOutput1,
  source: Source,
  size: SizeInt32,
  rotation: DXGI_MODE_ROTATION,
}

impl Desktop {
  fn new(source: Source) -> Result<Self> {
    source.verify_screen()?;
    let (_, _, bounds) = source.screen_details().ok_or(RO_E_CLOSED)?;
    let size = logical_size(bounds)?;
    // SAFETY: all DXGI and D3D objects are created and used exclusively by
    // this worker. UNKNOWN is required with an explicit graphics adapter.
    unsafe {
      let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
      let (adapter, output) = find_output(&factory, &source)?;
      let (mut device, mut context) = (None, None);
      D3D11CreateDevice(
        &adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        None,
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        Some(&mut context),
      )?;
      let device = device.ok_or(E_POINTER)?;
      let context = context.ok_or(E_POINTER)?;
      source.verify_screen()?;
      if !factory.IsCurrent().as_bool() {
        return Err(RO_E_CLOSED.into());
      }
      let duplication = output.DuplicateOutput(&device)?;
      let desc = duplication.GetDesc();
      let rotation = desc.Rotation;
      // Defer allocation until DXGI supplies an actual resource descriptor.
      source.verify_screen()?;
      let reader = Self {
        duplication,
        staging: Readback::new(None),
        reduction: Reduction::default(),
        input: None,
        layout: None,
        pending: false,
        context,
        device,
        factory,
        output,
        source,
        size,
        rotation,
      };
      reader.verify()?;
      Ok(reader)
    }
  }

  fn verify(&self) -> Result<()> {
    let (handle, device, bounds) = self.source.screen_details().ok_or(RO_E_CLOSED)?;
    // SAFETY: no reacquisition or output substitution on topology change.
    unsafe {
      if !self.factory.IsCurrent().as_bool()
        || !belongs_to(&self.output.GetDesc()?, handle, device, bounds)
      {
        return Err(RO_E_CLOSED.into());
      }
    }
    Ok(())
  }

  fn prepare(&mut self, resolution: u32) -> Result<SizeInt32> {
    // A static screen is not required to deliver a second frame. Stage the
    // first image once and keep it through any IPC buffer enlargement.
    self.verify()?;
    if self.pending {
      return Ok(self.size);
    }
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    // SAFETY: the two output slots outlive the call. A frame is owned only
    // after a successful acquisition, never on a timeout or access loss.
    let next = unsafe {
      self
        .duplication
        .AcquireNextFrame(0, &mut info, &mut resource)
    };
    match next {
      Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(self.size),
      Err(e) => return Err(e),
      Ok(()) => (),
    }
    let frame = Frame(&self.duplication);
    let texture: ID3D11Texture2D = resource.as_ref().ok_or(E_POINTER)?.cast()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: a successful AcquireNextFrame pins this single BGRA surface.
    unsafe { texture.GetDesc(&mut desc) };
    let input = Layout::from_texture(&desc, self.rotation)?;
    if self.input == Some(input) && pointer_only(&info) {
      // The PCM reader, periodic refresh and live quality changes still run.
      self.verify()?;
      frame.release()?;
      return Ok(self.size);
    }
    self.verify()?;
    let display = super::output_size(input.display, resolution);
    let raw = oriented_size(display, self.rotation)?;
    let scaled = if input.format == DXGI_FORMAT_B8G8R8A8_UNORM {
      self
        .reduction
        .run(&self.device, &self.context, &texture, input.raw, raw)
    } else {
      self.reduction.clear();
      None
    };
    let layout = if scaled.is_some() {
      Layout {
        raw,
        display,
        format: input.format,
      }
    } else {
      input
    };
    if self.layout != Some(layout) {
      self.staging = Readback::new(None);
    }
    self
      .staging
      .prepare(|| wgc::staging_texture_for(&self.device, layout.raw, layout.format))?;
    let staging = self.staging.get().ok_or(E_POINTER)?;
    // SAFETY: both resources belong to this device. Subresource zero has the
    // exact format/extent checked above, even with multiple mips or slices.
    unsafe {
      self.context.CopySubresourceRegion(
        staging,
        0,
        0,
        0,
        0,
        scaled.as_ref().unwrap_or(&texture),
        0,
        None,
      );
    }
    frame.release()?;
    self.layout = Some(layout);
    self.input = Some(input);
    self.size = input.display;
    self.pending = true;
    Ok(self.size)
  }

  fn read(&mut self, out: &mut [u8]) -> Result<Option<(u32, u32)>> {
    if !self.pending {
      self.staging.idle(std::time::Instant::now());
      if self.staging.get().is_none() {
        self.reduction.clear();
      }
      return Ok(None);
    }
    let texture = self.staging.get().ok_or(E_POINTER)?;
    let layout = self.layout.ok_or(E_POINTER)?;
    self.verify()?;
    // SAFETY: Map synchronizes the staged copy. The RAII guard pairs each
    // successful map with one unmap, including early exits.
    unsafe {
      let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
      self
        .context
        .Map(texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
      let mapping = Mapping(&self.context, texture);
      self.device.GetDeviceRemovedReason()?;
      copy_mapped(&mapped, layout, self.rotation, out)?;
      drop(mapping);
      self.device.GetDeviceRemovedReason()?;
    }
    self.pending = false;
    Ok(Some((
      layout.display.Width as u32,
      layout.display.Height as u32,
    )))
  }
}

const TILE_SIDE: usize = 64;
type RotationTile = [[u8; TILE_SIDE * 4]; TILE_SIDE];

// SAFETY: caller keeps the staging texture mapped for read and supplies its
// checked dimensions. Never treat potentially uninitialized pitch padding as
// an initialized slice, even in the rotated case.
unsafe fn copy_mapped(
  mapped: &D3D11_MAPPED_SUBRESOURCE,
  layout: Layout,
  rotation: DXGI_MODE_ROTATION,
  out: &mut [u8],
) -> Result<()> {
  let total =
    super::capacity(layout.raw.Width, layout.raw.Height).map_err(|_| Error::from(E_BOUNDS))?;
  let (width, height) = (layout.raw.Width as u32, layout.raw.Height as u32);
  let out = out.get_mut(..total).ok_or(E_BOUNDS)?;
  let pitch = mapped.RowPitch as usize;
  let row = width as usize * 4;
  let stride = pixels::pixel_bytes(layout.format)?;
  let active = width as usize * stride;
  if mapped.pData.is_null() || pitch < active || pitch > isize::MAX as usize / height as usize {
    return Err(E_FAIL.into());
  }
  let base = mapped.pData.cast::<u8>();
  if layout.format == DXGI_FORMAT_B8G8R8A8_UNORM && pitch == row {
    // SAFETY: all bytes are active pixels in the contiguous mapping.
    let src = unsafe { std::slice::from_raw_parts(base, total) };
    return pixels::copy_bgra(src, row, width, height, rotation, out);
  }
  match rotation {
    DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED | DXGI_MODE_ROTATION_ROTATE180 => {
      let reverse = rotation == DXGI_MODE_ROTATION_ROTATE180;
      for (y, dest) in out.chunks_exact_mut(row).enumerate() {
        let line = if reverse { height as usize - 1 - y } else { y };
        // SAFETY: checked row size and span. No padding or extra lines copied.
        let src = unsafe { std::slice::from_raw_parts(base.add(line * pitch), active) };
        pixels::convert_row(layout.format, src, dest)?;
        if reverse {
          dest.as_chunks_mut::<4>().0.reverse();
        }
      }
    }
    DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270 => {
      // A 16 KiB tile keeps both reads and writes local. Convert only active
      // source bytes, then transpose directly into the final buffer.
      let mut tile: RotationTile = [[0; TILE_SIDE * 4]; TILE_SIDE];
      let clockwise = rotation == DXGI_MODE_ROTATION_ROTATE90;
      let (w, h) = (width as usize, height as usize);
      let dst = out.as_chunks_mut::<4>().0;
      for y in (0..h).step_by(TILE_SIDE) {
        let lines = TILE_SIDE.min(h - y);
        for x in (0..w).step_by(TILE_SIDE) {
          let count = TILE_SIDE.min(w - x);
          let out_y = if clockwise { x } else { w - x - count };
          for (i, buf) in tile[..lines].iter_mut().enumerate() {
            let line = if clockwise { h - 1 - y - i } else { y + i };
            // SAFETY: this tile spans only active pixels of a mapped row.
            let src = unsafe {
              std::slice::from_raw_parts(base.add(line * pitch + x * stride), count * stride)
            };
            pixels::convert_row(layout.format, src, &mut buf[..count * 4])?;
          }
          let rows = dst[out_y * h..(out_y + count) * h].chunks_exact_mut(h);
          for (i, dest) in rows.enumerate() {
            let col = if clockwise { i } else { count - i - 1 };
            for (out, src) in dest[y..y + lines].iter_mut().zip(&tile) {
              *out = src.as_chunks::<4>().0[col];
            }
          }
        }
      }
    }
    _ => return Err(E_INVALIDARG.into()),
  }
  Ok(())
}

struct Mapping<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for Mapping<'_> {
  fn drop(&mut self) {
    // SAFETY: always paired with successful Map, on the same thread.
    unsafe { self.0.Unmap(self.1, 0) };
  }
}
struct Frame<'a>(&'a IDXGIOutputDuplication);
impl Frame<'_> {
  fn release(self) -> Result<()> {
    // SAFETY: exactly one release even if it reports an output change.
    let result = unsafe { self.0.ReleaseFrame() };
    std::mem::forget(self);
    result
  }
}
impl Drop for Frame<'_> {
  fn drop(&mut self) {
    // SAFETY: only reached if copying a successfully acquired frame failed.
    unsafe {
      let _ = self.0.ReleaseFrame();
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use ::windows::core::BOOL;

  #[test]
  fn skip_only_metadata_updates_with_no_new_desktop_pixels() {
    let update = DXGI_OUTDUPL_FRAME_INFO {
      LastMouseUpdateTime: 123,
      ..Default::default()
    };
    assert!(pointer_only(&update));
    for info in [
      DXGI_OUTDUPL_FRAME_INFO::default(),
      DXGI_OUTDUPL_FRAME_INFO {
        LastPresentTime: 123,
        ..update
      },
      DXGI_OUTDUPL_FRAME_INFO {
        AccumulatedFrames: 1,
        ..update
      },
      DXGI_OUTDUPL_FRAME_INFO {
        TotalMetadataBufferSize: 64,
        ..update
      },
      DXGI_OUTDUPL_FRAME_INFO {
        ProtectedContentMaskedOut: BOOL(1),
        ..update
      },
    ] {
      assert!(!pointer_only(&info));
    }
  }

  #[test]
  fn monitor_match_is_exact_even_with_two_identical_display_sizes() {
    let bounds = RECT {
      left: -1920,
      top: 0,
      right: 0,
      bottom: 1080,
    };
    let monitor = HMONITOR(17usize as _);
    let mut device = [0u16; 32];
    device[0] = 65;
    let original = DXGI_OUTPUT_DESC {
      Monitor: monitor,
      DeviceName: device,
      DesktopCoordinates: bounds,
      AttachedToDesktop: BOOL(1),
      ..Default::default()
    };
    assert!(belongs_to(&original, monitor, &device, bounds));
    let mut changed = original;
    changed.Monitor = HMONITOR(18usize as _);
    assert!(!belongs_to(&changed, monitor, &device, bounds));
    changed = original;
    changed.DeviceName[0] = 66;
    assert!(!belongs_to(&changed, monitor, &device, bounds));
    changed = original;
    changed.AttachedToDesktop = BOOL(0);
    assert!(!belongs_to(&changed, monitor, &device, bounds));
    changed = original;
    changed.DesktopCoordinates.left = 0;
    assert!(!belongs_to(&changed, monitor, &device, bounds));
    assert_eq!(
      logical_size(bounds).unwrap(),
      SizeInt32 {
        Width: 1920,
        Height: 1080
      }
    );
    assert!(logical_size(RECT::default()).is_err());
  }

  fn texture(width: u32, height: u32) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC {
      Width: width,
      Height: height,
      Format: DXGI_FORMAT_B8G8R8A8_UNORM,
      MipLevels: 1,
      ArraySize: 1,
      ..Default::default()
    };
    desc.SampleDesc.Count = 1;
    desc
  }

  #[test]
  fn rotated_static_refresh_and_new_pixels_survive_idle_reclamation() {
    use std::time::{Duration, Instant};
    let rotation = DXGI_MODE_ROTATION_ROTATE90;
    let layout = Layout::from_texture(&texture(3, 2), rotation).unwrap();
    let mut scratch = Readback::new(None);
    let mut video = [0x99; 28];
    let start = Instant::now();
    for (second, offset) in [(0, 0u8), (40, 10)] {
      scratch
        .prepare::<()>(|| Ok([1u8, 2, 3, 4, 5, 6].map(|n| [n + offset; 4])))
        .unwrap();
      let pixels = scratch.get().unwrap();
      let mapped = D3D11_MAPPED_SUBRESOURCE {
        pData: pixels.as_ptr().cast_mut().cast(),
        RowPitch: 12,
        DepthPitch: 24,
      };
      // SAFETY: immutable 3x2 synthetic array, valid for the entire read.
      unsafe { copy_mapped(&mapped, layout, rotation, &mut video) }.unwrap();
      let now = start + Duration::from_secs(second);
      scratch.idle(now);
      scratch.idle(now + Duration::from_secs(3));
      assert!(scratch.get().is_none());
      let dimensions = Some((layout.display.Width as u32, layout.display.Height as u32));
      assert_eq!(
        super::super::repeat_frame(dimensions, false, Duration::from_secs(1)),
        Some((2, 3))
      );
      let mut compact = [0x77; 28];
      super::super::compact_frame(&video, &mut compact, 24);
      assert_eq!(
        compact[..24],
        [4, 1, 5, 2, 6, 3].map(|n| [n + offset; 4]).concat()
      );
      assert_eq!(compact[24..], [0; 4]);
    }
  }

  #[test]
  fn physical_surface_sizes_are_independent_of_monitor_coordinates() {
    // At 150% scaling the old 2560x1440 estimate was too small for 4K.
    let budget = super::super::capacity(2560, 1440).unwrap();
    let mut desc = texture(3840, 2160);
    desc.MipLevels = 3;
    desc.ArraySize = 2;
    let layout = Layout::from_texture(&desc, DXGI_MODE_ROTATION_IDENTITY).unwrap();
    assert_eq!(
      layout.display,
      SizeInt32 {
        Width: 3840,
        Height: 2160
      }
    );
    assert!(super::super::capacity(layout.display.Width, layout.display.Height).unwrap() > budget);
    let portrait = Layout::from_texture(&desc, DXGI_MODE_ROTATION_ROTATE270).unwrap();
    assert_eq!(
      portrait.display,
      SizeInt32 {
        Width: 2160,
        Height: 3840
      }
    );
    assert_eq!(portrait.raw, layout.raw);
    let small = Layout::from_texture(&texture(1920, 1080), DXGI_MODE_ROTATION_IDENTITY).unwrap();
    assert!(super::super::capacity(small.display.Width, small.display.Height).unwrap() < budget);
  }

  #[test]
  fn unsupported_format_and_invalid_extent_are_distinct() {
    let normal = DXGI_MODE_ROTATION_IDENTITY;
    let mut desc = texture(1920, 1080);
    desc.Format = DXGI_FORMAT(0);
    assert_eq!(
      Layout::from_texture(&desc, normal).unwrap_err().code(),
      DXGI_ERROR_UNSUPPORTED
    );
    for dim in [0, 16385, u32::MAX] {
      assert_eq!(
        Layout::from_texture(&texture(dim, 8), normal)
          .unwrap_err()
          .code(),
        E_BOUNDS
      );
    }
    let mut desc = texture(1920, 1080);
    desc.SampleDesc.Count = 4;
    assert_eq!(
      Layout::from_texture(&desc, normal).unwrap_err().code(),
      DXGI_ERROR_UNSUPPORTED
    );
  }

  #[test]
  fn converted_surface_uses_input_pitch_and_fixed_output_pixel_size() {
    use ::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
    let mut desc = texture(1, 2);
    desc.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let layout = Layout::from_texture(&desc, DXGI_MODE_ROTATION_IDENTITY).unwrap();
    let mut rows = [
      0x00, 0x3c, 0, 0, 0, 0, 0x00, 0x3c, 0xab, 0xcd, 0xef, 0xff, 0, 0, 0, 0, 0x00, 0x3c, 0x00,
      0x3cu8,
    ];
    let mut mapping = D3D11_MAPPED_SUBRESOURCE {
      pData: rows.as_mut_ptr().cast(),
      RowPitch: 12,
      DepthPitch: rows.len() as u32,
    };
    let mut out = [0xaa; 12];
    // SAFETY: local fixture only. Last row ends immediately after its pixels.
    unsafe {
      copy_mapped(&mapping, layout, DXGI_MODE_ROTATION_IDENTITY, &mut out).unwrap();
      assert_eq!(
        out,
        [0, 0, 255, 255, 255, 0, 0, 255, 0xaa, 0xaa, 0xaa, 0xaa]
      );
      mapping.RowPitch = 4;
      assert!(copy_mapped(&mapping, layout, DXGI_MODE_ROTATION_IDENTITY, &mut out).is_err());
    }
  }

  #[test]
  fn tiled_conversion_matches_full_frame_for_padded_and_partial_tiles() {
    use ::windows::Win32::Graphics::Dxgi::Common::{
      DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    };
    assert_eq!(std::mem::size_of::<RotationTile>(), 16 * 1024);
    for (w, h) in [(1, 1), (1, 65), (67, 1), (64, 64), (131, 69)] {
      for format in [
        DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
      ] {
        let mut desc = texture(w as u32, h as u32);
        desc.Format = format;
        let active = w * pixels::pixel_bytes(format).unwrap();
        for pad in [0, 7] {
          let pitch = active + pad;
          // Last row ends at its last pixel. No access to trailing padding.
          let mut data: Vec<u8> = (0..pitch * h - pad).map(|i| (i % 251) as u8).collect();
          let mut packed = vec![0u8; w * h * 4];
          for (input, row) in data.chunks(pitch).zip(packed.chunks_exact_mut(w * 4)) {
            pixels::convert_row(format, &input[..active], row).unwrap();
          }
          let mapped = D3D11_MAPPED_SUBRESOURCE {
            pData: data.as_mut_ptr().cast(),
            RowPitch: pitch as u32,
            DepthPitch: data.len() as u32,
          };
          for rotation in [
            DXGI_MODE_ROTATION_UNSPECIFIED,
            DXGI_MODE_ROTATION_IDENTITY,
            DXGI_MODE_ROTATION_ROTATE90,
            DXGI_MODE_ROTATION_ROTATE180,
            DXGI_MODE_ROTATION_ROTATE270,
          ] {
            let layout = Layout::from_texture(&desc, rotation).unwrap();
            let mut expected = vec![0xaa; packed.len() + 16];
            let mut out = expected.clone();
            pixels::copy_bgra(
              &packed,
              w * 4,
              desc.Width,
              desc.Height,
              rotation,
              &mut expected,
            )
            .unwrap();
            // SAFETY: mapped references the synthetic allocation above.
            unsafe { copy_mapped(&mapped, layout, rotation, &mut out) }.unwrap();
            assert_eq!(out, expected, "{w}x{h} {format:?} pad={pad} {rotation:?}");
          }
        }
      }
    }
  }

  #[test]
  fn mapped_synthetic_frame_matches_display_orientation_and_leaves_audio_untouched() {
    let size = SizeInt32 {
      Width: 2,
      Height: 3,
    };
    let rotation = DXGI_MODE_ROTATION_ROTATE90;
    assert_eq!(
      oriented_size(size, rotation).unwrap(),
      SizeInt32 {
        Width: 3,
        Height: 2
      }
    );
    assert_eq!(
      oriented_size(size, DXGI_MODE_ROTATION_IDENTITY).unwrap(),
      size
    );
    assert!(oriented_size(size, DXGI_MODE_ROTATION(999)).is_err());
    let layout = Layout {
      raw: SizeInt32 {
        Width: 3,
        Height: 2,
      },
      display: size,
      format: DXGI_FORMAT_B8G8R8A8_UNORM,
    };
    for pitch in [12, 16] {
      let mut pixels = vec![0xff; pitch * 2];
      for i in 0..6 {
        let start = (i / 3) * pitch + (i % 3) * 4;
        pixels[start..start + 4].fill((i + 1) as u8);
      }
      let mut out = [0x88; 28];
      let mut mapping = D3D11_MAPPED_SUBRESOURCE {
        pData: pixels.as_mut_ptr().cast(),
        RowPitch: pitch as u32,
        DepthPitch: pixels.len() as u32,
      };
      // SAFETY: only the local vector above, no capture, device or monitor.
      unsafe {
        copy_mapped(&mapping, layout, rotation, &mut out).unwrap();
        assert_eq!(out[..24], [4, 1, 5, 2, 6, 3].map(|b| [b; 4]).concat());
        copy_mapped(&mapping, layout, DXGI_MODE_ROTATION_IDENTITY, &mut out).unwrap();
        assert_eq!(out[..24], [1, 2, 3, 4, 5, 6].map(|b| [b; 4]).concat());
        assert_eq!(out[24..], [0x88; 4]);
        let old = out;
        assert!(copy_mapped(&mapping, layout, rotation, &mut out[..23]).is_err());
        mapping.RowPitch = 11;
        assert!(copy_mapped(&mapping, layout, rotation, &mut out).is_err());
        assert_eq!(out, old);
      }
    }
  }
}
