use std::{
  process::Command,
  str::FromStr,
  sync::atomic::{AtomicUsize, Ordering},
};

use tauri::{
  AppHandle, Emitter, Manager,
  image::Image,
  menu::{MenuBuilder, MenuItemBuilder},
  tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::{config, log, util::window_helpers::ultrashow};

#[cfg(target_os = "windows")]
use std::sync::{OnceLock, atomic::AtomicBool};

// Only the native capture owner can arm these actions. Discord's tray status
// also covers watched streams, calls and camera video.
#[cfg(target_os = "windows")]
static SCREEN_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static STOP_SCREEN: OnceLock<tauri::menu::MenuItem<crate::Runtime>> = OnceLock::new();
#[cfg(target_os = "windows")]
static PC_AUDIO_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "windows")]
static MUTE_PC_AUDIO: OnceLock<tauri::menu::MenuItem<crate::Runtime>> = OnceLock::new();

#[cfg(target_os = "windows")]
pub fn set_screen_active(active: bool) {
  if !active {
    PC_AUDIO_ACTIVE.store(false, Ordering::Release);
  }
  if SCREEN_ACTIVE.swap(active, Ordering::AcqRel) != active {
    sync_screen_actions();
  }
}

#[cfg(target_os = "windows")]
pub fn set_pc_audio_active(active: bool) {
  if PC_AUDIO_ACTIVE.swap(active, Ordering::AcqRel) != active {
    sync_screen_actions();
  }
}

#[cfg(target_os = "windows")]
fn sync_screen_actions() {
  let Some(item) = STOP_SCREEN.get() else {
    return;
  };
  // MenuItem::set_enabled waits for the UI thread. Post the work there so
  // capture can continue, and re-read the latest state after rapid changes.
  let _ = item.app_handle().run_on_main_thread(move || {
    let active = SCREEN_ACTIVE.load(Ordering::Acquire);
    if let Err(e) = item.set_enabled(active) {
      log!("Failed to update the screen sharing tray action: {e}");
    }
    if let Some(mute) = MUTE_PC_AUDIO.get()
      && let Err(e) = mute.set_enabled(active && PC_AUDIO_ACTIVE.load(Ordering::Acquire))
    {
      log!("Failed to update the PC audio tray action: {e}");
    }
  });
}

pub enum TrayIcon {
  Default,
  Unread,
  Connected,
  Muted,
  Deafened,
  Speaking,
  Video,
  Streaming,
}

impl TrayIcon {
  pub fn image(&self) -> Result<Image<'static>, tauri::Error> {
    // Embed 32x32 RGBA pixels once at build time. Voice transitions no
    // longer decode PNGs on the UI thread. Keep the 512x512 Mac PNG small.
    Ok(match self {
      #[cfg(target_os = "macos")]
      TrayIcon::Default => Image::from_bytes(include_bytes!("../../icons/tray/macos.png"))?,
      #[cfg(not(target_os = "macos"))]
      TrayIcon::Default => tauri::include_image!("icons/32x32.png"),
      TrayIcon::Unread => tauri::include_image!("icons/tray/unread.png"),
      TrayIcon::Connected => tauri::include_image!("icons/tray/connected.png"),
      TrayIcon::Muted => tauri::include_image!("icons/tray/muted.png"),
      TrayIcon::Deafened => tauri::include_image!("icons/tray/deafened.png"),
      TrayIcon::Speaking => tauri::include_image!("icons/tray/speaking.png"),
      TrayIcon::Video => tauri::include_image!("icons/tray/video.png"),
      TrayIcon::Streaming => tauri::include_image!("icons/tray/streaming.png"),
    })
  }

  pub fn get_usize(&self) -> usize {
    match self {
      TrayIcon::Default => 0,
      TrayIcon::Unread => 1,
      TrayIcon::Connected => 2,
      TrayIcon::Muted => 3,
      TrayIcon::Deafened => 4,
      TrayIcon::Speaking => 5,
      TrayIcon::Video => 6,
      TrayIcon::Streaming => 7,
    }
  }

  pub fn from_usize(value: usize) -> Self {
    match value {
      0 => TrayIcon::Default,
      1 => TrayIcon::Unread,
      2 => TrayIcon::Connected,
      3 => TrayIcon::Muted,
      4 => TrayIcon::Deafened,
      5 => TrayIcon::Speaking,
      6 => TrayIcon::Video,
      7 => TrayIcon::Streaming,
      _ => TrayIcon::Default,
    }
  }

  // Check if it makes sense for us to overwrite the tray icon (basically, "is the tray anything other than default/unread?")
  pub fn is_overwrite(&self) -> bool {
    matches!(self, TrayIcon::Default | TrayIcon::Unread)
  }
}

