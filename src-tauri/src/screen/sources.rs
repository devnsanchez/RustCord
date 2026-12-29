//! Metadata for the private RustCord chooser. Native handles and identity
//! checks stay in this process. Listing sources never creates a capture item.

use super::Reply;
use ::windows::{
  Graphics::Capture::GraphicsCaptureItem,
  Win32::{
    Foundation::{
      E_ACCESSDENIED, E_HANDLE, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL,
      ERROR_ACCESS_DISABLED_BY_POLICY, ERROR_INVALID_MONITOR_HANDLE, ERROR_INVALID_WINDOW_HANDLE,
      ERROR_NOT_SUPPORTED, HWND, LPARAM, RECT, REGDB_E_CLASSNOTREG, RO_E_CLOSED,
    },
    Graphics::{
      Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
      Gdi::{
        DISPLAY_DEVICE_MIRRORING_DRIVER, DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors,
        GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFOEXW, MonitorFromWindow,
      },
    },
    System::{
      Threading::GetCurrentProcessId, WinRT::Graphics::Capture::IGraphicsCaptureItemInterop,
    },
    UI::WindowsAndMessaging::{
      EDD_GET_DEVICE_INTERFACE_NAME, EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE,
      GetAncestor, GetClassNameW, GetShellWindow, GetWindow, GetWindowDisplayAffinity,
      GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
      IsWindowVisible, MONITORINFOF_PRIMARY, WS_CHILD, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
      WS_EX_TOOLWINDOW,
    },
  },
  core::{BOOL, Error, PCWSTR, factory},
};
use std::{mem::size_of, ptr};

// These are borrowed USER handles, never pointers into our address space.
// Keep their opaque values as integers and revalidate before use.
pub(super) struct Source {
  handle: usize,
  identity: Identity,
  title: String,
  detail: String,
}

#[derive(PartialEq)]
enum Identity {
  Screen {
    adapter: [u16; 32],
    path: Vec<u16>,
    bounds: RECT,
    primary: bool,
  },
  Window {
    process: u32,
    started: Option<u64>,
    thread: u32,
    class: String,
    caption: Vec<u16>,
  },
}

// Copy only display strings and the kind to the local UI thread. The item
// identity, validation data and native handles never leave this worker.
pub(super) struct Row {
  pub(super) window: bool,
  pub(super) title: String,
  pub(super) detail: String,
}

pub(super) enum Target {
  Item(GraphicsCaptureItem),
  // Only a validated, explicitly selected monitor can reach DXGI.
  Desktop(Source),
}

fn use_duplication(screen: bool, code: ::windows::core::HRESULT) -> bool {
  screen && code == E_INVALIDARG
}

impl Source {
  pub(super) fn describe(&self) -> Row {
    Row {
      window: matches!(self.identity, Identity::Window { .. }),
      title: self.title.clone(),
      detail: self.detail.clone(),
    }
  }

  pub(super) fn audio_identity(&self) -> Option<(u32, u64)> {
    match self.identity {
      Identity::Window {
        process,
        started: Some(start),
        ..
      } => Some((process, start)),
      _ => None,
    }
  }

  fn still_matches(&self) -> bool {
    let current = match self.identity {
      Identity::Screen { .. } => screen(self.handle),
      Identity::Window { .. } => window(self.handle),
    };
    current.is_some_and(|source| source.identity == self.identity)
  }

  pub(super) fn screen_details(&self) -> Option<(HMONITOR, &[u16; 32], RECT)> {
    match &self.identity {
      Identity::Screen {
        adapter, bounds, ..
      } => Some((HMONITOR(self.handle as _), adapter, *bounds)),
      Identity::Window { .. } => None,
    }
  }

  pub(super) fn verify_screen(&self) -> ::windows::core::Result<()> {
    if self.screen_details().is_some() && self.still_matches() {
      Ok(())
    } else {
      Err(RO_E_CLOSED.into())
    }
  }

