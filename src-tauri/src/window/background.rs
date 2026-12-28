//! Keep the main webview connected, but stop drawing it when Windows hides
//! its parent. Popouts have independent visibility and must keep rendering.
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{WebviewWindow, WindowEvent};
use webview2_com::Microsoft::Web::WebView2::Win32::{
  COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
  ICoreWebView2_19,
};
use windows::core::Interface;

type MainWindow = WebviewWindow<crate::Runtime>;
static BACKGROUND: AtomicBool = AtomicBool::new(false);

fn transition(is_main: bool, previous: bool, hidden: bool) -> bool {
  is_main && previous != hidden
}

pub fn set(win: &MainWindow, hidden: bool) {
  let is_main = win.label() == "main";
  // Keep the comparison on the WebView thread so rapid hide/show requests
  // are applied in order even when issued from different threads.
  let _ = win.with_webview(move |webview| {
    if !transition(is_main, BACKGROUND.load(Ordering::Relaxed), hidden) {
      return;
    }
    let controller = webview.controller();
    // SAFETY: Tauri owns this live controller and runs the closure in its COM
    // apartment. Neither the controller nor the optional interface escapes.
    unsafe {
      if let Err(error) = controller.SetIsVisible(!hidden) {
        crate::log!("WebView visibility change failed: {error}");
        return;
      }
      BACKGROUND.store(hidden, Ordering::Relaxed);
      if let Ok(view) = controller.CoreWebView2().and_then(|v| v.cast::<ICoreWebView2_19>()) {
        let level = if hidden {
          COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
          COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        // Best effort, including on older WebView2 runtimes. Do not suspend
        // JS, audio or network activity: calls and notifications stay live.
        let _ = view.SetMemoryUsageTargetLevel(level);
      }
    }
  });
}

pub fn watch(win: &MainWindow) {
  let main = win.clone();
  win.on_window_event(move |event| {
    let background = BACKGROUND.load(Ordering::Relaxed);
    match event {
      // Tao forwards WM_SIZE when minimized and restored. Avoid querying
      // Windows on every pixel of a normal resize.
      WindowEvent::Resized(size) if background || size.width == 0 || size.height == 0 => {}
      WindowEvent::Focused(true) if background => {}
      _ => return,
    }
    if let (Ok(visible), Ok(minimized)) = (main.is_visible(), main.is_minimized()) {
      set(&main, !visible || minimized);
    }
  });
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn hide_restore_and_ignore_repeated_events_or_popouts() {
    let mut previous = false;
    let mut changes = vec![];
    for (label, hidden) in [
      ("main", false), ("popout-0", true), ("main", true), ("main", true),
      ("popout-1", false), ("main", false), ("main", false),
    ] {
      if transition(label == "main", previous, hidden) {
        changes.push(hidden);
        previous = hidden;
      }
    }
    assert_eq!(changes, [true, false]);
  }
}
