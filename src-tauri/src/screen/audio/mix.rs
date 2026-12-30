//! Combine only the original render streams. The video thread never waits
//! for endpoint discovery, process activation, or another app to produce PCM.
use super::{Activation, FRAME_BYTES, Loopback, RATE, activate, finish, inclusion, sessions};
use crate::screen::{Apartment, audio_allowed};
use ::windows::{
  Win32::{
    Foundation::E_UNEXPECTED,
    System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
  },
  core::Result,
};
use std::{
  collections::VecDeque,
  sync::mpsc::{self, TryRecvError, TrySendError},
  thread,
  time::{Duration, Instant},
};

// Match the 10 ms stereo blocks consumed by the WebView audio generator.
const PERIOD: Duration = Duration::from_millis(10);
const BLOCK: usize = RATE as usize / 100 * FRAME_BYTES;
const SCAN: Duration = Duration::from_millis(750);
const MAX_APPS: usize = 32;
type Packet = [u8; BLOCK];

pub(super) struct Filtered {
  packets: mpsc::Receiver<Packet>,
  stop: mpsc::Sender<()>,
  worker: Option<thread::JoinHandle<()>>,
}

impl Filtered {
  pub(super) fn new(id: &str) -> Result<Self> {
    let (send, packets) = mpsc::sync_channel(15);
    let (stop, quit) = mpsc::channel();
    let key = id.to_owned();
    let worker = thread::Builder::new()
      .name("rustcord-audio".into())
      .spawn(move || {
        if let Err(e) = run(&key, send, quit) {
          crate::log!("RustCord share audio.filter 0x{:08X}", e.code().0 as u32);
        }
      })
      .map_err(|_| E_UNEXPECTED)?;
    Ok(Self {
      packets,
      stop,
      worker: Some(worker),
    })
  }

  pub(super) fn read(&self, out: &mut [u8]) -> Result<usize> {
    let mut copied = 0;
    for dst in out.as_chunks_mut::<BLOCK>().0 {
      match self.packets.try_recv() {
        Ok(packet) => dst.copy_from_slice(&packet),
        Err(TryRecvError::Empty) => break,
        Err(TryRecvError::Disconnected) => return Err(E_UNEXPECTED.into()),
      }
      copied += BLOCK;
    }
    Ok(copied)
  }
}

impl Drop for Filtered {
  fn drop(&mut self) {
    // No thread can keep reading after the share releases its reservation.
    let _ = self.stop.send(());
    if let Some(worker) = self.worker.take() {
      let _ = worker.join();
    }
  }
}

enum Stream {
  Starting(Activation, Instant),
  Playing(Loopback),
}

struct Input {
  owner: sessions::Owner,
  stream: Stream,
  queue: VecDeque<u8>,
}

impl Input {
  fn poll(&mut self, scratch: &mut [u8], id: &str) -> bool {
    if !self.owner.alive() {
      return false;
    }
    if let Stream::Starting(pending, until) = &self.stream {
      match pending.ready.try_recv() {
        Ok(()) if Instant::now() < *until && audio_allowed(id) => {
          let Ok(reader) = finish(pending.operation.clone()) else {
            return false;
          };
          if !self.owner.alive() || !audio_allowed(id) {
            return false;
          }
          self.stream = Stream::Playing(reader);
        }
        Err(TryRecvError::Empty) => return Instant::now() < *until,
        _ => return false,
      }
    }
    let Stream::Playing(reader) = &mut self.stream else {
      return false;
    };
    let Ok(bytes) = reader.read(scratch) else {
      return false;
    };
    self.queue.extend(&scratch[..bytes]);
    // Stay near live after a suspend or device stall. All sizes are multiples
    // of one complete stereo frame, including packets smaller than 10 ms.
    let excess = self.queue.len().saturating_sub(12 * BLOCK);
    self.queue.drain(..excess);
    true
  }
}

