//! RustCord's private, owner-drawn Windows dialog. Uses the same UI thread
//! and owner as the original working quality dialog. No secondary browser,
//! page navigation, synthetic input or IPC for the source list or consent.
use super::{
  Choice, Main, Reply, active, authorize,
  paint::{Paint, Role},
  sources::{Row, Source},
};
use ::windows::{
  Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Gdi::{HDC, InvalidateRect},
    UI::{
      Controls::DRAWITEMSTRUCT,
      Input::KeyboardAndMouse::EnableWindow,
      WindowsAndMessaging::{
        BS_OWNERDRAW, DS_CENTER, DS_SETFONT, DialogBoxIndirectParamW, EndDialog, GWLP_USERDATA,
        GetClientRect, GetDlgItem, GetWindowLongPtrW, IDCANCEL, IDOK, KillTimer, SW_HIDE,
        SW_SHOWNA, SetDlgItemTextW, SetTimer, SetWindowLongPtrW, ShowWindow, WM_CLOSE, WM_COMMAND,
        WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND,
        WM_INITDIALOG, WM_NCDESTROY, WM_TIMER, WS_CHILD, WS_CLIPCHILDREN, WS_DISABLED, WS_POPUP,
        WS_TABSTOP, WS_VISIBLE,
      },
    },
  },
  core::PCWSTR,
};
use std::{
  cell::Cell,
  sync::mpsc,
  time::{Duration, Instant},
};

type Selection = (usize, Choice);
const LIMIT: Duration = Duration::from_secs(120);
const TICK: usize = 1;
const SHARE: u16 = IDOK.0 as u16;
const CANCEL: u16 = IDCANCEL.0 as u16;
const CLOSE: u16 = 10;
const SCREENS: u16 = 11;
const WINDOWS: u16 = 12;
const CHANGE: u16 = 13;
const SOUND: u16 = 14;
const FILTER_DISCORD: u16 = 15;
const APPLICATION: u16 = 16;
const PREV: u16 = 17;
const NEXT: u16 = 18;
const PAGE: u16 = 19;
const SMOOTH: u16 = 24;
const TEXT: u16 = 25;
const BACK: u16 = 26;
const TILE: u16 = 50;
const PAGE_SIZE: u16 = 4;
const QUALITY: u16 = 30;
const SPEED: u16 = 40;
const RESOLUTIONS: [(u32, &str); 6] = [
  (480, "480p"),
  (720, "720p"),
  (1080, "1080p"),
  (1440, "1440p"),
  (2160, "2160p"),
  (0, "Source"),
];
const RATES: [(u32, &str); 4] = [(15, "15"), (30, "30"), (60, "60"), (120, "120")];
const SOUND_DETAIL: &str = "Le son des applications du PC pourra être diffusé.";
const FILTER_DETAIL: &str = "Écarte aussi le retour de RustMeeter.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
  Both,
  Sources,
  Settings,
}

struct Element {
  view: View,
  role: Role,
  id: u16,
  title: &'static str,
  rect: [u16; 4],
}
struct Layout {
  width: u16,
  height: u16,
  footer: u16,
  elements: Vec<Element>,
}