  /// Called by the MTA worker only for the row explicitly approved in the
  /// private panel. Never resolve a replacement from the current list order.
  pub(super) fn open(self) -> Reply<Target> {
    let interop =
      factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(selection_error)?;
    if !self.still_matches() {
      return Err("closed");
    }
    // SAFETY: the handle came from the corresponding USER enumeration.
    // The interop factory receives it as an opaque value, not a dereference.
    let screen = matches!(&self.identity, Identity::Screen { .. });
    let item: ::windows::core::Result<GraphicsCaptureItem> = unsafe {
      if screen {
        interop.CreateForMonitor(HMONITOR(self.handle as _))
      } else {
        interop.CreateForWindow(HWND(self.handle as _))
      }
    };
    // Never retry factory failures, denial, closure or a window selection.
    // In particular, a failed window must never disclose its whole screen.
    match item {
      Ok(item) if self.still_matches() => Ok(Target::Item(item)),
      Ok(_) => Err("closed"),
      Err(e) if use_duplication(screen, e.code()) => {
        if !self.still_matches() {
          return Err("closed");
        }
        crate::log!("RustCord share monitor.interop 0x{:08X}", e.code().0);
        Ok(Target::Desktop(self))
      }
      Err(e) => Err(selection_error(e)),
    }
  }
}

fn selection_error(e: Error) -> &'static str {
  crate::log!("RustCord share selection 0x{:08X}", e.code().0);
  let code = e.code();
  if code == E_ACCESSDENIED || code == ERROR_ACCESS_DISABLED_BY_POLICY.to_hresult() {
    "denied"
  } else if matches!(code, E_HANDLE | RO_E_CLOSED)
    || code == ERROR_INVALID_MONITOR_HANDLE.to_hresult()
    || code == ERROR_INVALID_WINDOW_HANDLE.to_hresult()
  {
    "closed"
  } else if matches!(code, E_NOINTERFACE | E_NOTIMPL | REGDB_E_CLASSNOTREG)
    || code == ERROR_NOT_SUPPORTED.to_hresult()
  {
    "unsupported"
  } else {
    "selection"
  }
}

fn dimensions(rect: RECT) -> Option<String> {
  let width = rect.right.checked_sub(rect.left)?;
  let height = rect.bottom.checked_sub(rect.top)?;
  (width > 0 && height > 0).then(|| format!("{width} × {height}"))
}

fn screen(handle: usize) -> Option<Source> {
  let mut info = MONITORINFOEXW::default();
  info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
  // SAFETY: cbSize requests the extended structure. Pass the pointer to
  // the entire structure, which starts with MONITORINFO.
  if !unsafe { GetMonitorInfoW(HMONITOR(handle as _), ptr::from_mut(&mut info).cast()) }.as_bool()
    || info.szDevice[0] == 0
    || !info.szDevice.contains(&0)
  {
    return None;
  }
  let bounds = info.monitorInfo.rcMonitor;
  let size = dimensions(bounds)?;
  let primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
  // Retain the monitor interface path for hot-plug detection when the driver
  // exposes one. Virtual displays may have only a GDI adapter name.
  let mut device = DISPLAY_DEVICEW {
    cb: size_of::<DISPLAY_DEVICEW>() as u32,
    ..Default::default()
  };
  // SAFETY: the adapter name is NUL terminated and device is writable.
  let found = unsafe {
    EnumDisplayDevicesW(
      PCWSTR(info.szDevice.as_ptr()),
      0,
      &mut device,
      EDD_GET_DEVICE_INTERFACE_NAME,
    )
  }
  .as_bool();
  if found && device.StateFlags.0 & DISPLAY_DEVICE_MIRRORING_DRIVER.0 != 0 {
    return None;
  }
  let path = device
    .DeviceID
    .iter()
    .copied()
    .take_while(|c| *c != 0)
    .collect();
  Some(Source {
    handle,
    identity: Identity::Screen {
      adapter: info.szDevice,
      path,
      bounds,
      primary,
    },
    title: String::new(), // assigned in presentation order
    detail: if primary {
      format!("Principal · {size}")
    } else {
      size
    },
  })
}

