use super::paths::*;
use base64::{engine::general_purpose, write::EncoderWriter};
use std::{io::Write, path::*, process::Command};

use crate::log;
use crate::util::http::async_client;

fn image_encoder(
  mime: &str,
  length: Option<u64>,
) -> Option<EncoderWriter<'static, general_purpose::GeneralPurpose, Vec<u8>>> {
  if !mime.starts_with("image") {
    return None;
  }
  // Content-Length is only a sizing hint. Don't eagerly reserve arbitrarily
  // large buffers based on an untrusted header or limit valid image sizes.
  let hint = length.unwrap_or_default().min(8 * 1024 * 1024) as usize;
  let mut output = Vec::with_capacity(13 + mime.len() + base64::encoded_len(hint, true)?);
  write!(output, "data:{mime};base64,").ok()?;
  Some(EncoderWriter::new(output, &general_purpose::STANDARD))
}

#[tauri::command]
pub async fn fetch_image(url: String) -> Option<String> {
  let client = async_client();
  let mut response = client
    .get(url)
    .header("User-Agent", "Dorion")
    .send()
    .await
    .ok()?;

  let mime = response.headers().get("content-type")?.to_str().ok()?;
  let mut encoder = image_encoder(mime, response.content_length())?;
  // Stream straight into the final data URI instead of retaining the entire
  // download alongside an encoded string and a second formatted copy.
  while let Some(chunk) = response.chunk().await.ok()? {
    encoder.write_all(&chunk).ok()?;
  }
  String::from_utf8(encoder.finish().ok()?).ok()
}

#[cfg(test)]
mod image_tests {
  use super::*;
  use base64::Engine;

  #[test]
  fn chunk_boundaries_preserve_image_data_and_padding() {
    assert!(image_encoder("text/html", Some(u64::MAX)).is_none());
    for size in [0, 1, 2, 3, 511, 4097, 6 * 1024 * 1024] {
      let raw: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
      let encoded = general_purpose::STANDARD.encode(&raw);
      let uri = format!("data:image/png;base64,{encoded}");
      for (chunk, length) in [(4093, Some(size as u64)), (16384, None)] {
        let mut writer = image_encoder("image/png", length).unwrap();
        for input in raw.chunks(chunk) {
          writer.write_all(input).unwrap();
        }
        let bytes = writer.finish().unwrap();
        assert_eq!(bytes, uri.as_bytes());
        if size == 6 * 1024 * 1024 && length.is_some() {
          println!(
            "image payload bytes, encoded plus formatted vs output plus chunk: {} -> {}",
            encoded.len() + uri.len(),
            bytes.capacity() + chunk
          );
        }
      }
    }
  }
}

#[tauri::command]
pub fn open_plugins() {
  let plugin_folder = get_plugin_dir();

  open_folder(plugin_folder).unwrap_or_default()
}

#[tauri::command]
pub fn open_themes() {
  let theme_folder = get_theme_dir();

  open_folder(theme_folder).unwrap_or_default()
}

#[tauri::command]
pub fn open_extensions() {
  let extension_folder = get_extensions_dir();

  open_folder(extension_folder).unwrap_or_default()
}

fn open_folder(path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
  open::that(path)?;
  Ok(())
}

/// Prevents hanging processes on close
#[cfg(target_os = "linux")]
pub fn mark_fds_cloexec() {
  let Ok(fds) = std::fs::read_dir("/proc/self/fd") else {
    return;
  };

  for fd in fds.flatten() {
    if let Ok(num) = fd.file_name().to_string_lossy().parse::<libc::c_int>() {
      unsafe { libc::fcntl(num, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
  }
}

#[cfg(not(target_os = "linux"))]
pub fn mark_fds_cloexec() {}

#[tauri::command]
pub fn get_platform() -> &'static str {
  #[cfg(target_os = "windows")]
  return "windows";

  #[cfg(target_os = "macos")]
  return "macos";

  #[cfg(target_os = "linux")]
  "linux"
}

#[tauri::command]
pub fn restart_in_safemode(app: tauri::AppHandle<crate::Runtime>) {
  let current_exe = match std::env::current_exe() {
    Ok(current_exe) => current_exe,
    Err(e) => {
      log!("Failed to resolve current executable for safemode restart: {e:?}");
      return;
    }
  };

  // New fds created after the sweep are still inheritable
  mark_fds_cloexec();

  match Command::new(current_exe).arg("--safemode").spawn() {
    Ok(_) => app.exit(0),
    Err(e) => log!("Failed to restart Dorion in safemode: {e:?}"),
  }
}

#[cfg(target_os = "windows")]
pub fn is_windows_7() -> bool {
  use windows::{
    Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW,
  };

  let mut osvi = OSVERSIONINFOW {
    dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
    ..Default::default()
  };

  unsafe {
    let _ = RtlGetVersion(&mut osvi);
  }

  osvi.dwMajorVersion == 6 && osvi.dwMinorVersion == 1
}