fn layout(sound: bool) -> Layout {
  use View::{Both, Settings, Sources};
  let mut elements = Vec::new();
  let mut add = |view, role, id, title, rect| {
    elements.push(Element {
      view,
      role,
      id,
      title,
      rect,
    })
  };
  add(Both, Role::Title, 20, "Partage d’écran", [24, 7, 204, 16]);
  add(Both, Role::Close, CLOSE, "Fermer", [228, 3, 20, 20]);

  // A fixed two-column grid keeps every source a real accessible button.
  // Never obtain a thumbnail, capture item, or audio handle before consent.
  add(
    Sources,
    Role::Hint,
    21,
    "Choisis ce que tu veux partager avec tes amis.",
    [9, 24, 234, 14],
  );
  add(
    Sources,
    Role::Tab,
    WINDOWS,
    "Applications",
    [9, 42, 117, 20],
  );
  add(Sources, Role::Tab, SCREENS, "Écrans", [126, 42, 117, 20]);
  for i in 0..PAGE_SIZE {
    add(
      Sources,
      Role::Source,
      TILE + i,
      "Source à partager",
      [9 + i % 2 * 121, 69 + i / 2 * 74, 113, 69],
    );
  }
  add(
    Sources,
    Role::Arrow,
    PREV,
    "Page précédente",
    [9, 215, 20, 18],
  );
  add(Sources, Role::Page, PAGE, "", [29, 215, 194, 18]);
  add(
    Sources,
    Role::Arrow,
    NEXT,
    "Page suivante",
    [223, 215, 20, 18],
  );

  add(
    Settings,
    Role::Label,
    22,
    "Ce que tu partages",
    [9, 29, 234, 11],
  );
  add(
    Settings,
    Role::Current,
    CHANGE,
    "Modifier",
    [9, 42, 234, 20],
  );
  if sound {
    add(
      Settings,
      Role::Sound,
      SOUND,
      "Partager le son",
      [9, 65, 234, 21],
    );
    add(
      Settings,
      Role::Sound,
      APPLICATION,
      "Uniquement cette application",
      [9, 86, 234, 21],
    );
    add(
      Settings,
      Role::Sound,
      FILTER_DISCORD,
      "Exclure les voix Discord",
      [9, 107, 234, 21],
    );
  }
  let y = if sound { 134 } else { 82 };
  let gap = if sound { 33 } else { 49 };
  add(
    Settings,
    Role::Label,
    23,
    "Qualité du stream",
    [9, y, 234, 11],
  );
  add(
    Settings,
    Role::Segment,
    SMOOTH,
    "Vidéo fluide",
    [9, y + 12, 117, 18],
  );
  add(
    Settings,
    Role::Segment,
    TEXT,
    "Texte net",
    [126, y + 12, 117, 18],
  );
  let y = y + gap;
  add(Settings, Role::Label, 27, "Résolution", [9, y, 234, 11]);
  for (i, (_, text)) in RESOLUTIONS.iter().enumerate() {
    add(
      Settings,
      Role::Segment,
      QUALITY + i as u16,
      text,
      [9 + i as u16 * 39, y + 12, 39, 18],
    );
  }
  let y = y + gap;
  add(
    Settings,
    Role::Label,
    28,
    "Images par seconde",
    [9, y, 234, 11],
  );
  for (i, (_, text)) in RATES.iter().enumerate() {
    // Share exact edges at fractional DPI and distribute the two spare units.
    let x = i as u16 * 234 / 4;
    let end = (i as u16 + 1) * 234 / 4;
    add(
      Settings,
      Role::Segment,
      SPEED + i as u16,
      text,
      [9 + x, y + 12, end - x, 18],
    );
  }
  let footer = 239;
  add(
    Sources,
    Role::Cancel,
    CANCEL,
    "Annuler",
    [117, footer + 8, 58, 20],
  );
  add(
    Settings,
    Role::Cancel,
    BACK,
    "Retour",
    [9, footer + 8, 49, 20],
  );
  add(
    Both,
    Role::Share,
    SHARE,
    "Go Live",
    [179, footer + 8, 64, 20],
  );
  Layout {
    width: 252,
    height: footer + 36,
    footer,
    elements,
  }
}

// Standard Win32 DLGTEMPLATE, followed by DWORD-aligned DLGITEMTEMPLATE
// records. Dialog units follow the owner DPI. The popup has no system chrome.
fn template(layout: &Layout) -> Vec<u32> {
  const BUTTON: u16 = 0x80;
  const STATIC: u16 = 0x82;
  const SS_OWNERDRAW: u32 = 0x0d;
  let style = WS_POPUP.0 | WS_CLIPCHILDREN.0 | (DS_SETFONT | DS_CENTER) as u32;
  let mut data = vec![
    style as u16,
    (style >> 16) as u16,
    0,
    0,
    layout.elements.len() as u16,
    0,
    0,
    layout.width,
    layout.height,
    0,
    0,
  ];
  data.extend("RustCord · Partage d’écran\0".encode_utf16());
  data.push(9);
  data.extend("Segoe UI\0".encode_utf16());
  for item in &layout.elements {
    let (class, flags) = match item.role {
      Role::Title | Role::Label | Role::Hint | Role::Page => (STATIC, SS_OWNERDRAW),
      _ => (BUTTON, WS_TABSTOP.0 | BS_OWNERDRAW as u32),
    };
    let style = WS_CHILD.0
      | flags
      | if item.view == View::Both {
        WS_VISIBLE.0
      } else {
        0
      }
      | if item.id == SHARE { WS_DISABLED.0 } else { 0 };
    if data.len() % 2 != 0 {
      data.push(0)
    }
    data.extend([style as u16, (style >> 16) as u16, 0, 0]);
    data.extend(item.rect);
    data.extend([item.id, 0xffff, class]);
    data.extend(item.title.encode_utf16());
    data.extend([0, 0]);
  }
  data.push(0);
  data
    .as_chunks::<2>()
    .0
    .iter()
    .map(|p| u32::from(p[0]) | (u32::from(p[1]) << 16))
    .collect()
}

