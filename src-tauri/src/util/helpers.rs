use super::paths::*;
use std::{path::*, process::Command};

use crate::log;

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
