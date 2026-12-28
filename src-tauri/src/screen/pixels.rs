//! Convert an unrotated DXGI texture to tightly packed, display-oriented BGRA.
use ::windows::{
  Win32::{
    Foundation::{E_BOUNDS, E_INVALIDARG},
    Graphics::Dxgi::{
      Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_TYPELESS, DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_FORMAT_B8G8R8X8_TYPELESS, DXGI_FORMAT_B8G8R8X8_UNORM,
        DXGI_FORMAT_B8G8R8X8_UNORM_SRGB, DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
        DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
        DXGI_MODE_ROTATION_UNSPECIFIED,
      },
      DXGI_ERROR_UNSUPPORTED,
    },
  },
  core::Result,
};
use std::sync::LazyLock;

pub(super) fn pixel_bytes(format: DXGI_FORMAT) -> Result<usize> {
  match format {
    DXGI_FORMAT_B8G8R8A8_UNORM
    | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
    | DXGI_FORMAT_B8G8R8A8_TYPELESS
    | DXGI_FORMAT_B8G8R8X8_UNORM
    | DXGI_FORMAT_B8G8R8X8_UNORM_SRGB
    | DXGI_FORMAT_B8G8R8X8_TYPELESS
    | DXGI_FORMAT_R8G8B8A8_UNORM
    | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
    | DXGI_FORMAT_R8G8B8A8_TYPELESS
    | DXGI_FORMAT_R10G10B10A2_UNORM => Ok(4),
    DXGI_FORMAT_R16G16B16A16_FLOAT => Ok(8),
    _ => Err(DXGI_ERROR_UNSUPPORTED.into()),
  }
}

// Map binary16 scRGB to SDR once, avoiding per-frame floating-point powers.
// Each entry holds sRGB color and linear alpha, both clamped to 8 bits.
static SCRGB: LazyLock<Vec<[u8; 2]>> = LazyLock::new(|| {
  (0u32..=0xffff)
    .map(|bits| {
      let linear = match bits {
        0..=0x03ff => bits as f32 / 16_777_216.0,
        0x0400..=0x3bff => f32::from_bits((bits << 13) + (112 << 23)),
        0x3c00..=0x7c00 => 1.0,
        _ => 0.0, // Negative values and NaNs.
      };
      let color = if linear <= 0.0031308 {
        12.92 * linear
      } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
      };
      [
        (255.0 * color).round() as u8,
        (255.0 * linear).round() as u8,
      ]
    })
    .collect()
});

/// Both slices cover precisely one active row, excluding the source pitch padding.
pub(super) fn convert_row(format: DXGI_FORMAT, src: &[u8], dst: &mut [u8]) -> Result<()> {
  let stride = pixel_bytes(format)?;
  if !src.len().is_multiple_of(stride) || dst.len() != src.len() / stride * 4 {
    return Err(E_BOUNDS.into());
  }
  match format {
    DXGI_FORMAT_R8G8B8A8_UNORM
    | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
    | DXGI_FORMAT_R8G8B8A8_TYPELESS => {
      for (&[r, g, b, a], out) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
      {
        *out = [b, g, r, a];
      }
    }
    DXGI_FORMAT_R10G10B10A2_UNORM => {
      let scale = |v: u32| (((v & 1023) * 255 + 511) / 1023) as u8;
      for (&bytes, out) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
      {
        let word = u32::from_le_bytes(bytes);
        *out = [
          scale(word >> 20),
          scale(word >> 10),
          scale(word),
          ((word >> 30) * 85) as u8,
        ];
      }
    }
    DXGI_FORMAT_R16G16B16A16_FLOAT => {
      let table = LazyLock::force(&SCRGB);
      let channel = |a, b| table[u16::from_le_bytes([a, b]) as usize];
      for (&[r, rr, g, gg, b, bb, a, aa], out) in src
        .as_chunks::<8>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
      {
        *out = [
          channel(b, bb)[0],
          channel(g, gg)[0],
          channel(r, rr)[0],
          channel(a, aa)[1],
        ];
      }
    }
    // The remaining validated formats are already BGRA or BGRX. The video
    // consumer ignores the fourth byte for BGRX.
    _ => dst.copy_from_slice(src),
  }
  Ok(())
}