struct Model {
  rows: Vec<Row>,
  windows: Cell<bool>,
  selected: Cell<Option<usize>>,
  page: Cell<usize>,
  prefs: Cell<Choice>,
  can_share_sound: bool,
}
impl Model {
  fn new(rows: Vec<Row>, prefs: Choice) -> Self {
    let windows = rows.iter().any(|row| row.window);
    Self {
      rows,
      windows: Cell::new(windows),
      selected: Cell::new(None),
      page: Cell::new(0),
      prefs: Cell::new(Choice {
        application_only: windows && prefs.sound,
        ..prefs
      }),
      can_share_sound: prefs.sound,
    }
  }
  fn visible(&self) -> impl Iterator<Item = (usize, &Row)> {
    let windows = self.windows.get();
    self
      .rows
      .iter()
      .enumerate()
      .filter(move |(_, row)| row.window == windows)
  }
  fn tab(&self, windows: bool) {
    self.selected.set(None);
    self.windows.set(windows);
    self.page.set(0);
    self.prefs.set(Choice {
      application_only: windows && self.can_share_sound,
      filter_discord: true,
      ..self.prefs.get()
    });
  }
  fn pages(&self) -> usize {
    self.visible().count().div_ceil(usize::from(PAGE_SIZE))
  }
  fn turn_page(&self, next: bool) {
    if self.selected.get().is_none() {
      let page = self.page.get();
      let target = if next {
        page.saturating_add(1)
      } else {
        page.saturating_sub(1)
      };
      if target < self.pages() {
        self.page.set(target);
      }
    }
  }
  fn slot(&self, id: u16) -> Option<usize> {
    let i = id.checked_sub(TILE)?;
    (i < PAGE_SIZE).then(|| self.page.get() * usize::from(PAGE_SIZE) + usize::from(i))
  }
  fn select(&self, index: usize) {
    let selected = self.visible().nth(index).map(|(i, _)| i);
    if selected != self.selected.replace(selected) && self.can_share_sound {
      self.prefs.set(Choice {
        application_only: self.windows.get(),
        filter_discord: true,
        ..self.prefs.get()
      });
    }
  }
  fn chosen(&self, id: u16) -> bool {
    let p = self.prefs.get();
    match id {
      SCREENS => !self.windows.get(),
      WINDOWS => self.windows.get(),
      SMOOTH => (p.resolution, p.fps) == (720, 60),
      TEXT => (p.resolution, p.fps) == (1080, 30),
      SOUND => p.sound,
      APPLICATION => p.sound && p.application_only,
      FILTER_DISCORD => p.sound && p.filter_discord,
      _ => resolution(id) == Some(p.resolution) || rate(id) == Some(p.fps),
    }
  }
  fn change(&self, id: u16) {
    let mut p = self.prefs.get();
    if id == SMOOTH {
      (p.resolution, p.fps) = (720, 60);
    } else if id == TEXT {
      (p.resolution, p.fps) = (1080, 30);
    } else if let Some(res) = resolution(id) {
      p.resolution = res;
    } else if let Some(fps) = rate(id) {
      p.fps = fps;
    } else if id == SOUND && self.can_share_sound {
      p.sound = !p.sound;
    } else if id == APPLICATION && self.can_share_sound && p.sound && self.windows.get() {
      p.application_only = !p.application_only;
      p.filter_discord = true;
    } else if id == FILTER_DISCORD && self.can_share_sound && p.sound && !p.application_only {
      p.filter_discord = !p.filter_discord;
    }
    self.prefs.set(p);
  }
  fn selection(&self) -> Option<Selection> {
    let i = self.selected.get()?;
    (self.rows.get(i)?.window == self.windows.get()).then_some((i, self.prefs.get()))
  }
}
fn resolution(id: u16) -> Option<u32> {
  RESOLUTIONS
    .get(id.checked_sub(QUALITY)? as usize)
    .map(|p| p.0)
}
fn rate(id: u16) -> Option<u32> {
  RATES.get(id.checked_sub(SPEED)? as usize).map(|p| p.0)
}

