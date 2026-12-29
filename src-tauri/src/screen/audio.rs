//! Consent is scoped to one native share. The default mix includes only
//! approved playback applications, before a virtual mixer replays them.
mod mix;
mod sessions;

use std::{
  mem::{ManuallyDrop, size_of},
  sync::{Arc, mpsc},
  time::Duration,
};

use ::windows::{
  Win32::{
    Foundation::{E_BOUNDS, E_POINTER, E_UNEXPECTED, ERROR_TIMEOUT},
    Media::Audio::{
      AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
      AUDCLNT_STREAMFLAGS_LOOPBACK, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
      AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
      ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
      IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
      IAudioCaptureClient, IAudioClient, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
      PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
      WAVE_FORMAT_PCM, WAVEFORMATEX,
    },
    System::{
      Com::{
        BLOB,
        StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0},
      },
      Threading::GetCurrentProcessId,
      Variant::VT_BLOB,
    },
  },
  core::{Interface, Ref, Result, implement},
};

const RATE: u32 = 48_000;
const FRAME_BYTES: usize = 2 * size_of::<i16>();
const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
  wFormatTag: WAVE_FORMAT_PCM as u16,
  nChannels: 2,
  nSamplesPerSec: RATE,
  nAvgBytesPerSec: RATE * FRAME_BYTES as u32,
  nBlockAlign: FRAME_BYTES as u16,
  wBitsPerSample: 16,
  cbSize: 0,
};

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Completion {
  done: mpsc::SyncSender<()>,
  // Windows retains the handler through completion, even if the worker has
  // already timed out. Keep the pointed-to activation data alive with it.
  _params: Arc<AUDIOCLIENT_ACTIVATION_PARAMS>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Completion_Impl {
  fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
    // Retrieve the COM interface on the worker. A late callback cannot start audio.
    let _ = self.done.try_send(());
    Ok(())
  }
}

fn exclusion(pid: u32) -> AUDIOCLIENT_ACTIVATION_PARAMS {
  AUDIOCLIENT_ACTIVATION_PARAMS {
    ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
      ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
        TargetProcessId: pid,
        ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
      },
    },
  }
}

fn inclusion(pid: u32) -> AUDIOCLIENT_ACTIVATION_PARAMS {
  AUDIOCLIENT_ACTIVATION_PARAMS {
    ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
      ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
        TargetProcessId: pid,
        ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
      },
    },
  }
}

struct Activation {
  operation: IActivateAudioInterfaceAsyncOperation,
  ready: mpsc::Receiver<()>,
}

fn activate(request: AUDIOCLIENT_ACTIVATION_PARAMS) -> Result<Activation> {
  let params = Arc::new(request);
  let (done, ready) = mpsc::sync_channel(1);
  let handler: IActivateAudioInterfaceCompletionHandler = Completion {
    done,
    _params: Arc::clone(&params),
  }
  .into();
  // This input borrows the blob. PropVariantClear would incorrectly try to
  // free Arc's storage with the COM allocator.
  let input = ManuallyDrop::new(PROPVARIANT {
    Anonymous: PROPVARIANT_0 {
      Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
        vt: VT_BLOB,
        Anonymous: PROPVARIANT_0_0_0 {
          blob: BLOB {
            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: Arc::as_ptr(&params).cast_mut().cast(),
          },
        },
        ..Default::default()
      }),
    },
  });
  // SAFETY: the initialized MTA owns the operation and passes a read-only
  // VT_BLOB containing exactly one process-loopback activation structure.
  let operation = unsafe {
    ActivateAudioInterfaceAsync(
      VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
      &IAudioClient::IID,
      Some(&*input),
      &handler,
    )?
  };
  Ok(Activation { operation, ready })
}

fn finish(operation: IActivateAudioInterfaceAsyncOperation) -> Result<Loopback> {
  let mut status = E_UNEXPECTED;
  let mut interface = None;
  // SAFETY: completion has signalled. Check both the query and activation
  // results before touching the returned interface.
  unsafe { operation.GetActivateResult(&mut status, &mut interface)? };
  status.ok()?;
  Loopback::start(interface.ok_or(E_POINTER)?.cast()?)
}

pub(super) fn process_start(pid: u32) -> Option<u64> {
  sessions::Owner::open(pid)?.started()
}

pub(super) struct AudioReader(Mode);

