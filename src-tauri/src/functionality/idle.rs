use std::{
  sync::mpsc::{self, RecvTimeoutError},
  time::{Duration, Instant},
};
use system_idle_time::get_idle_time;
use tauri::Listener;

const IDLE_AFTER: Duration = Duration::from_secs(600);
const CHECK_RETURN: Duration = Duration::from_secs(10);
const RESYNC: Duration = Duration::from_secs(120);

// Activity can only push the idle deadline further away. Once idle, keep
// checking for the user's return at the original rate, without waking JS.
fn next_check(inactive: Duration) -> Duration {
  if inactive >= IDLE_AFTER {
    CHECK_RETURN
  } else {
    (IDLE_AFTER - inactive).clamp(CHECK_RETURN, RESYNC)
  }
}

fn dispatch(win: &tauri::WebviewWindow<crate::Runtime>, idle: bool) -> bool {
  let (tx, rx) = mpsc::sync_channel(1);
  // Scheduling eval successfully doesn't mean Shelter is ready yet.
  let script = format!(
    "(() => {{ const d = window.shelter?.flux?.dispatcher; if (!d) return false; \
     d.dispatch({{ type: 'IDLE', idle: {idle} }}); return true; }})()"
  );
  win
    .eval_with_callback(script, move |result| {
      let _ = tx.try_send(result == "true");
    })
    .is_ok()
    && rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
}

pub fn start_idle_watcher(win: &tauri::WebviewWindow<crate::Runtime>) {
  let (reset, reload) = mpsc::sync_channel(1);
  win.listen("js_context_loaded", move |_| {
    let _ = reset.try_send(());
  });
  let win = win.clone();

  std::thread::spawn(move || {
    let mut last = None;
    loop {
      let mut delay = CHECK_RETURN;
      if let Ok(inactive) = get_idle_time() {
        let idle = inactive >= IDLE_AFTER;
        #[cfg(target_os = "windows")]
        let idle_in_front = crate::window::background::system_idle(&win, idle);
        if needs_update(last, idle) {
          last = dispatch(&win, idle).then(|| (idle, Instant::now()));
        }
        if last.is_some() {
          delay = next_check(inactive);
        }
        #[cfg(target_os = "windows")]
        if idle_in_front {
          // Restore normal memory use rapidly on return, with no extra JS calls.
          delay = Duration::from_secs(1);
        }
      }
      match reload.recv_timeout(delay) {
        Ok(()) => last = None,
        Err(RecvTimeoutError::Disconnected) => return,
        Err(RecvTimeoutError::Timeout) => {}
      }
    }
  });
}

fn needs_update(last: Option<(bool, Instant)>, idle: bool) -> bool {
  last.is_none_or(|(previous, sent)| previous != idle || sent.elapsed() >= RESYNC)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn active_hour_and_idle_deadline() {
    let mut elapsed = Duration::ZERO;
    let mut checks = 0;
    while elapsed < Duration::from_secs(3600) {
      checks += 1;
      elapsed += next_check(Duration::ZERO);
    }
    assert_eq!(checks, 30);
    assert_eq!(next_check(Duration::from_secs(560)), Duration::from_secs(40));
    assert_eq!(next_check(Duration::from_secs(599)), CHECK_RETURN);
    assert_eq!(next_check(IDLE_AFTER), CHECK_RETURN);
    assert_eq!(next_check(Duration::from_secs(4200)), CHECK_RETURN);
  }

  #[test]
  fn startup_reload_failed_delivery_and_return_are_resynchronized() {
    assert!(needs_update(None, false));
    let last = Some((true, Instant::now()));
    assert!(!needs_update(last, true));
    assert!(needs_update(last, false));
    assert!(needs_update(Some((true, Instant::now() - RESYNC)), true));
  }
}
