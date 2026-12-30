use std::sync::atomic::Ordering;

use crate::{
  functionality::tray::{TRAY_STATE, TrayIcon, set_tray_icon},
  log,
  util::http::blocking_client,
  util::window_helpers::ultrashow,
};
use tauri::Manager;

#[cfg(target_os = "windows")]
use super::helpers::is_windows_7;

#[derive(serde::Deserialize, Debug, Clone)]
// fields are read on linux only
#[allow(dead_code)]
pub struct AdditionalData {
  guild_id: Option<String>,
  channel_id: Option<String>,
  message_id: Option<String>,
}

#[tauri::command]
pub fn send_notification(
  win: tauri::WebviewWindow<crate::Runtime>,
  title: String,
  body: String,
  icon: String,
  additional_data: Option<AdditionalData>,
) {
  // Flash the taskbar icon
  if !win.is_focused().unwrap_or(false) {
    let _ = win.request_user_attention(Some(tauri::UserAttentionType::Informational));
  }

  // Write the result of the icon
  let app = win.app_handle();

  if icon.trim().is_empty() {
    send_notification_internal(app, title, body, String::new(), additional_data);
    return;
  }

  let client = blocking_client();
  let mut res = match client.get(icon).send() {
    Ok(res) => res,
    Err(e) => {
      log!("Failed to fetch notification icon: {:?}", e);
      send_notification_internal(app, title, body, String::new(), additional_data);
      return;
    }
  };

  // Then write it to a temp file
  let mut tmp_file = std::env::temp_dir();
  tmp_file.push("dorion_notif_icon.png");

  let file = match std::fs::File::create(&tmp_file) {
    Ok(file) => file,
    Err(_) => {
      log!("Failed to create temp file for notification icon");
      send_notification_internal(app, title, body, String::new(), additional_data);
      return;
    }
  };

  // Write the file
  match std::io::copy(&mut res, &mut std::io::BufWriter::new(file)) {
    Ok(_) => {}
    Err(_) => {
      send_notification_internal(app, title, body, String::new(), additional_data);
      return;
    }
  }

  #[cfg(target_os = "windows")]
  let mut icon_path = String::new();

  // Create file:// uri
  #[cfg(not(target_os = "windows"))]
  let mut icon_path = String::from("file://");

  icon_path.push_str(&tmp_file.to_str().unwrap_or_default().replace('\\', "/"));

  send_notification_internal(app, title, body, icon_path, additional_data);
}

fn send_notification_internal(
  app: &tauri::AppHandle<crate::Runtime>,
  title: String,
  body: String,
  icon_path: String,
  additional_data: Option<AdditionalData>,
) {
  #[cfg(target_os = "windows")]
  {
    if !is_windows_7()
      && !crate::config::with_config(|c| c.win7_style_notifications.unwrap_or(false))
    {
      send_notification_internal_windows(app, title, body, icon_path, additional_data)
    } else {
      send_notification_internal_windows7(app, title, body, icon_path, additional_data)
    }
  }

  #[cfg(not(target_os = "windows"))]
  send_notification_internal_other(app, title, body, icon_path, additional_data)
}

#[cfg(not(target_os = "windows"))]
// args/locals are used on linux only
#[allow(unused_variables)]
fn send_notification_internal_other(
  app: &tauri::AppHandle<crate::Runtime>,
  title: String,
  body: String,
  _icon: String,
  additional_data: Option<AdditionalData>,
) {
  use notify_rust::{Notification, Timeout};

  let win = app.get_webview_window("main");

  match Notification::new()
    .summary(&title)
    .body(&body)
    .icon("dorion")
    .timeout(Timeout::Milliseconds(5000))
    .action("default", "default")
    .show()
  {
    Ok(n) => {
      #[cfg(target_os = "linux")]
      std::thread::spawn(move || {
        n.wait_for_action(|action| {
          if action == "default"
            && let Some(win) = &win
          {
            open_notification_data(win, additional_data);
          }
        })
      });
    }
    Err(e) => log!("Failed to send notification: {:?}", e),
  };
}

#[cfg(target_os = "windows")]
fn get_winrt_icon(icon: &str) -> Option<std::path::PathBuf> {
  use std::path::Path;

  if !icon.is_empty() && Path::new(icon).is_file() {
    return Some(Path::new(icon).to_path_buf());
  }

  let fallback = std::env::temp_dir().join("dorion_notification_icon.png");

  match std::fs::write(&fallback, include_bytes!("../../icons/icon.png")) {
    Ok(()) => Some(fallback),
    Err(error) => {
      log!("Failed to write fallback notification icon: {:?}", error);
      None
    }
  }
}

#[cfg(target_os = "windows")]
fn send_notification_internal_windows(
  app: &tauri::AppHandle<crate::Runtime>,
  title: String,
  body: String,
  icon: String,
  additional_data: Option<AdditionalData>,
) {
  use tauri_winrt_notification::{IconCrop, Toast};

  let win = app.get_webview_window("main");

  let mut toast = Toast::new(&app.config().identifier)
    .title(title.as_str())
    .text2(body.as_str())
    .sound(None);

  if let Some(icon_path) = get_winrt_icon(&icon) {
    toast = toast.icon(&icon_path, IconCrop::Circular, "");
  }

  let activation_data = additional_data;

  toast = toast.on_activated(move |_action| {
    if let Some(win) = &win {
      open_notification_data(win, activation_data.clone());
    }

    Ok(())
  });

  match toast.show() {
    Ok(()) => {
      log!(
        "WinRT notification submitted using AUMID {}",
        app.config().identifier
      );
    }
    Err(error) => {
      log!("Failed to send WinRT notification: {:?}", error);
    }
  }
}