struct Dialog {
  key: String,
  model: Model,
  layout: Layout,
  paint: Paint,
  expires: Instant,
  result: Cell<Option<Selection>>,
}

impl Dialog {
  fn visible(&self, element: &Element) -> bool {
    let model = &self.model;
    let settings = model.selection().is_some();
    match element.view {
      View::Both => true,
      View::Settings => settings,
      View::Sources if settings => false,
      View::Sources => match element.id {
        PREV | NEXT => model.pages() > 1,
        PAGE => model.pages() != 1,
        id => model
          .slot(id)
          .is_none_or(|i| model.visible().nth(i).is_some()),
      },
    }
  }

  fn enabled(&self, id: u16) -> bool {
    let model = &self.model;
    let p = model.prefs.get();
    match id {
      SHARE => model.selection().is_some(),
      FILTER_DISCORD => p.sound && !p.application_only,
      APPLICATION => model.windows.get() && p.sound,
      PREV => model.page.get() > 0,
      NEXT => model.page.get() + 1 < model.pages(),
      _ => true,
    }
  }

  fn label(&self, element: &Element) -> String {
    let model = &self.model;
    match element.id {
      PAGE if model.pages() == 0 => empty_label(model.windows.get()).into(),
      PAGE => format!("{} / {}", model.page.get() + 1, model.pages()),
      CHANGE => model
        .selection()
        .map(|(i, _)| {
          format!(
            "{} · {} · {}",
            element.title, model.rows[i].title, model.rows[i].detail
          )
        })
        .unwrap_or_default(),
      id => model
        .slot(id)
        .and_then(|i| model.visible().nth(i))
        .map(|(_, row)| format!("{} · {}", row.title, row.detail))
        .unwrap_or_else(|| element.title.into()),
    }
  }

  // Reuse a single modal dialog. Update only its own child controls and
  // keep their native accessible names in sync with the private grid.
  fn refresh(&self, dlg: HWND, layout_changed: bool) -> bool {
    for element in &self.layout.elements {
      // SAFETY: HWNDs belong to this dialog. No source handles reach the UI.
      unsafe {
        let Ok(child) = GetDlgItem(Some(dlg), element.id.into()) else {
          return false;
        };
        let visible = self.visible(element);
        if layout_changed && !visible {
          let _ = ShowWindow(child, SW_HIDE);
        }
        if !visible {
          continue;
        }
        if layout_changed && matches!(element.role, Role::Source | Role::Current | Role::Page) {
          let label: Vec<_> = self.label(element).encode_utf16().chain([0]).collect();
          if SetDlgItemTextW(dlg, element.id.into(), PCWSTR(label.as_ptr())).is_err() {
            return false;
          }
        }
        let _ = EnableWindow(child, self.enabled(element.id));
        if layout_changed && element.view != View::Both {
          let _ = ShowWindow(child, SW_SHOWNA);
        }
        let _ = InvalidateRect(Some(child), None, false);
      }
    }
    if layout_changed {
      // Clear any space left by a partial page or the previous step.
      unsafe {
        let _ = InvalidateRect(Some(dlg), None, true);
      }
    }
    true
  }

