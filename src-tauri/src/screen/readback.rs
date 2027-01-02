//! A staging texture is scratch space for one copy, never the canonical
//! last frame. Keep it warm for movement but return it after a quiet spell.
use ::windows::{
  Graphics::SizeInt32,
  Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D},
};
use std::time::{Duration, Instant};

// Keep device-specific state only while downscaling. On unsupported hardware
// switch back to native-size readback and WebCodecs for the rest of the share.
#[derive(Default)]
pub(super) struct Reduction {
  active: Option<Box<super::scale::Scaler>>,
  disabled: bool,
}

impl Reduction {
  pub(super) fn clear(&mut self) {
    self.active = None;
  }

  pub(super) fn run(
    &mut self,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    source: &ID3D11Texture2D,
    input: SizeInt32,
    output: SizeInt32,
  ) -> Option<ID3D11Texture2D> {
    if input == output || self.disabled {
      self.clear();
      return None;
    }
    let scaler = self.active.get_or_insert_with(Box::default);
    match scaler.scale(device, context, source, input, output) {
      Ok(texture) => Some(texture),
      Err(e) => {
        crate::log!("RustCord share scale 0x{:08X}", e.code().0);
        self.clear();
        self.disabled = true;
        None
      }
    }
  }
}

const IDLE: Duration = Duration::from_secs(3);
// A source that updates every few seconds must not churn full-size textures.
const MIN_RELEASE_INTERVAL: Duration = Duration::from_secs(30);

pub(super) struct Readback<T> {
  texture: Option<T>,
  idle_since: Option<Instant>,
  last_release: Option<Instant>,
}

impl<T> Readback<T> {
  pub(super) fn new(texture: Option<T>) -> Self {
    Self {
      texture,
      idle_since: None,
      last_release: None,
    }
  }

  pub(super) fn get(&self) -> Option<&T> {
    self.texture.as_ref()
  }

  pub(super) fn prepare<E>(&mut self, create: impl FnOnce() -> Result<T, E>) -> Result<(), E> {
    self.idle_since = None;
    if self.texture.is_none() {
      self.texture = Some(create()?);
    }
    Ok(())
  }

  // Only called after a poll with no new picture. IPC refreshes and PCM
  // still use the backing buffer and must not extend the texture's lifetime.
  pub(super) fn idle(&mut self, now: Instant) {
    if self.texture.is_some()
      && now.saturating_duration_since(*self.idle_since.get_or_insert(now)) >= IDLE
      && self
        .last_release
        .is_none_or(|last| now.saturating_duration_since(last) >= MIN_RELEASE_INTERVAL)
    {
      self.texture = None;
      self.idle_since = None;
      self.last_release = Some(now);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn sporadic_images_and_a_burst_do_not_churn_textures() {
    let start = Instant::now();
    let mut scratch = Readback::new(Some(0));
    let mut allocations = 0;
    for tick in 0..=320 {
      if tick > 0 && tick % 40 == 0 {
        scratch
          .prepare::<()>(|| {
            allocations += 1;
            Ok(allocations)
          })
          .unwrap();
      } else {
        scratch.idle(start + Duration::from_millis(tick * 100));
      }
    }
    assert_eq!(allocations, 1);
    for tick in 0..1200 {
      scratch
        .prepare::<()>(|| panic!("reallocated during motion"))
        .unwrap();
      scratch.idle(start + Duration::from_secs(33) + Duration::from_secs_f64(tick as f64 / 120.0));
    }
    assert_eq!(scratch.get(), Some(&1));
    scratch.idle(start + Duration::from_secs(46));
    assert_eq!(scratch.get(), None);
  }

  #[test]
  fn idle_readback_releases_scratch_only_and_recreates_it_on_demand() {
    let start = Instant::now();
    let bytes = 3840 * 2160 * 4;
    // Private synthetic memory, without a display, D3D device or capture.
    let mut scratch = Readback::new(Some(vec![0x42u8; bytes]));
    let retained = |slot: &Readback<Vec<u8>>| slot.get().map_or(0, Vec::capacity);
    let before = retained(&scratch);
    assert_eq!(before, 33_177_600);
    scratch.idle(start);
    scratch.idle(start + IDLE - Duration::from_millis(1));
    scratch
      .prepare::<()>(|| panic!("reallocated a warm texture"))
      .unwrap();
    // One new image restarts the full grace period.
    scratch.idle(start + IDLE);
    scratch.idle(start + IDLE * 2 - Duration::from_millis(1));
    assert_eq!(retained(&scratch), before);
    scratch.idle(start + IDLE * 2);
    assert_eq!(retained(&scratch), 0);
    println!(
      "4K synthetic readback bytes: {before} -> {}",
      retained(&scratch)
    );
    assert_eq!(scratch.prepare(|| Err("allocation")), Err("allocation"));
    assert!(scratch.get().is_none());
    scratch.prepare::<()>(|| Ok(vec![0x55; 16])).unwrap();
    assert_eq!(scratch.get().unwrap(), &[0x55; 16]);
  }
}