fn display_title(caption: &[u16]) -> Option<String> {
  let clean: String = String::from_utf16_lossy(caption)
    .chars()
    .filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    .collect();
  let clean = clean.trim();
  if clean.is_empty() {
    return None;
  }
  let mut chars = clean.chars();
  let mut title: String = chars.by_ref().take(95).collect();
  if chars.next().is_some() {
    title.push('…');
  }
  Some(title)
}

fn window(handle: usize) -> Option<Source> {
  let hwnd = HWND(handle as _);
  let mut process = 0;
  let mut class = [0u16; 256];
  let mut caption = [0u16; 256];
  let mut rect = RECT::default();
  let mut cloaked = 0u32;
  let mut affinity = 0;
  // SAFETY: only query metadata for this borrowed HWND. Outputs are stack
  // values with the requested sizes. Never read a caption in our own process.
  unsafe {
    let thread = GetWindowThreadProcessId(hwnd, Some(&mut process));
    if thread == 0
      || process == 0
      || process == GetCurrentProcessId()
      || hwnd == GetShellWindow()
      || !IsWindowVisible(hwnd).as_bool()
      || IsIconic(hwnd).as_bool()
      || GetAncestor(hwnd, GA_ROOT) != hwnd
      || GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD.0 != 0
      || MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL).0.is_null()
    {
      return None;
    }
    let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0
      || (style & WS_EX_APPWINDOW.0 == 0 && GetWindow(hwnd, GW_OWNER).is_ok())
    {
      return None;
    }
    DwmGetWindowAttribute(
      hwnd,
      DWMWA_CLOAKED,
      ptr::from_mut(&mut cloaked).cast(),
      size_of::<u32>() as u32,
    )
    .ok()?;
    // Display affinity can be queried only on some window types.
    if cloaked != 0 || (GetWindowDisplayAffinity(hwnd, &mut affinity).is_ok() && affinity != 0) {
      return None;
    }
    GetWindowRect(hwnd, &mut rect).ok()?;
    let size = dimensions(rect)?;
    let class_len = GetClassNameW(hwnd, &mut class);
    if class_len <= 0 {
      return None;
    }
    let class = String::from_utf16_lossy(class.get(..class_len as usize)?);
    if matches!(
      class.as_str(),
      "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
      return None;
    }
    let len = GetWindowTextW(hwnd, &mut caption);
    if len <= 0 {
      return None;
    }
    let caption = caption.get(..len as usize)?.to_vec();
    let title = display_title(&caption)?;
    Some(Source {
      handle,
      identity: Identity::Window {
        process,
        started: super::audio::process_start(process),
        thread,
        class,
        caption,
      },
      title,
      detail: format!("Fenêtre · {size}"),
    })
  }
}

unsafe extern "system" fn collect_screen(
  handle: HMONITOR,
  _: HDC,
  _: *mut RECT,
  data: LPARAM,
) -> BOOL {
  // SAFETY: EnumDisplayMonitors invokes this synchronously with the unique
  // vector passed by available(). No pointer escapes the callback.
  unsafe { (&mut *(data.0 as *mut Vec<usize>)).push(handle.0 as usize) };
  BOOL(1)
}

unsafe extern "system" fn collect_window(handle: HWND, data: LPARAM) -> BOOL {
  // SAFETY: EnumWindows has the same synchronous callback contract.
  unsafe { (&mut *(data.0 as *mut Vec<usize>)).push(handle.0 as usize) };
  BOOL(1)
}