  unsafe fn draw(&self, item: &DRAWITEMSTRUCT) {
    let Some(element) = self
      .layout
      .elements
      .iter()
      .find(|e| u32::from(e.id) == item.CtlID)
    else {
      return;
    };
    let model = &self.model;
    let p = model.prefs.get();
    let mut role = element.role;
    let page;
    let (text, detail) = match element.id {
      PAGE => {
        page = self.label(element);
        (page.as_str(), "")
      }
      PREV => ("‹", ""),
      NEXT => ("›", ""),
      CHANGE => {
        let Some((i, _)) = model.selection() else {
          return;
        };
        (model.rows[i].title.as_str(), model.rows[i].detail.as_str())
      }
      id if element.role == Role::Source => {
        let Some((_, row)) = model.slot(id).and_then(|pos| model.visible().nth(pos)) else {
          return;
        };
        if !row.window {
          role = Role::Display;
        }
        (row.title.as_str(), row.detail.as_str())
      }
      id => {
        let detail = match id {
          SOUND if !p.sound => "La vidéo sera partagée sans le son.",
          SOUND if p.application_only => "Cette application et ses sous-processus uniquement.",
          SOUND => SOUND_DETAIL,
          APPLICATION if !model.windows.get() => "Choisis une fenêtre pour isoler le son.",
          APPLICATION if p.application_only => "Peut inclure ses autres onglets et fenêtres.",
          APPLICATION => "Les autres applications peuvent être audibles.",
          FILTER_DISCORD if p.application_only => {
            "Les voix déjà mélangées dans l’application restent audibles."
          }
          FILTER_DISCORD if p.filter_discord => FILTER_DETAIL,
          FILTER_DISCORD => "Les voix peuvent revenir dans le son du partage.",
          _ => "",
        };
        (element.title, detail)
      }
    };
    // SAFETY: WM_DRAWITEM supplies a borrowed DC valid for this callback.
    unsafe {
      self
        .paint
        .draw(item, role, text, detail, model.chosen(element.id));
    }
  }
}
fn empty_label(windows: bool) -> &'static str {
  if windows {
    "Aucune fenêtre disponible. Restaure une fenêtre."
  } else {
    "Aucun écran disponible."
  }
}
unsafe extern "system" fn dialog_proc(dlg: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
  // SAFETY: all messages are for our own modal dialog. WM_INITDIALOG carries
  // a pointer to a Dialog on the calling thread, alive until DialogBox returns.
  // Only immutable references and Cells are used, including during reentry.
  unsafe {
    if msg == WM_NCDESTROY {
      SetWindowLongPtrW(dlg, GWLP_USERDATA, 0);
      return 0;
    }
    if msg == WM_INITDIALOG {
      SetWindowLongPtrW(dlg, GWLP_USERDATA, lp.0);
    }
    let ptr = GetWindowLongPtrW(dlg, GWLP_USERDATA) as *const Dialog;
    if ptr.is_null() {
      return 0;
    }
    let state = &*ptr;
    let end = |code| {
      let _ = KillTimer(Some(dlg), TICK);
      let _ = EndDialog(dlg, code);
    };
    let valid = || Instant::now() < state.expires && active(&state.key);
    match msg {
      WM_INITDIALOG => {
        if !valid() {
          end(IDCANCEL.0 as isize);
        } else if !state.refresh(dlg, true) || SetTimer(Some(dlg), TICK, 250, None) == 0 {
          end(-1);
        }
      }
      WM_ERASEBKGND if wp.0 != 0 => {
        let mut r = Default::default();
        if GetClientRect(dlg, &mut r).is_err() {
          return 0;
        }
        state
          .paint
          .background(HDC(wp.0 as _), r, state.layout.footer, state.layout.height);
      }
      WM_CTLCOLORBTN | WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => {
        return state.paint.control(HDC(wp.0 as _), false);
      }
      WM_DRAWITEM if lp.0 != 0 && wp.0 != 0 => {
        state.draw(&*(lp.0 as *const DRAWITEMSTRUCT));
      }
      WM_TIMER if wp.0 == TICK => {
        if !valid() {
          end(IDCANCEL.0 as isize);
        }
      }
      WM_CLOSE => end(IDCANCEL.0 as isize),
      WM_COMMAND => {
        let id = wp.0 as u16;
        let notification = (wp.0 >> 16) as u16;
        if notification != 0 {
          return 0;
        }
        if matches!(id, CLOSE | CANCEL) || !valid() {
          end(IDCANCEL.0 as isize);
          return 1;
        }
        // Ignore an activation for a hidden, disabled or stale control.
        if !state
          .layout
          .elements
          .iter()
          .any(|e| e.id == id && state.visible(e))
          || !state.enabled(id)
        {
          return 0;
        }
        let model = &state.model;
        let mut layout_changed = true;
        match id {
          SHARE => {
            if let Some(selected) = model.selection() {
              state.result.set(Some(selected));
              end(IDOK.0 as isize);
            }
            return 1;
          }
          BACK | CHANGE => model.selected.set(None),
          SCREENS | WINDOWS => model.tab(id == WINDOWS),
          PREV | NEXT => model.turn_page(id == NEXT),
          _ if id >= TILE => {
            if let Some(pos) = model.slot(id) {
              model.select(pos);
            }
          }
          _ if matches!(id, SMOOTH | TEXT | SOUND | FILTER_DISCORD | APPLICATION)
            || resolution(id).is_some()
            || rate(id).is_some() =>
          {
            model.change(id);
            layout_changed = false;
          }
          _ => return 0,
        }
        if !state.refresh(dlg, layout_changed) {
          end(-1);
        }
      }
      _ => return 0,
    }
  }
  1
}