#[cfg(target_os = "windows")]
fn send_notification_internal_windows7(
  app: &tauri::AppHandle<crate::Runtime>,
  title: String,
  body: String,
  icon: String,
  _additional_data: Option<AdditionalData>,
) {
  use std::path::Path;
  use win7_notifications::Notification;

  let icon = tauri::image::Image::from_path(Path::new(&icon));
  let mut notification = Notification::new();

  notification
    .appname(&app.package_info().name)
    .summary(&title)
    .body(&body);

  if let Ok(icon) = icon {
    notification.icon(icon.rgba().to_vec(), icon.width(), icon.height());
  }

  notification
    .show()
    .unwrap_or_else(|e| log!("Failed to send notification: {:?}", e));
}

#[tauri::command]
pub fn notification_count(window: tauri::WebviewWindow<crate::Runtime>, amount: i64) {
  log!("Setting notification count: {}", amount);

  notification_count_inner(&window, amount);

  // If the tray state is unread or default,
  if TrayIcon::from_usize(TRAY_STATE.load(Ordering::Relaxed)).is_overwrite() {
    let state = if amount == 0 { "default" } else { "unread" };
    set_tray_icon(window.app_handle().to_owned(), state.to_string());
  }
}

#[cfg(target_os = "linux")]
fn notification_count_inner(window: &tauri::WebviewWindow<crate::Runtime>, amount: i64) {
  window
    .set_badge_count(if amount <= 0 { None } else { Some(amount) })
    .unwrap_or_default();
}

#[cfg(target_os = "windows")]
fn notification_count_inner(window: &tauri::WebviewWindow<crate::Runtime>, amount: i64) {
  window.set_overlay_icon(badge(amount)).unwrap_or_default();
}

// Decode at build time. Preserve the exact artwork and the legacy fallback.
#[cfg(target_os = "windows")]
fn badge(amount: i64) -> Option<tauri::image::Image<'static>> {
  const N: usize = 48 * 48 * 4;
  const BADGES: &[u8; 10 * N] = include_bytes!(concat!(env!("OUT_DIR"), "/badges.rgba"));
  let index = match amount {
    0 => return None,
    -1 => 0,
    1..=9 => amount as usize,
    _ => 9,
  };
  Some(tauri::image::Image::new(
    &BADGES[index * N..(index + 1) * N],
    48,
    48,
  ))
}

#[cfg(all(test, target_os = "windows"))]
#[test]
fn badges_match_the_original_png_pixels() {
  assert!(badge(0).is_none());
  for i in [-1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, i64::MAX] {
    let name = if i == -1 {
      "some".to_owned()
    } else {
      i.min(9).to_string()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("icons/notifications")
      .join(format!("{name}.png"));
    let png = tauri::image::Image::from_path(path).unwrap();
    let icon = badge(i).unwrap();
    assert_eq!((icon.width(), icon.height()), (png.width(), png.height()));
    assert_eq!(icon.rgba(), png.rgba());
  }
}

#[cfg(target_os = "macos")]
fn notification_count_inner(_window: &tauri::WebviewWindow<crate::Runtime>, amount: i64) {
  use objc2_app_kit::NSApp;
  use objc2_foundation::{MainThreadMarker, NSString};

  let label = if amount > 0 {
    Some(NSString::from_str(&format!("{amount}")))
  } else if amount == -1 {
    Some(NSString::from_str("●"))
  } else {
    None
  };

  if let Some(thread) = MainThreadMarker::new() {
    unsafe {
      let app = NSApp(thread);
      let dock_tile = app.dockTile();
      dock_tile.setBadgeLabel(label.as_deref());
      dock_tile.display();
    }
  } else {
    log!("Failed to mark main thread!");
  }
}

// called on linux only
#[allow(dead_code)]
pub fn open_notification_data(
  win: &tauri::WebviewWindow<crate::Runtime>,
  additional_data: Option<AdditionalData>,
) {
  ultrashow(win.clone());

  // Navigate to the guild/channel/message if provided
  if let Some(data) = &additional_data {
    let guild_id = data.guild_id.as_deref().unwrap_or_default();
    let channel_id = data.channel_id.as_deref().unwrap_or_default();
    let message_id = data.message_id.as_deref().unwrap_or_default();

    let url = if !guild_id.is_empty() && !channel_id.is_empty() && !message_id.is_empty() {
      format!("/channels/{}/{}/{}", guild_id, channel_id, message_id)
    } else if !guild_id.is_empty() && !channel_id.is_empty() {
      format!("/channels/{}/{}", guild_id, channel_id)
    } else if !channel_id.is_empty() && !message_id.is_empty() && guild_id.is_empty() {
      format!("/channels/@me/{}/{}", channel_id, message_id)
    } else if !guild_id.is_empty() {
      format!("/channels/{}", guild_id)
    } else {
      String::new()
    };

    if !url.is_empty() {
      win
        .eval(format!(
          r#"
      history.pushState(null, "", "{url}");
      window.dispatchEvent(new PopStateEvent("popstate"));
      "#
        ))
        .unwrap_or_default();
    }
  }
}
