//! RustPilot owns update verification, approval, installation and restart.
//! The web client can request a version check, never a path, URL or process.
use std::{
  fs::File,
  io::Read,
  path::PathBuf,
  sync::OnceLock,
  time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{Emitter, Manager};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

type Window = tauri::WebviewWindow<crate::Runtime>;
static STARTED: OnceLock<u64> = OnceLock::new();

fn seconds() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .unwrap_or_default()
    .as_secs()
}

fn acknowledgement(stdout: &[u8]) -> bool {
  serde_json::from_slice::<serde_json::Value>(stdout)
    .is_ok_and(|v| v["opened"] == true && v["app"] == "dorion")
}

#[cfg(windows)]
fn launch(startup: bool) -> bool {
  use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
  };
  let bundled =
    dirs::data_local_dir().map(|p| p.join(r"Programs\RustApps\RustPilot\rustpilot.exe"));
  let legacy = dirs::home_dir().map(|p| p.join(r".cargo\bin\rustpilot.exe"));
  let Some(pilot) = [bundled, legacy]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
  else {
    return false;
  };
  let mut cmd = Command::new(pilot);
  cmd
    .args(["update", "dorion"])
    .stdin(Stdio::null())
    .creation_flags(0x0800_0000);
  cmd
    .env_remove("RUSTPILOT_UPDATE_STARTUP")
    .env_remove("RUSTPILOT_BATCH_V1")
    .env_remove("RUSTPILOT_CLOSED_ONLY");
  if startup {
    cmd.env("RUSTPILOT_UPDATE_STARTUP", "1");
  }
  cmd
    .output()
    .is_ok_and(|out| out.status.success() && acknowledgement(&out.stdout))
}

#[tauri::command]
pub async fn rustcord_update(win: Window) -> bool {
  if win.label() != "main" {
    return false;
  }
  #[cfg(windows)]
  return tauri::async_runtime::spawn_blocking(|| launch(false))
    .await
    .unwrap_or(false);
  #[cfg(not(windows))]
  false
}

fn valid_marker(input: &[u8], pid: u32, started: u64, now: u64) -> bool {
  if input.len() > 1024 {
    return false;
  }
  serde_json::from_slice::<serde_json::Value>(input).is_ok_and(|v| {
    v["app"] == "dorion"
      && v["pid"] == pid
      && v["updated"]
        .as_u64()
        .is_some_and(|t| started <= t && t <= now && now - t <= 30)
  })
}

fn marker() -> Option<PathBuf> {
  let pid = std::process::id();
  Some(
    dirs::data_local_dir()?
      .join(r"RustPilot\Updates\dorion")
      .join(format!("close-{pid}.json")),
  )
}

fn requested() -> bool {
  let Some(started) = STARTED.get() else {
    return false;
  };
  let Some(path) = marker() else {
    return false;
  };
  let Ok(file) = File::open(path) else {
    return false;
  };
  let mut data = Vec::new();
  file.take(1025).read_to_end(&mut data).is_ok()
    && valid_marker(&data, std::process::id(), *started, seconds())
}

#[cfg(windows)]
pub fn start(win: &Window) {
  if STARTED.set(seconds()).is_err() {
    return;
  }
  // The WebView may be suspended in the tray. Check the current preference
  // in the native client, separately from the close-request watchdog.
  let _ = std::thread::Builder::new()
    .name("rustcord-update-check".into())
    .spawn(|| loop {
      if crate::config::get_config().update_notify.unwrap_or(true) {
        launch(true);
      }
      std::thread::sleep(Duration::from_secs(6 * 60 * 60));
    });
  let handle = win.app_handle().clone();
  std::thread::spawn(move || {
    loop {
      std::thread::sleep(Duration::from_secs(3));
      if !requested() || crate::screen::busy() {
        continue;
      }
      let Some(win) = handle.get_webview_window("main") else {
        break;
      };
      // The script checks Discord's voice and streaming stores. No positive
      // answer (e.g. unavailable stores or a suspended tab) means no exit.
      let _ = win.emit("rustcord-check-idle", ());
    }
  });
}

#[tauri::command]
pub fn rustcord_exit_for_update(win: Window) {
  if win.label() != "main" || !requested() {
    return;
  }
  #[cfg(windows)]
  if crate::screen::busy() {
    return;
  }
  // Any voice/video state reported to the native tray also blocks a restart.
  let voice = crate::functionality::tray::TRAY_STATE.load(std::sync::atomic::Ordering::Acquire);
  if !crate::functionality::tray::TrayIcon::from_usize(voice).is_overwrite() {
    return;
  }
  let app = win.app_handle();
  if app.webview_windows().len() != 1 {
    return;
  }
  let _ = app.save_window_state(StateFlags::all());
  let _ = win.emit("beforeunload", ());
  app.exit(0);
}

#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn update_acknowledgement_is_scoped() {
    assert!(acknowledgement(br#"{"opened":true,"app":"dorion"}"#));
    for v in [
      r#"{"opened":true,"app":"rustapps"}"#,
      r#"{"opened":false,"app":"dorion"}"#,
      "garbage",
    ] {
      assert!(!acknowledgement(v.as_bytes()));
    }
  }
  #[test]
  fn exit_requires_recent_request_for_this_process() {
    let v = br#"{"app":"dorion","pid":77,"updated":400}"#;
    assert!(valid_marker(v, 77, 399, 430));
    assert!(!valid_marker(v, 77, 401, 405));
    assert!(!valid_marker(v, 77, 399, 431));
    assert!(!valid_marker(v, 77, 399, 399));
    assert!(!valid_marker(v, 78, 399, 405));
    assert!(!valid_marker(
      br#"{"app":"rustapps","pid":77,"updated":400}"#,
      77,
      399,
      405
    ));
    assert!(!valid_marker(b"{}", 77, 399, 405));
  }
}