fn show(owner: HWND, key: String, rows: Vec<Row>, defaults: Choice) -> Reply<Selection> {
  if !active(&key) {
    return Err("cancelled");
  }
  let state = Dialog {
    key,
    model: Model::new(rows, defaults),
    layout: layout(defaults.sound),
    paint: Paint::new(defaults.light).ok_or("options")?,
    expires: Instant::now() + LIMIT,
    result: Cell::new(None),
  };
  let data = template(&state.layout);
  // SAFETY: called on the owner's UI thread. The aligned template and
  // dialog state outlive every callback. No Tauri or WebView callback is
  // awaited inside the modal loop, even when the owner cancels the request.
  let result = unsafe {
    DialogBoxIndirectParamW(
      None,
      data.as_ptr().cast(),
      Some(owner),
      Some(dialog_proc),
      LPARAM(std::ptr::from_ref(&state) as isize),
    )
  };
  if result == IDOK.0 as isize {
    state.result.get().ok_or("options")
  } else if result == IDCANCEL.0 as isize {
    Err("cancelled")
  } else {
    let code = ::windows::core::Error::from_thread().code();
    crate::log!("RustCord share panel 0x{:08X}", code.0);
    Err("options")
  }
}

pub(super) fn choose(
  window: &Main,
  id: &str,
  sources: &[Source],
  defaults: Choice,
) -> Reply<Selection> {
  authorize(window)?;
  let (tx, rx) = mpsc::channel();
  let key = id.to_owned();
  let owner = window.clone();
  let rows = sources.iter().map(Source::describe).collect::<Vec<_>>();
  window
    .run_on_main_thread(move || {
      let result = authorize(&owner).and_then(|_| {
        let hwnd = owner.hwnd().map_err(|_| "window")?;
        show(HWND(hwnd.0), key, rows, defaults)
      });
      let _ = tx.send(result);
    })
    .map_err(|_| "window")?;
  // Only the capture worker waits. A lost dispatch cannot keep the slot
  // forever. A tardy callback also checks the session key before opening.
  rx.recv_timeout(LIMIT + Duration::from_secs(10))
    .map_err(|_| "options")?
}

#[cfg(test)]
mod tests {
  use super::*;
  use ::windows::Win32::{Foundation::RECT, UI::Controls::ODS_DISABLED};
  fn rows() -> Vec<Row> {
    vec![
      Row {
        window: false,
        title: "Écran 1".into(),
        detail: "Principal · 3840 × 2160".into(),
      },
      Row {
        window: true,
        title: "Studio de création".into(),
        detail: "Fenêtre · 1600 × 900".into(),
      },
      Row {
        window: false,
        title: "Écran 2".into(),
        detail: "1920 × 1080".into(),
      },
      Row {
        window: true,
        title: "Lecteur vidéo".into(),
        detail: "Fenêtre · 1280 × 720".into(),
      },
    ]
  }
  const DEFAULTS: Choice = Choice {
    resolution: 1080,
    fps: 60,
    sound: true,
    filter_discord: true,
    application_only: false,
    light: false,
    desktop: false,
    shared: true,
  };

  #[test]
  fn consent_is_invalidated_by_tab_changes_and_keeps_source_identity() {
    let m = Model::new(rows(), DEFAULTS);
    assert!(m.selection().is_none());
    assert!(m.chosen(WINDOWS));
    m.tab(false);
    m.select(1);
    assert_eq!(m.selection().unwrap().0, 2);
    m.tab(true);
    assert!(m.selection().is_none());
    m.select(0);
    m.change(QUALITY + 5);
    m.change(SPEED + 3);
    m.change(SOUND);
    let (index, choice) = m.selection().unwrap();
    assert_eq!(
      (index, choice.resolution, choice.fps, choice.sound),
      (1, 0, 120, false)
    );
    m.select(usize::MAX);
    assert!(m.selection().is_none());
    let m = Model::new(
      rows(),
      Choice {
        sound: false,
        ..DEFAULTS
      },
    );
    m.change(SOUND);
    assert!(!m.prefs.get().sound);
  }