impl FromStr for TrayIcon {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    match s {
      #[cfg(not(target_os = "macos"))]
      "unread" => Ok(TrayIcon::Unread),
      "connected" => Ok(TrayIcon::Connected),
      "muted" => Ok(TrayIcon::Muted),
      "deafened" => Ok(TrayIcon::Deafened),
      "speaking" => Ok(TrayIcon::Speaking),
      "video" => Ok(TrayIcon::Video),
      "streaming" => Ok(TrayIcon::Streaming),
      _ => Ok(TrayIcon::Default),
    }
  }
}

pub static TRAY_STATE: AtomicUsize = AtomicUsize::new(0);

#[tauri::command]
pub fn set_tray_icon(app: AppHandle<crate::Runtime>, event: String) {
  let tray_icon = match event.as_str().parse::<TrayIcon>() {
    Ok(i) => i,
    Err(_) => TrayIcon::Default,
  };

  // Successive unread counts and voice events often map to the same icon.
  let previous = TRAY_STATE.load(Ordering::Relaxed);
  if previous == tray_icon.get_usize() {
    return;
  }
  let Some(tray) = app.tray_by_id("main") else {
    return;
  };
  let icon = match tray_icon.image() {
    Ok(i) => i,
    Err(e) => {
      log!("Error creating tray icon: {:?}", e);
      return;
    }
  };

  if tray.set_icon(Some(icon)).is_ok() {
    TRAY_STATE.store(tray_icon.get_usize(), Ordering::Release);
    #[cfg(windows)]
    if TrayIcon::from_usize(previous).is_overwrite() != tray_icon.is_overwrite() {
      crate::window::background::communication_changed(&app, !tray_icon.is_overwrite());
    }
  }
}

