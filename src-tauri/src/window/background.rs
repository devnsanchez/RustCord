//! Keep the main webview connected. A visible, unfocused client may release
//! memory after a grace period, but only a hidden parent stops rendering.
use std::{
  cell::{Cell, RefCell},
  sync::atomic::{AtomicBool, Ordering},
  time::Duration,
};
use tauri::{Manager, WebviewWindow, WindowEvent, async_runtime};
use webview2_com::IsDocumentPlayingAudioChangedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
  COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
  ICoreWebView2_19,
};
use windows::core::{BOOL, Interface};

use crate::functionality::tray::{TRAY_STATE, TrayIcon};

type MainWindow = WebviewWindow<crate::Runtime>;
const GRACE: Duration = Duration::from_secs(45);
static HIDDEN: AtomicBool = AtomicBool::new(false);
static LOW: AtomicBool = AtomicBool::new(false);
static UNFOCUSED: AtomicBool = AtomicBool::new(false);
static AWAY: AtomicBool = AtomicBool::new(false);

fn managed(label: &str) -> bool {
  label == "main"
}

// Window events and WebView callbacks run on Tauri's UI thread. A cancelled
// timer may already have queued its callback, so also check its generation.
thread_local! {
  static GENERATION: Cell<u64> = const { Cell::new(0) };
  static TIMER: RefCell<Option<async_runtime::JoinHandle<()>>> = const { RefCell::new(None) };
}

fn cancel_timer() -> u64 {
  if let Some(task) = TIMER.take() {
    task.abort();
  }
  let next = GENERATION.get().wrapping_add(1);
  GENERATION.set(next);
  next
}

fn arm_timer(win: &MainWindow) {
  let ticket = cancel_timer();
  let main = win.clone();
  TIMER.replace(Some(async_runtime::spawn(async move {
    tokio::time::sleep(GRACE).await;
    apply(&main, Request::Inactive(ticket));
  })));
}

#[derive(Clone, Copy)]
enum Request {
  Visibility(bool),
  Inactive(u64),
  Communication,
  SystemIdle(bool),
}

#[derive(Debug, PartialEq, Eq)]
struct Target {
  hidden: bool,
  low: bool,
}

fn target(request: Request, hidden: bool, generation: u64, busy: bool) -> Option<Target> {
  match request {
    Request::Visibility(hidden) => Some(Target {
      hidden,
      low: hidden,
    }),
    Request::Inactive(ticket) if !hidden && ticket == generation && !busy => Some(Target {
      hidden: false,
      low: true,
    }),
    Request::SystemIdle(idle) if !hidden && (!idle || !busy) => Some(Target {
      hidden: false,
      low: idle,
    }),
    Request::Communication if !hidden => Some(Target {
      hidden: false,
      low: false,
    }),
    _ => None,
  }
}

fn apply(win: &MainWindow, request: Request) {
  if !managed(win.label()) {
    return;
  }
  let _ = win.with_webview(move |webview| {
    let hidden = HIDDEN.load(Ordering::Relaxed);
    if matches!(request, Request::Visibility(_)) {
      cancel_timer();
    }
    if let Request::SystemIdle(idle) = request
      && (AWAY.load(Ordering::Acquire) != idle || UNFOCUSED.load(Ordering::Acquire))
    {
      return;
    }
    if matches!(request, Request::SystemIdle(false)) {
      cancel_timer();
    }
    let busy = matches!(request, Request::Inactive(_) | Request::SystemIdle(true))
      && (crate::screen::busy()
        || !TrayIcon::from_usize(TRAY_STATE.load(Ordering::Acquire)).is_overwrite());
    let Some(next) = target(request, hidden, GENERATION.get(), busy) else {
      return;
    };
    let controller = webview.controller();
    // SAFETY: Tauri owns this live controller and runs the closure in its COM
    // apartment. Neither the controller nor the optional interface escapes.
    unsafe {
      if next.hidden != hidden {
        if let Err(error) = controller.SetIsVisible(!next.hidden) {
          crate::log!("WebView visibility change failed: {error}");
          return;
        }
        HIDDEN.store(next.hidden, Ordering::Release);
      }
      if next.low == LOW.load(Ordering::Relaxed) {
        return;
      }
      let Ok(view) = controller
        .CoreWebView2()
        .and_then(|v| v.cast::<ICoreWebView2_19>())
      else {
        return;
      };
      if next.low && !next.hidden {
        let mut playing = BOOL::default();
        if view.IsDocumentPlayingAudio(&mut playing).is_err() || playing.as_bool() {
          return;
        }
      }
      let level = if next.low {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
      } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
      };
      // Never suspend scripts, network, or audio. A failed request must not
      // suppress the next attempt to restore the normal target.
      match view.SetMemoryUsageTargetLevel(level) {
        Ok(()) => LOW.store(next.low, Ordering::Release),
        Err(error) => crate::log!("WebView memory target change failed: {error}"),
      }
    }
  });
}