fn number_screens(screens: &mut [Source]) {
  screens.sort_by_key(|s| match &s.identity {
    Identity::Screen {
      primary, bounds, ..
    } => (!*primary, bounds.left, bounds.top),
    Identity::Window { .. } => unreachable!(),
  });
  for (index, source) in screens.iter_mut().enumerate() {
    source.title = format!("Écran {}", index + 1);
  }
}

pub(super) fn available() -> Reply<Vec<Source>> {
  let mut displays = Vec::<usize>::new();
  let mut windows = Vec::<usize>::new();
  // SAFETY: both callbacks finish before the vectors are read or moved.
  // A null HDC enumerates display metadata without reading any pixels.
  unsafe {
    if !EnumDisplayMonitors(
      None,
      None,
      Some(collect_screen),
      LPARAM(ptr::from_mut(&mut displays) as isize),
    )
    .as_bool()
    {
      return Err("sources");
    }
    EnumWindows(
      Some(collect_window),
      LPARAM(ptr::from_mut(&mut windows) as isize),
    )
    .map_err(|_| "sources")?;
  }
  let mut rows: Vec<_> = displays.into_iter().filter_map(screen).collect();
  number_screens(&mut rows);
  rows.extend(windows.into_iter().filter_map(window));
  if rows.is_empty() {
    Err("sources")
  } else {
    Ok(rows)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  // Windows integration check for the specific COM registration used by
  // the new path. This never enumerates sources, opens an item or creates a
  // capture session. No desktop, microphone or audio APIs are called.
  #[test]
  #[ignore = "requires Windows Graphics Capture interop"]
  fn interop_factory_is_registered_without_opening_a_source() {
    use ::windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    // SAFETY: fresh test worker, paired with RoUninitialize by Apartment.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
    let _apartment = super::super::Apartment;
    let _factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().unwrap();
  }

  #[test]
  fn fallback_exclusively_for_a_monitor_rejected_as_invalid_argument() {
    assert!(use_duplication(true, E_INVALIDARG));
    assert!(!use_duplication(false, E_INVALIDARG));
    for code in [
      E_ACCESSDENIED,
      ERROR_ACCESS_DISABLED_BY_POLICY.to_hresult(),
      RO_E_CLOSED,
      E_NOTIMPL,
      ERROR_INVALID_MONITOR_HANDLE.to_hresult(),
      E_HANDLE,
      REGDB_E_CLASSNOTREG,
      ::windows::core::HRESULT::from_win32(1223),
    ] {
      assert!(!use_duplication(true, code));
    }
  }

  #[test]
  fn rows_are_send_and_expose_no_native_identifiers() {
    fn assert_send<T: Send>() {}
    assert_send::<Source>();
    let fake = |primary| Source {
      handle: 123,
      identity: Identity::Screen {
        adapter: [42; 32],
        path: vec![10],
        bounds: RECT::default(),
        primary,
      },
      title: String::new(),
      detail: if primary { "Principal" } else { "Secondaire" }.into(),
    };
    let mut rows = [fake(false), fake(true)];
    number_screens(&mut rows);
    let Row {
      window,
      title,
      detail,
    } = rows[0].describe();
    assert!(!window);
    assert_eq!(title, "Écran 1");
    assert_eq!(detail, "Principal");
    assert_eq!(rows[1].describe().title, "Écran 2");
  }

  #[test]
  fn labels_are_bounded_and_do_not_include_control_characters() {
    let title = |s: &str| display_title(&s.encode_utf16().collect::<Vec<_>>());
    assert_eq!(title(" \n\t "), None);
    assert_eq!(title("  Fenêtre\u{202e}  ").as_deref(), Some("Fenêtre"));
    let long = title(&"é".repeat(150)).unwrap();
    assert_eq!(long.chars().count(), 96);
    assert!(long.ends_with('…'));
    assert_eq!(dimensions(RECT::default()), None);
    assert_eq!(
      dimensions(RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080
      })
      .as_deref(),
      Some("1920 × 1080")
    );
  }
}
