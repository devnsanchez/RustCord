//! Test-only drawing surface. All pixels start in a blank, private memory bitmap.
use ::windows::Win32::Graphics::Gdi::{
  BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
  DeleteDC, DeleteObject, GdiFlush, HDC, HGDIOBJ, SelectObject,
};
use std::{env, fs, io::Write, mem::size_of, path::PathBuf, ptr, slice};

struct Canvas {
  dc: HDC,
  bitmap: HGDIOBJ,
  previous: HGDIOBJ,
}

impl Drop for Canvas {
  fn drop(&mut self) {
    // SAFETY: restore the stock bitmap before releasing our objects, including
    // when an assertion fails during drawing or initialization.
    unsafe {
      if !self.previous.is_invalid() {
        let _ = SelectObject(self.dc, self.previous);
      }
      let _ = DeleteDC(self.dc);
      if !self.bitmap.is_invalid() {
        let _ = DeleteObject(self.bitmap);
      }
    }
  }
}

pub(super) fn render(name: &str, width: i32, height: i32, draw: impl FnOnce(HDC)) {
  assert!(width > 0 && height > 0);
  let bytes = (width as u32)
    .checked_mul(height as u32)
    .and_then(|n| n.checked_mul(4))
    .filter(|&n| n <= u32::MAX - 54 && n as usize <= isize::MAX as usize)
    .expect("invalid preview dimensions");
  let info = BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER {
      biSize: size_of::<BITMAPINFOHEADER>() as u32,
      biWidth: width,
      biHeight: -height, // Top-down rows, each already DWORD-aligned.
      biPlanes: 1,
      biBitCount: 32,
      biCompression: BI_RGB.0,
      biSizeImage: bytes,
      ..Default::default()
    },
    ..Default::default()
  };
  // SAFETY: private memory DC owned by this test on the current thread.
  let dc = unsafe { CreateCompatibleDC(None) };
  assert!(!dc.is_invalid());
  let mut canvas = Canvas {
    dc,
    bitmap: HGDIOBJ::default(),
    previous: HGDIOBJ::default(),
  };
  let mut bits = ptr::null_mut();
  // SAFETY: the uncompressed 32-bit bitmap owns exactly width * height * 4
  // bytes. Initialize every byte before any drawing, even outside painted areas.
  unsafe {
    canvas.bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
      .expect("memory bitmap")
      .into();
    assert!(!bits.is_null());
    ptr::write_bytes(bits.cast::<u8>(), 0, bytes as usize);
    canvas.previous = SelectObject(dc, canvas.bitmap);
    assert!(!canvas.previous.is_invalid());
  }
  draw(dc);
  // SAFETY: complete all drawing before reading the pixels. The selected
  // bitmap remains owned by canvas until after the last read.
  let pixels = unsafe {
    assert!(GdiFlush().as_bool());
    slice::from_raw_parts(bits.cast::<u8>(), bytes as usize)
  };
  assert!(
    pixels.as_chunks::<4>().0.iter().any(|p| p[..3] != pixels[..3]),
    "{name}: expected more than one RGB color"
  );

  let Some(dir) = env::var_os("RUSTCORD_PREVIEW_DIR").filter(|p| !p.is_empty()) else {
    return;
  };
  assert!(!name.is_empty() && !name.contains(['/', '\\', ':']));
  let dir = PathBuf::from(dir);
  fs::create_dir_all(&dir).expect("preview directory");
  // BITMAPFILEHEADER followed by a BITMAPINFOHEADER, without Rust padding.
  let mut header = [0u8; 54];
  header[..2].copy_from_slice(b"BM");
  header[2..6].copy_from_slice(&(54 + bytes).to_le_bytes());
  header[10..14].copy_from_slice(&54u32.to_le_bytes());
  header[14..18].copy_from_slice(&40u32.to_le_bytes());
  header[18..22].copy_from_slice(&width.to_le_bytes());
  header[22..26].copy_from_slice(&(-height).to_le_bytes());
  header[26..28].copy_from_slice(&1u16.to_le_bytes());
  header[28..30].copy_from_slice(&32u16.to_le_bytes());
  header[34..38].copy_from_slice(&bytes.to_le_bytes());
  let mut file = fs::File::create(dir.join(format!("{name}.bmp"))).expect("preview file");
  file.write_all(&header).expect("BMP header");
  file.write_all(pixels).expect("BMP pixels");
}