fn mix<'a>(inputs: impl Iterator<Item = &'a mut VecDeque<u8>>) -> Packet {
  let mut sums = [0i32; BLOCK / 2];
  for queue in inputs {
    let mut bytes = queue.drain(..BLOCK.min(queue.len()));
    for dst in &mut sums {
      let (Some(lo), Some(hi)) = (bytes.next(), bytes.next()) else {
        break;
      };
      *dst += i16::from_le_bytes([lo, hi]) as i32;
    }
  }
  let mut output = [0; BLOCK];
  for (sum, dst) in sums.into_iter().zip(output.as_chunks_mut::<2>().0) {
    dst.copy_from_slice(&(sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16).to_le_bytes());
  }
  output
}

fn refresh(inputs: &mut Vec<Input>, id: &str) -> Result<()> {
  let owners = sessions::allowed()?;
  inputs.retain(|input| input.owner.alive() && owners.iter().any(|o| o.pid() == input.owner.pid()));
  for owner in owners {
    if inputs.len() >= MAX_APPS || !audio_allowed(id) {
      break;
    }
    if !owner.alive() || inputs.iter().any(|input| input.owner.pid() == owner.pid()) {
      continue;
    }
    // Activations run concurrently. A stalled or protected app cannot block
    // other apps or cause a retry using the unrestricted endpoint mix.
    if let Ok(pending) = activate(inclusion(owner.pid())) {
      inputs.push(Input {
        owner,
        stream: Stream::Starting(pending, Instant::now() + Duration::from_secs(2)),
        queue: VecDeque::with_capacity(4 * BLOCK),
      });
    }
  }
  Ok(())
}

fn run(id: &str, send: mpsc::SyncSender<Packet>, quit: mpsc::Receiver<()>) -> Result<()> {
  // SAFETY: this new thread owns all COM clients. Drop them before WinRT.
  unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
  let _apartment = Apartment;
  let mut inputs = Vec::new();
  let mut scratch = vec![0; 25 * BLOCK];
  let mut scan = Instant::now();
  // One extra period absorbs independent WASAPI callback jitter.
  let mut next = scan + 2 * PERIOD;
  while audio_allowed(id) && matches!(quit.try_recv(), Err(TryRecvError::Empty)) {
    if Instant::now() >= scan {
      refresh(&mut inputs, id)?;
      scan = Instant::now() + SCAN;
    }
    if !audio_allowed(id) {
      break;
    }
    inputs.retain_mut(|input| input.poll(&mut scratch, id));
    let now = Instant::now();
    if now.saturating_duration_since(next) > PERIOD * 12 {
      next = now;
    }
    while now >= next {
      if !audio_allowed(id) {
        return Ok(());
      }
      let packet = mix(inputs.iter_mut().map(|input| &mut input.queue));
      if let Err(TrySendError::Disconnected(_)) = send.try_send(packet) {
        return Ok(());
      }
      next += PERIOD;
    }
    if !matches!(
      quit.recv_timeout(next.saturating_duration_since(Instant::now())),
      Err(mpsc::RecvTimeoutError::Timeout)
    ) {
      break;
    }
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn pcm(samples: &[i16]) -> VecDeque<u8> {
    samples.iter().flat_map(|x| x.to_le_bytes()).collect()
  }

  #[test]
  fn stereo_sums_before_clipping_without_cross_talk_or_repeating_old_audio() {
    let mut sources = [
      pcm(&[30000, -30000, 30000, -30000]),
      pcm(&[20000, -20000, 20000, -20000]),
      pcm(&[-25000, 25000]),
    ];
    let output = mix(sources.iter_mut());
    let expected = pcm(&[25000, -25000, 32767, -32768]);
    assert!(expected.into_iter().eq(output[..8].iter().copied()));
    assert_eq!(output[8..], [0; BLOCK - 8]);
    assert_eq!(mix(sources.iter_mut()), [0; BLOCK]);
  }

  #[test]
  fn silence_and_partial_blocks_do_not_starve_other_apps() {
    let mut sources = [
      VecDeque::new(),
      VecDeque::from(vec![42; BLOCK + FRAME_BYTES]),
    ];
    assert_eq!(mix(sources.iter_mut()), [42; BLOCK]);
    let tail = mix(sources.iter_mut());
    assert_eq!(tail[..FRAME_BYTES], [42; FRAME_BYTES]);
    assert!(tail[FRAME_BYTES..].iter().all(|b| *b == 0));
    assert_eq!(mix(std::iter::empty()), [0; BLOCK]);
  }
}