  #[test]
  fn application_scope_is_private_and_never_reuses_pc_consent() {
    let model = Model::new(rows(), DEFAULTS);
    model.tab(false);
    model.change(APPLICATION);
    assert!(!model.chosen(APPLICATION));
    model.tab(true);
    model.select(0);
    assert!(model.chosen(APPLICATION));
    model.change(FILTER_DISCORD);
    assert!(model.chosen(FILTER_DISCORD));
    model.change(APPLICATION);
    assert!(!model.chosen(APPLICATION));
    model.select(1);
    let choice = model.selection().unwrap().1;
    assert!(choice.application_only && choice.filter_discord);
    assert!(
      serde_json::to_value(choice)
        .unwrap()
        .get("application_only")
        .is_none()
    );
    model.tab(false);
    assert!(!model.chosen(APPLICATION));
  }

  #[test]
  fn voice_filter_starts_enabled_and_cannot_turn_sound_on() {
    let m = Model::new(rows(), DEFAULTS);
    m.tab(false);
    m.select(0);
    assert!(m.chosen(FILTER_DISCORD));
    m.change(SOUND);
    m.change(FILTER_DISCORD);
    assert!(!m.chosen(FILTER_DISCORD));
    assert!(!m.selection().unwrap().1.sound);
    m.change(SOUND);
    assert!(m.chosen(FILTER_DISCORD));
    m.change(FILTER_DISCORD);
    assert!(!m.selection().unwrap().1.filter_discord);
    assert!(m.selection().unwrap().1.sound);
    let fresh = Model::new(rows(), DEFAULTS);
    assert!(fresh.chosen(FILTER_DISCORD));
  }

  #[test]
  fn native_template_is_aligned_complete_and_in_bounds() {
    for sound in [true, false] {
      let l = layout(sound);
      assert_eq!(l.elements.iter().any(|e| e.id == SOUND), sound);
      assert_eq!(l.elements.iter().any(|e| e.id == FILTER_DISCORD), sound);
      let bytes: Vec<u16> = template(&l)
        .into_iter()
        .flat_map(|w| [w as u16, (w >> 16) as u16])
        .collect();
      assert_eq!(bytes[4] as usize, l.elements.len());
      let mut i = 11;
      while bytes[i] != 0 {
        i += 1;
      }
      i += 2;
      while bytes[i] != 0 {
        i += 1;
      }
      i += 1;
      for (pos, e) in l.elements.iter().enumerate() {
        i += i % 2;
        assert_eq!(&bytes[i + 4..i + 8], e.rect.as_slice());
        assert_eq!(bytes[i + 8], e.id);
        assert_eq!(bytes[i + 9], 0xffff);
        i += 11;
        while bytes[i] != 0 {
          i += 1;
        }
        assert_eq!(bytes[i + 1], 0);
        i += 2;
        let [x, y, w, h] = e.rect;
        assert!(x + w <= l.width && y + h <= l.height);
        for prev in &l.elements[..pos] {
          assert_ne!(prev.id, e.id);
          if e.view != prev.view && e.view != View::Both && prev.view != View::Both {
            continue;
          }
          let [a, b, c, d] = prev.rect;
          assert!(x + w <= a || a + c <= x || y + h <= b || b + d <= y);
        }
      }
      assert!(i == bytes.len() || i + 1 == bytes.len());
    }
  }

  #[test]
  fn pages_are_bounded_and_do_not_select_or_replace_a_source() {
    let model = Model::new((0..5).flat_map(|_| rows()).collect(), DEFAULTS);
    assert_eq!(model.pages(), 3);
    model.turn_page(false);
    assert_eq!(model.page.get(), 0);
    for _ in 0..4 {
      model.turn_page(true);
    }
    assert_eq!(model.page.get(), 2);
    assert!(model.selection().is_none());
    assert_eq!(model.slot(TILE - 1), None);
    assert_eq!(model.slot(TILE + PAGE_SIZE), None);
    model.select(model.slot(TILE + 2).unwrap());
    assert!(model.selection().is_none());
    model.select(model.slot(TILE + 1).unwrap());
    assert_eq!(model.selection().unwrap().0, 19);
    model.turn_page(false);
    assert_eq!(model.page.get(), 2);
    model.tab(false);
    assert_eq!(model.page.get(), 0);
    assert!(model.selection().is_none());
  }