/// Width and height describe the raw texture. A quarter turn produces
/// height columns and width rows. Leave bytes beyond the active frame alone.
pub(super) fn copy_bgra(
  bytes: &[u8],
  pitch: usize,
  width: u32,
  height: u32,
  rotation: DXGI_MODE_ROTATION,
  output: &mut [u8],
) -> Result<()> {
  if width == 0 || height == 0 {
    return Err(E_INVALIDARG.into());
  }
  let (w, h) = (width as usize, height as usize);
  let row = w.checked_mul(4).ok_or(E_BOUNDS)?;
  if pitch < row {
    return Err(E_INVALIDARG.into());
  }
  // Validate both slices before writing. The last row need not have trailing
  // padding, and no row padding may ever reach the outgoing frame.
  let span = (h - 1)
    .checked_mul(pitch)
    .and_then(|offset| offset.checked_add(row))
    .ok_or(E_BOUNDS)?;
  let src = bytes.get(..span).ok_or(E_BOUNDS)?;
  let dst = output
    .get_mut(..row.checked_mul(h).ok_or(E_BOUNDS)?)
    .ok_or(E_BOUNDS)?;

  match rotation {
    DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED => {
      if row == pitch {
        dst.copy_from_slice(src);
      } else {
        for (out, input) in dst.chunks_exact_mut(row).zip(src.chunks(pitch)) {
          out.copy_from_slice(&input[..row]);
        }
      }
    }
    DXGI_MODE_ROTATION_ROTATE180 => {
      let pixels = dst.as_chunks_mut::<4>().0;
      for (out, input) in pixels.chunks_exact_mut(w).rev().zip(src.chunks(pitch)) {
        for (pixel, value) in out.iter_mut().rev().zip(input[..row].as_chunks::<4>().0) {
          *pixel = *value;
        }
      }
    }
    DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270 => {
      // Traverse short strips of source columns so only a small number of
      // output scanlines are active at once. No temporary image is needed.
      let pixels = dst.as_chunks_mut::<4>().0;
      let clockwise = rotation == DXGI_MODE_ROTATION_ROTATE90;
      for first in (0..w).step_by(32) {
        let end = (first + 32).min(w);
        let strip = &mut pixels[first * h..end * h];
        for (y, input) in src.chunks(pitch).enumerate() {
          let line = input[..row].as_chunks::<4>().0;
          let rows = strip.chunks_exact_mut(h);
          if clockwise {
            for (out, value) in rows.zip(&line[first..end]) {
              out[h - 1 - y] = *value;
            }
          } else {
            for (out, value) in rows.zip(line[w - end..w - first].iter().rev()) {
              out[y] = *value;
            }
          }
        }
      }
    }
    _ => return Err(E_INVALIDARG.into()),
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn converts_active_rows_to_bgra8() {
    let mut dst = [0; 4];
    for format in [
      DXGI_FORMAT_B8G8R8A8_UNORM,
      DXGI_FORMAT_B8G8R8X8_TYPELESS,
      DXGI_FORMAT_B8G8R8X8_UNORM_SRGB,
    ] {
      convert_row(format, &[1, 2, 3, 4], &mut dst).unwrap();
      assert_eq!(dst, [1, 2, 3, 4]);
    }
    convert_row(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, &[1, 2, 3, 4], &mut dst).unwrap();
    assert_eq!(dst, [3, 2, 1, 4]);
    let packed = (1023_u32 | (512 << 10) | (2 << 30)).to_le_bytes();
    convert_row(DXGI_FORMAT_R10G10B10A2_UNORM, &packed, &mut dst).unwrap();
    assert_eq!(dst, [0, 128, 255, 170]);
    let scrgb = [0x4000_u16, 0x3800, 0xbc00, 0x3800]
      .map(u16::to_le_bytes)
      .concat();
    convert_row(DXGI_FORMAT_R16G16B16A16_FLOAT, &scrgb, &mut dst).unwrap();
    assert_eq!(dst, [0, 188, 255, 128]);
  }

  #[test]
  fn row_size_or_format_errors_leave_output_untouched() {
    let mut dst = [7; 4];
    for len in [0, 4, 7, 9, 16] {
      let err = convert_row(DXGI_FORMAT_R16G16B16A16_FLOAT, &[0; 16][..len], &mut dst).unwrap_err();
      assert_eq!(err.code(), E_BOUNDS);
    }
    let err = convert_row(DXGI_FORMAT(0), &[0; 4], &mut dst).unwrap_err();
    assert_eq!(err.code(), DXGI_ERROR_UNSUPPORTED);
    assert_eq!(dst, [7; 4]);
  }

  #[test]
  fn orientation_preserves_channels_and_excludes_padding() {
    let pixel = |n: u8| [n, n + 10, n + 20, n + 30];
    let mut padded = [1, 2, 3].map(pixel).concat();
    padded.extend([0xfa; 5]);
    padded.extend([4, 5, 6].map(pixel).concat());
    for (rotation, order) in [
      (DXGI_MODE_ROTATION_UNSPECIFIED, [1, 2, 3, 4, 5, 6]),
      (DXGI_MODE_ROTATION_IDENTITY, [1, 2, 3, 4, 5, 6]),
      (DXGI_MODE_ROTATION_ROTATE90, [4, 1, 5, 2, 6, 3]),
      (DXGI_MODE_ROTATION_ROTATE180, [6, 5, 4, 3, 2, 1]),
      (DXGI_MODE_ROTATION_ROTATE270, [3, 6, 2, 5, 1, 4]),
    ] {
      let mut dst = [0xaa; 28];
      copy_bgra(&padded, 17, 3, 2, rotation, &mut dst).unwrap();
      assert_eq!(&dst[..24], order.map(pixel).concat().as_slice());
      assert_eq!(&dst[24..], &[0xaa; 4]);
    }
  }

  #[test]
  fn quarter_turns_round_trip_across_partial_strips() {
    let src: Vec<u8> = (0..33 * 35 * 4).map(|i| (i % 251) as u8).collect();
    let mut rotated = vec![0; src.len()];
    let mut dst = vec![0; src.len()];
    copy_bgra(
      &src,
      33 * 4,
      33,
      35,
      DXGI_MODE_ROTATION_ROTATE90,
      &mut rotated,
    )
    .unwrap();
    copy_bgra(
      &rotated,
      35 * 4,
      35,
      33,
      DXGI_MODE_ROTATION_ROTATE270,
      &mut dst,
    )
    .unwrap();
    assert_eq!(src, dst);
    copy_bgra(
      &src,
      33 * 4,
      33,
      35,
      DXGI_MODE_ROTATION_IDENTITY,
      &mut rotated,
    )
    .unwrap();
    assert_eq!(src, rotated);
  }

  #[test]
  fn malformed_textures_do_not_modify_the_destination() {
    let normal = DXGI_MODE_ROTATION_IDENTITY;
    for (pitch, w, h, rotation, expected) in [
      (4, 0, 1, normal, E_INVALIDARG),
      (4, 1, 0, normal, E_INVALIDARG),
      (7, 2, 2, normal, E_INVALIDARG),
      (8, 2, 2, DXGI_MODE_ROTATION(999), E_INVALIDARG),
      (9, 2, 2, normal, E_BOUNDS),
      (usize::MAX, 1, 2, normal, E_BOUNDS),
      (usize::MAX, u32::MAX, u32::MAX, normal, E_BOUNDS),
    ] {
      let mut dst = [0xff; 16];
      let err = copy_bgra(&[0; 16], pitch, w, h, rotation, &mut dst).unwrap_err();
      assert_eq!(err.code(), expected);
      assert_eq!(dst, [0xff; 16]);
    }
    let mut short = [0xff; 15];
    let err = copy_bgra(&[0; 16], 8, 2, 2, normal, &mut short).unwrap_err();
    assert_eq!(err.code(), E_BOUNDS);
    assert_eq!(short, [0xff; 15]);
  }
}