enum Mode {
  Filtered(mix::Filtered),
  Standard(Loopback),
  Application(Loopback, sessions::Owner),
}

impl AudioReader {
  pub(super) fn new(id: &str, filter_discord: bool, app: Option<(u32, u64)>) -> Result<Self> {
    // The native chooser is the sole source of this identity. A failed
    // process activation ends sound for this share, never widen to PC audio.
    if let Some((pid, start)) = app {
      let owner = sessions::selected(pid, start)?;
      let activation = activate(inclusion(pid))?;
      activation
        .ready
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| ERROR_TIMEOUT.to_hresult())?;
      if !super::audio_allowed(id) || !owner.alive() {
        return Err(E_UNEXPECTED.into());
      }
      return finish(activation.operation).map(|stream| Self(Mode::Application(stream, owner)));
    }
    if filter_discord {
      return mix::Filtered::new(id).map(|mix| Self(Mode::Filtered(mix)));
    }
    // Only the native picker can explicitly opt out. Never use this mode
    // as a fallback for an unavailable session or a filtered mix error.
    let activation = activate(exclusion(unsafe { GetCurrentProcessId() }))?;
    activation
      .ready
      .recv_timeout(Duration::from_secs(2))
      .map_err(|_| ERROR_TIMEOUT.to_hresult())?;
    if !super::audio_allowed(id) {
      return Err(E_UNEXPECTED.into());
    }
    finish(activation.operation).map(|reader| Self(Mode::Standard(reader)))
  }

  pub(super) fn read(&mut self, data: &mut [u8]) -> Result<usize> {
    match &mut self.0 {
      Mode::Filtered(reader) => reader.read(data),
      Mode::Standard(reader) => reader.read(data),
      Mode::Application(reader, owner) => {
        if !owner.alive() {
          return Err(E_UNEXPECTED.into());
        }
        let count = reader.read(data)?;
        if !owner.alive() {
          return Err(E_UNEXPECTED.into());
        }
        Ok(count)
      }
    }
  }
}

struct Loopback {
  // Release the service before its client, on the same MTA worker.
  capture: IAudioCaptureClient,
  client: IAudioClient,
}

impl Loopback {
  fn start(client: IAudioClient) -> Result<Self> {
    // SAFETY: WASAPI performs the conversion to interleaved signed PCM16.
    // Allow 250 ms of headroom during session discovery or slow frames.
    let capture = unsafe {
      client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        2_500_000,
        0,
        &FORMAT,
        None,
      )?;
      let capture = client.GetService::<IAudioCaptureClient>()?;
      client.Start()?;
      capture
    };
    Ok(Self { capture, client })
  }

  /// Drain complete packets without waiting for more audio. Only the returned
  /// prefix is valid. An empty queue and an explicit packet of silence differ.
  fn read(&mut self, data: &mut [u8]) -> Result<usize> {
    let mut written = 0;
    loop {
      // SAFETY: all packet operations run serially on this shared-mode client.
      let next = unsafe { self.capture.GetNextPacketSize()? };
      if next == 0 {
        break;
      }
      let remaining = &mut data[written..];
      if next as usize > remaining.len() / FRAME_BYTES {
        if written == 0 {
          return Err(E_BOUNDS.into());
        }
        break; // leave this packet intact for the next poll
      }
      let (mut samples, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
      // SAFETY: the output slots are valid. AUDCLNT_S_BUFFER_EMPTY is a
      // success with zero frames and does not acquire a packet.
      unsafe {
        self
          .capture
          .GetBuffer(&mut samples, &mut frames, &mut flags, None, None)?;
      }
      if frames == 0 {
        break;
      }
      // SAFETY: WASAPI owns the packet until the matching ReleaseBuffer.
      // Return the entire packet or none, even on a validation error.
      let packet = unsafe { copy_packet(remaining, samples, frames, flags) };
      unsafe {
        self
          .capture
          .ReleaseBuffer(if packet.is_ok() { frames } else { 0 })?
      };
      written += packet?;
    }
    Ok(written)
  }
}

impl Drop for Loopback {
  fn drop(&mut self) {
    // SAFETY: constructed only after Start succeeds. Both COM references
    // are still owned by this worker and no packet remains outstanding.
    let _ = unsafe { self.client.Stop() };
  }
}

