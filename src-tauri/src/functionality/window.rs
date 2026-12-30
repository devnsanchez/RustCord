use tauri::Manager;
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

use crate::config::with_config;
use crate::log;

// Minimize
#[tauri::command]
pub fn minimize(win: tauri::WebviewWindow<crate::Runtime>) {
  win.minimize().unwrap_or_default();
}

// Toggle maximize
#[tauri::command]
pub fn toggle_maximize(win: tauri::WebviewWindow<crate::Runtime>) {
  if win.is_maximized().unwrap_or_default() {
    win.unmaximize().unwrap_or_default();
  } else {
    win.maximize().unwrap_or_default();
  }
}

#[tauri::command]
pub fn set_decorations(win: tauri::WebviewWindow<crate::Runtime>, enable: bool) {
  #[cfg(target_os = "macos")]
  {
    let style = if enable {
      tauri::TitleBarStyle::Visible
    } else {
      tauri::TitleBarStyle::Overlay
    };

    let _ = win.set_title_bar_style(style);
  }

  #[cfg(not(target_os = "macos"))]
  {
    let _ = win.set_decorations(enable);
    #[cfg(target_os = "windows")]
    crate::window::frame::apply(&win);
  }
}

// The tray only reopens the main window. Detached calls must still close.
pub fn close_to_tray(label: &str, enabled: Option<bool>) -> bool {
  label == "main" && enabled.unwrap_or(false)
}

pub fn hide_to_tray(win: &tauri::WebviewWindow<crate::Runtime>) {
  #[cfg(windows)]
  if win.app_handle().tray_by_id("main").is_none() {
    // Safe mode and failed tray creation must never leave a hidden client.
    let _ = win.show();
    let _ = win.minimize();
    return;
  }
  if win.hide().is_ok() {
    #[cfg(target_os = "windows")]
    crate::window::background::set(win, true);
  }
}

// Close
#[tauri::command]
pub fn close(win: tauri::WebviewWindow<crate::Runtime>) {
  // Save window state
  let app = win.app_handle();
  app.save_window_state(StateFlags::all()).unwrap_or_default();

  // Ensure we minimize to tray if the config calls for it
  if close_to_tray(win.label(), with_config(|c| c.sys_tray)) {
    hide_to_tray(&win);
  } else {
    win.close().unwrap_or_default();
  }
}

pub fn setup_autostart(app: &mut tauri::App<crate::Runtime>) {
  let autostart_manager = app.autolaunch();
  let should_enable = with_config(|c| c.open_on_startup.unwrap_or(false));

  if !should_enable {
    autostart_manager.disable().unwrap_or_default();
  } else {
    autostart_manager.enable().unwrap_or_default();
  }

  log!(
    "Autolaunch enabled: {}",
    autostart_manager.is_enabled().unwrap_or_default()
  );
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::config::Config;

  #[test]
  fn independent_windows_preferences_survive_config_roundtrip() {
    for tray in [false, true] {
      for startup in [false, true] {
        for notify in [false, true] {
          let mut config = Config::default();
          config.sys_tray = Some(tray);
          config.open_on_startup = Some(startup);
          config.update_notify = Some(notify);
          let saved = Config::from_str(serde_json::to_string(&config).unwrap()).unwrap();
          assert_eq!(close_to_tray("main", saved.sys_tray), tray);
          assert!(!close_to_tray("popout-1", saved.sys_tray));
          assert_eq!(saved.open_on_startup, Some(startup));
          assert_eq!(saved.update_notify, Some(notify));
        }
      }
    }
  }
}