pub fn set(win: &MainWindow, hidden: bool) {
  apply(win, Request::Visibility(hidden));
}

// Reuse the idle signal already sampled for Discord presence. Only the main
// window left in front needs this path. Background windows have their own
// grace period. A late callback must never promote a hidden window.
pub fn system_idle(win: &MainWindow, idle: bool) -> bool {
  let changed = AWAY.swap(idle, Ordering::AcqRel) != idle;
  if HIDDEN.load(Ordering::Acquire) || UNFOCUSED.load(Ordering::Acquire) {
    return false;
  }
  if changed || (!idle && LOW.load(Ordering::Acquire)) {
    apply(win, Request::SystemIdle(idle));
  }
  idle
}

pub fn communication_changed(app: &tauri::AppHandle<crate::Runtime>, active: bool) {
  if HIDDEN.load(Ordering::Acquire) {
    return;
  }
  if active {
    if LOW.load(Ordering::Acquire)
      && let Some(main) = app.get_webview_window("main")
    {
      apply(&main, Request::Communication);
    }
  } else if (UNFOCUSED.load(Ordering::Acquire) || AWAY.load(Ordering::Acquire))
    && let Some(main) = app.get_webview_window("main")
  {
    // Audio may have been running when the initial timer expired. Try again
    // after playback stops, without a periodic wake-up for background calls.
    let _ = app.run_on_main_thread(move || {
      if (UNFOCUSED.load(Ordering::Acquire) || AWAY.load(Ordering::Acquire))
        && !HIDDEN.load(Ordering::Acquire)
      {
        arm_timer(&main);
      }
    });
  }
}

pub fn watch(win: &MainWindow) {
  if !managed(win.label()) {
    return;
  }
  let app = win.app_handle().clone();
  let _ = win.with_webview(move |webview| {
    // SAFETY: subscribe once on the WebView's COM thread. Only the Tauri
    // application handle is captured, never the COM view or controller.
    unsafe {
      let Ok(view) = webview
        .controller()
        .CoreWebView2()
        .and_then(|v| v.cast::<ICoreWebView2_19>())
      else {
        return;
      };
      let handler =
        IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _| {
          if let Some(view) = sender.and_then(|v| v.cast::<ICoreWebView2_19>().ok()) {
            let mut playing = BOOL::default();
            if view.IsDocumentPlayingAudio(&mut playing).is_ok() {
              communication_changed(&app, playing.as_bool());
            }
          }
          Ok(())
        }));
      let mut token = 0;
      let _ = view.add_IsDocumentPlayingAudioChanged(&handler, &mut token);
    }
  });
  let main = win.clone();
  win.on_window_event(move |event| {
    if let WindowEvent::Focused(focused) = event {
      UNFOCUSED.store(!focused, Ordering::Release);
    }
    let hidden = HIDDEN.load(Ordering::Relaxed);
    match event {
      WindowEvent::Focused(false) if !hidden => return arm_timer(&main),
      WindowEvent::Focused(true) if !hidden => return set(&main, false),
      WindowEvent::Destroyed => {
        cancel_timer();
        return;
      }
      // Query Windows on minimize/restore, not on every normal resize.
      WindowEvent::Resized(size) if hidden || size.width == 0 || size.height == 0 => {}
      WindowEvent::Focused(true) => {}
      _ => return,
    }
    if let (Ok(visible), Ok(minimized)) = (main.is_visible(), main.is_minimized()) {
      set(&main, !visible || minimized);
    }
  });
}