/// SAFETY: non-null, non-silent input must hold `frames` complete PCM frames,
/// readable for this call and disjoint from the destination.
unsafe fn copy_packet(dst: &mut [u8], src: *const u8, frames: u32, flags: u32) -> Result<usize> {
  let bytes = (frames as usize).checked_mul(FRAME_BYTES).ok_or(E_BOUNDS)?;
  let output = dst.get_mut(..bytes).ok_or(E_BOUNDS)?;
  if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
    output.fill(0);
  } else if src.is_null() {
    return Err(E_POINTER.into());
  } else {
    // SAFETY: the caller holds the complete packet, and the length is bounded
    // by the destination slice. A byte copy preserves both channel order and sign.
    output.copy_from_slice(unsafe { std::slice::from_raw_parts(src, bytes) });
  }
  Ok(bytes)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  #[ignore = "requires Windows process loopback"]
  fn isolated_process_loopback_starts_on_the_silent_test_process_only() {
    use ::windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    // SAFETY: this test is run in isolation on a new MTA thread. Discover
    // session metadata, but never start a client for any of those PIDs.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
    let _apartment = crate::screen::Apartment;
    let me = std::process::id();
    let owners = sessions::allowed().unwrap();
    assert!(owners.iter().all(|owner| owner.pid() != me));
    assert!(owners.windows(2).all(|pair| pair[0].pid() < pair[1].pid()));
    let request = activate(inclusion(me)).unwrap();
    request.ready.recv_timeout(Duration::from_secs(2)).unwrap();
    // Start and release without reading samples or opening a render device.
    drop(finish(request.operation).unwrap());
  }

  #[test]
  fn filtered_activation_includes_only_the_selected_app_tree() {
    let request = inclusion(1234);
    assert_eq!(
      request.ActivationType,
      AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
    );
    // SAFETY: inclusion initializes the ProcessLoopbackParams union member.
    let target = unsafe { request.Anonymous.ProcessLoopbackParams };
    assert_eq!(target.TargetProcessId, 1234);
    assert_eq!(
      target.ProcessLoopbackMode,
      PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
    );
  }

  #[test]
  fn activation_excludes_the_whole_process_tree() {
    let request = exclusion(1234);
    assert_eq!(
      request.ActivationType,
      AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
    );
    // SAFETY: exclusion initializes the ProcessLoopbackParams union member.
    let target = unsafe { request.Anonymous.ProcessLoopbackParams };
    assert_eq!(target.TargetProcessId, 1234);
    assert_eq!(
      target.ProcessLoopbackMode,
      PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
    );
  }

  #[test]
  fn pcm16_preserves_signed_stereo_samples() {
    let bytes_per_second = FORMAT.nAvgBytesPerSec;
    assert_eq!(bytes_per_second, 192_000);
    let samples = [i16::MIN, i16::MAX, -1, 1234].map(i16::to_le_bytes);
    let mut out = [0xaa; 10];
    // SAFETY: two synthetic stereo frames, independent of the output.
    let count = unsafe { copy_packet(&mut out, samples.as_ptr().cast(), 2, 0) }.unwrap();
    assert_eq!(count, 8);
    assert_eq!(out, [0, 128, 255, 127, 255, 255, 210, 4, 0xaa, 0xaa]);
  }

  #[test]
  fn silent_packets_zero_only_their_own_frames() {
    let mut out = [0xaa; 9];
    let flags = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 | 1;
    // SAFETY: silent packets carry no readable payload.
    let count = unsafe { copy_packet(&mut out, std::ptr::null(), 2, flags) }.unwrap();
    assert_eq!(count, 8);
    assert_eq!(out, [0, 0, 0, 0, 0, 0, 0, 0, 0xaa]);
  }

  #[test]
  fn invalid_packets_never_publish_partial_audio() {
    let mut out = [0xaa; 7];
    // SAFETY: null packets are rejected before any source access.
    unsafe {
      assert!(copy_packet(&mut out, std::ptr::null(), 1, 0).is_err());
      assert!(copy_packet(&mut out, std::ptr::null(), u32::MAX, 0).is_err());
      assert!(
        copy_packet(
          &mut out,
          std::ptr::null(),
          2,
          AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
        )
        .is_err()
      );
    }
    assert_eq!(out, [0xaa; 7]);
  }
}