  #[test]
  fn presets_only_change_video_and_leave_every_segment_selectable() {
    let model = Model::new(rows(), DEFAULTS);
    model.select(1);
    let (index, initial) = model.selection().unwrap();
    model.change(SMOOTH);
    assert!(model.chosen(SMOOTH) && model.chosen(QUALITY + 1) && model.chosen(SPEED + 2));
    model.change(TEXT);
    assert!(model.chosen(TEXT) && model.chosen(QUALITY + 2) && model.chosen(SPEED + 1));
    for (i, (res, _)) in RESOLUTIONS.iter().enumerate() {
      model.change(QUALITY + i as u16);
      for (j, (fps, _)) in RATES.iter().enumerate() {
        model.change(SPEED + j as u16);
        let (id, p) = model.selection().unwrap();
        assert_eq!((id, p.resolution, p.fps), (index, *res, *fps));
        assert_eq!(
          (p.sound, p.application_only, p.filter_discord),
          (
            initial.sound,
            initial.application_only,
            initial.filter_discord
          )
        );
      }
    }
  }

  fn sample(light: bool, windows: bool, settings: bool) -> Dialog {
    let model = Model::new(rows(), Choice { light, ..DEFAULTS });
    model.tab(windows);
    if settings {
      model.select(0);
    }
    Dialog {
      key: "fake".into(),
      model,
      layout: layout(true),
      paint: Paint::new(light).unwrap(),
      expires: Instant::now() + LIMIT,
      result: Cell::new(None),
    }
  }

  #[test]
  fn only_the_confirmed_source_can_be_shared_and_back_revokes_consent() {
    let dialog = sample(false, true, false);
    let shown = |id| {
      dialog
        .layout
        .elements
        .iter()
        .any(|e| e.id == id && dialog.visible(e))
    };
    assert!(shown(TILE) && !shown(TILE + 2));
    assert!(shown(CANCEL) && !shown(BACK) && !dialog.enabled(SHARE));
    dialog.model.select(0);
    assert!(shown(BACK) && !shown(CANCEL) && !shown(TILE));
    assert!(dialog.enabled(SHARE) && dialog.enabled(APPLICATION));
    dialog.model.change(APPLICATION);
    dialog.model.change(FILTER_DISCORD);
    dialog.model.selected.set(None);
    assert!(!dialog.enabled(SHARE));
    dialog.model.select(1);
    assert!(dialog.model.chosen(APPLICATION) && dialog.model.chosen(FILTER_DISCORD));
    assert!(!dialog.enabled(FILTER_DISCORD));
  }

  #[test]
  fn render_native_controls_only_in_memory() {
    for light in [false, true] {
      for (windows, settings) in [(true, false), (false, false), (light, true)] {
        let mut state = sample(light, windows, settings);
        if windows && !settings {
          for (title, size) in [
            ("Montage vidéo", "1920 × 1080"),
            ("Navigateur", "1280 × 800"),
          ] {
            state.model.rows.push(Row {
              window: true,
              title: title.into(),
              detail: format!("Fenêtre · {size}"),
            });
          }
        }
        let x = |x: u16| i32::from(x) * 7 / 4;
        let y = |y: u16| i32::from(y) * 15 / 8;
        let width = x(state.layout.width);
        let height = y(state.layout.height);
        let theme = if light { "clair" } else { "sombre" };
        let name = if settings {
          theme.into()
        } else if windows {
          format!("applications-{theme}")
        } else {
          format!("ecrans-{theme}")
        };
        crate::screen::preview::render(&name, width, height, |dc| {
          // SAFETY: this is a memory-only DC. No window handle or live
          // display, source enumeration or capture session is involved.
          unsafe {
            state.paint.background(
              dc,
              RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
              },
              state.layout.footer,
              state.layout.height,
            );
            for e in state.layout.elements.iter().filter(|e| state.visible(e)) {
              let [a, b, w, h] = e.rect;
              let mut item = DRAWITEMSTRUCT {
                hDC: dc,
                CtlID: e.id as u32,
                rcItem: RECT {
                  left: x(a),
                  top: y(b),
                  right: x(a + w),
                  bottom: y(b + h),
                },
                ..Default::default()
              };
              if !state.enabled(e.id) {
                item.itemState = ODS_DISABLED;
              }
              state.draw(&item);
            }
          }
        });
      }
    }
  }
}