// A minimized popout can outlive a call. Keep its state independent from the
// main controller and don't hide the view or suspend the document. Resolve
// the label on demand so no closed popout is kept alive by its own callback.
pub fn watch_popout(win: &MainWindow) {
  let app = win.app_handle().clone();
  let label = win.label().to_owned();
  let low = std::sync::Arc::new(AtomicBool::new(false));
  win.on_window_event(move |event| {
    let was_low = low.load(Ordering::Acquire);
    match event {
      WindowEvent::Focused(_) => {}
      WindowEvent::Resized(size) if was_low || size.width == 0 || size.height == 0 => {}
      _ => return,
    }
    let Some(win) = app.get_webview_window(&label) else {
      return;
    };
    let Ok(minimized) = win.is_minimized() else {
      return;
    };
    if minimized == was_low {
      return;
    }
    let status = low.clone();
    let _ = win.with_webview(move |webview| {
      // SAFETY: the live popout's COM interface stays on the owning UI thread.
      unsafe {
        let Ok(view) = webview
          .controller()
          .CoreWebView2()
          .and_then(|v| v.cast::<ICoreWebView2_19>())
        else {
          return;
        };
        let level = if minimized {
          let mut playing = BOOL::default();
          if view.IsDocumentPlayingAudio(&mut playing).is_err()
            || playing.as_bool()
            || crate::screen::busy()
            || !TrayIcon::from_usize(TRAY_STATE.load(Ordering::Acquire)).is_overwrite()
          {
            return;
          }
          COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
          COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        if view.SetMemoryUsageTargetLevel(level).is_ok() {
          status.store(minimized, Ordering::Release);
        }
      }
    });
  });
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn idle_front_window_keeps_playback_and_never_reshows_hidden_windows() {
    for idle in [false, true] {
      for busy in [false, true] {
        assert_eq!(target(Request::SystemIdle(idle), true, 0, busy), None);
        let expected = (!idle || !busy).then_some(Target {
          hidden: false,
          low: idle,
        });
        assert_eq!(target(Request::SystemIdle(idle), false, 0, busy), expected);
      }
    }
  }

  #[test]
  fn inactive_can_release_memory_without_hiding_or_suspending() {
    assert_eq!(GRACE, Duration::from_secs(45));
    let ticket = cancel_timer();
    let idle = Request::Inactive(ticket);
    assert_eq!(
      target(idle, false, ticket, false),
      Some(Target {
        hidden: false,
        low: true
      })
    );
    assert_eq!(target(idle, false, ticket, true), None);
    assert_eq!(target(idle, true, ticket, false), None);
    // Rapid refocus before the queued timer callback runs.
    cancel_timer();
    assert_eq!(target(idle, false, GENERATION.get(), false), None);
  }

  #[test]
  fn focus_and_calls_restore_visible_client_without_opening_the_tray() {
    for request in [Request::Visibility(false), Request::Communication] {
      assert_eq!(
        target(request, false, 1, true),
        Some(Target {
          hidden: false,
          low: false
        })
      );
    }
    assert_eq!(target(Request::Communication, true, 1, true), None);
  }

  #[test]
  fn hide_restore_and_ignore_repeated_events_or_popouts() {
    let mut previous = false;
    let mut changes = vec![];
    for (label, hidden) in [
      ("main", false),
      ("popout-0", true),
      ("main", true),
      ("main", true),
      ("popout-1", false),
      ("main", false),
      ("main", false),
    ] {
      if !managed(label) {
        continue;
      }
      let next = target(Request::Visibility(hidden), previous, 0, false).unwrap();
      assert_eq!(next.low, hidden);
      if previous != next.hidden {
        changes.push(next.hidden);
        previous = next.hidden;
      }
    }
    assert_eq!(changes, [true, false]);
  }
}