pub fn create_tray(app: &AppHandle<crate::Runtime>) -> Result<(), tauri::Error> {
  let open_item = MenuItemBuilder::with_id("open", "Ouvrir RustCord").build(app)?;
  let reload_item = MenuItemBuilder::with_id("reload", "Recharger Discord").build(app)?;
  let restart_item = MenuItemBuilder::with_id("restart", "Redémarrer RustCord").build(app)?;
  #[cfg(windows)]
  let update_item = MenuItemBuilder::with_id("rustcord_update", "Mettre à jour RustCord…").build(app)?;
  let quit_item = MenuItemBuilder::with_id("quit", "Quitter RustCord").build(app)?;
  let new_window_item = MenuItemBuilder::with_id("new_window", "Nouvelle fenêtre").build(app)?;

  let mut menu = MenuBuilder::new(app).item(&open_item);
  #[cfg(target_os = "windows")]
  let stop_screen = MenuItemBuilder::with_id("rustcord_stop_screen", "Arrêter le partage d’écran")
    .enabled(false)
    .build(app)?;
  #[cfg(target_os = "windows")]
  let mute_pc_audio = MenuItemBuilder::with_id("rustcord_mute_pc_audio", "Couper le son du PC")
    .enabled(false)
    .build(app)?;
  #[cfg(target_os = "windows")]
  {
    menu = menu.items(&[&stop_screen, &mute_pc_audio]);
  }
  #[cfg(windows)]
  { menu = menu.item(&update_item); }
  menu = menu.items(&[&reload_item, &restart_item, &quit_item]);
  if config::with_config(|c| c.multi_instance.unwrap_or(false)) {
    menu = menu.item(&new_window_item);
  }

  let menu = menu.id("main").build()?;

  TrayIconBuilder::with_id("main")
    .icon(TrayIcon::Default.image()?)
    .tooltip("RustCord")
    .menu(&menu)
    .on_menu_event(move |app, event| match event.id().as_ref() {
      #[cfg(target_os = "windows")]
      "rustcord_stop_screen" if SCREEN_ACTIVE.load(Ordering::Acquire) => {
        crate::screen::stop_active()
      }
      #[cfg(target_os = "windows")]
      "rustcord_mute_pc_audio"
        if SCREEN_ACTIVE.load(Ordering::Acquire)
          && PC_AUDIO_ACTIVE.swap(false, Ordering::AcqRel) =>
      {
        crate::screen::mute_active();
        sync_screen_actions();
      }
      #[cfg(windows)]
      "rustcord_update" => {
        if let Some(win) = app.get_webview_window("main") {
          tauri::async_runtime::spawn(async move {
            if !crate::release::rustcord_update(win).await {
              let _ = open::that("https://github.com/devnsanchez/RustCord/releases/latest");
            }
          });
        }
      }
      "quit" => {
        if let Some(win) = app.get_webview_window("main") {
          win.emit("beforeunload", ()).unwrap_or_default();
        }
        app.exit(0);
      }
      "open" => {
        if let Some(win) = app.get_webview_window("main") {
          ultrashow(win);
        }
      }
      "restart" => {
        if let Some(win) = app.get_webview_window("main") {
          win.emit("beforeunload", ()).unwrap_or_default();
        }
        // Allows RunEvent::Exit cleanup to run.
        app.request_restart();
      }
      "reload" => {
        let window = match app.get_webview_window("main") {
          Some(win) => win,
          None => return,
        };
        window.eval("window.location.reload();").unwrap_or_default();
      }
      "new_window" => {
        // Literally just launch another instance of the app
        crate::util::helpers::mark_fds_cloexec();
        match Command::new(std::env::current_exe().unwrap()).spawn() {
          Ok(_) => {}
          Err(e) => {
            log!("Error spawning new window: {:?}", e);
          }
        }
      }
      _ => {}
    })
    .on_tray_icon_event(|tray, event| {
      if let TrayIconEvent::Click {
        button: MouseButton::Left,
        button_state: MouseButtonState::Up,
        ..
      } = event
      {
        let app = tray.app_handle();
        if let Some(win) = app.get_webview_window("main") {
          ultrashow(win);
        }
      }
    })
    .build(app)?;

  #[cfg(target_os = "windows")]
  {
    let _ = STOP_SCREEN.set(stop_screen);
    let _ = MUTE_PC_AUDIO.set(mute_pc_audio);
    sync_screen_actions();
  }

  Ok(())
}

#[cfg(target_os = "macos")]
pub fn get_tray(app: &AppHandle<crate::Runtime>) -> Option<tauri::tray::TrayIcon<crate::Runtime>> {
  app.tray_by_id("main")
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
  use super::*;

  #[test]
  fn embedded_tray_pixels_match_the_original_pngs() {
    let pngs: [&[u8]; 8] = [
      include_bytes!("../../icons/32x32.png"),
      include_bytes!("../../icons/tray/unread.png"),
      include_bytes!("../../icons/tray/connected.png"),
      include_bytes!("../../icons/tray/muted.png"),
      include_bytes!("../../icons/tray/deafened.png"),
      include_bytes!("../../icons/tray/speaking.png"),
      include_bytes!("../../icons/tray/video.png"),
      include_bytes!("../../icons/tray/streaming.png"),
    ];
    for (state, png) in pngs.into_iter().enumerate() {
      let icon = TrayIcon::from_usize(state).image().unwrap();
      let original = Image::from_bytes(png).unwrap();
      assert_eq!((icon.width(), icon.height()), (32, 32));
      assert_eq!(icon.rgba(), original.rgba(), "tray state {state}");
    }
  }
}
