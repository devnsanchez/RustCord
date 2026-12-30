//! RustCord's private, owner-drawn Windows dialog. Uses the same UI thread
//! and owner as the original working quality dialog. No secondary browser,
//! page navigation, synthetic input or IPC for the source list or consent.
use super::{
  Choice, Main, Reply, active, authorize,
  paint::{Paint, Role},
  sources::{Row, Source},
};
use ::windows::Win32::{
  Foundation::{HWND, LPARAM, WPARAM},
  Graphics::Gdi::{HDC, InvalidateRect},
  UI::{
    Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_LISTBOX},
    Input::KeyboardAndMouse::EnableWindow,
    WindowsAndMessaging::{
      BS_OWNERDRAW, DS_CENTER, DS_SETFONT, DialogBoxIndirectParamW, EndDialog, GWLP_USERDATA,
      GetClientRect, GetDlgItem, GetWindowLongPtrW, IDCANCEL, IDOK, KillTimer, LB_ADDSTRING,
      LB_GETCURSEL, LB_RESETCONTENT, LB_SETITEMHEIGHT, LBN_SELCHANGE, LBS_HASSTRINGS,
      LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LBS_OWNERDRAWFIXED, SendDlgItemMessageW, SetTimer,
      SetWindowLongPtrW, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLORLISTBOX,
      WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_INITDIALOG, WM_MEASUREITEM, WM_NCDESTROY, WM_TIMER,
      WS_CHILD, WS_DISABLED, WS_POPUP, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    },
  },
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
const LIST: u16 = 13;
const SOUND: u16 = 14;
const FILTER_DISCORD: u16 = 15;
const APPLICATION: u16 = 16;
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
const SOUND_DETAIL: &str = "Le son des applications, même si tu partages une fenêtre.";
const FILTER_DETAIL: &str = "Ignore aussi le son que RustMeeter renvoie au casque.";

struct Element {
  role: Role,
  id: u16,
  title: &'static str,
  rect: [u16; 4],
}
struct Layout {
  width: u16,
  height: u16,
  elements: Vec<Element>,
}

fn layout(sound: bool) -> Layout {
  let mut elements = Vec::new();
  let mut add = |role, id, title, rect| {
    elements.push(Element {
      role,
      id,
      title,
      rect,
    })
  };
  add(Role::Title, 20, "Partager ton écran", [12, 9, 270, 16]);
  add(Role::Close, CLOSE, "Fermer", [286, 7, 22, 20]);
  add(Role::Tab, SCREENS, "Écrans", [12, 31, 146, 20]);
  add(Role::Tab, WINDOWS, "Applications", [162, 31, 146, 20]);
  add(Role::Source, LIST, "Source à partager", [12, 55, 296, 84]);
  add(Role::Label, 21, "Résolution", [12, 146, 296, 11]);
  for (i, (_, text)) in RESOLUTIONS.iter().enumerate() {
    add(
      Role::Segment,
      QUALITY + i as u16,
      text,
      [12 + i as u16 * 50, 159, 46, 20],
    );
  }
  add(
    Role::Label,
    22,
    "Images par seconde (IPS)",
    [12, 185, 296, 11],
  );
  for (i, (_, text)) in RATES.iter().enumerate() {
    add(
      Role::Segment,
      SPEED + i as u16,
      text,
      [12 + i as u16 * 75, 198, 71, 20],
    );
  }
  if sound {
    add(Role::Sound, SOUND, "Partager le son", [12, 226, 296, 30]);
    add(
      Role::Sound,
      APPLICATION,
      "Uniquement cette application",
      [12, 256, 296, 30],
    );
    add(
      Role::Sound,
      FILTER_DISCORD,
      "Exclure les voix Discord",
      [12, 286, 296, 30],
    );
  }
  let y = if sound { 324 } else { 228 };
  add(Role::Cancel, CANCEL, "Annuler", [162, y, 66, 20]);
  add(Role::Share, SHARE, "Partager", [234, y, 74, 20]);
  Layout {
    width: 320,
    height: y + 32,
    elements,
  }
}

// Standard Win32 DLGTEMPLATE, followed by DWORD-aligned DLGITEMTEMPLATE
// records. Dialog units follow the owner DPI. The popup has no system chrome.
fn template(layout: &Layout) -> Vec<u32> {
  const BUTTON: u16 = 0x80;
  const STATIC: u16 = 0x82;
  const LISTBOX: u16 = 0x83;
  const SS_OWNERDRAW: u32 = 0x0d;
  let style = WS_POPUP.0 | (DS_SETFONT | DS_CENTER) as u32;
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
      Role::Title | Role::Label | Role::Hint => (STATIC, SS_OWNERDRAW),
      Role::Source => (
        LISTBOX,
        WS_TABSTOP.0
          | WS_VSCROLL.0
          | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS) as u32,
      ),
      _ => (BUTTON, WS_TABSTOP.0 | BS_OWNERDRAW as u32),
    };
    let style =
      WS_CHILD.0 | WS_VISIBLE.0 | flags | if item.id == SHARE { WS_DISABLED.0 } else { 0 };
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
  prefs: Cell<Choice>,
  can_share_sound: bool,
}
impl Model {
  fn new(rows: Vec<Row>, prefs: Choice) -> Self {
    let windows = rows.iter().all(|row| row.window);
    Self {
      rows,
      windows: Cell::new(windows),
      selected: Cell::new(None),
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
    self.prefs.set(Choice {
      application_only: windows && self.can_share_sound,
      filter_discord: true,
      ..self.prefs.get()
    });
  }
  fn select(&self, index: usize) {
    let selected = self.visible().nth(index).map(|(i, _)| i);
    if selected != self.selected.replace(selected) && self.windows.get() && self.can_share_sound {
      self.prefs.set(Choice {
        application_only: true,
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
      SOUND => p.sound,
      APPLICATION => p.sound && p.application_only,
      FILTER_DISCORD => p.sound && p.filter_discord,
      _ => resolution(id) == Some(p.resolution) || rate(id) == Some(p.fps),
    }
  }
  fn change(&self, id: u16) {
    let mut p = self.prefs.get();
    if let Some(res) = resolution(id) {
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
  // All control messages are synchronous and local to this dialog. No
  // mutable borrow is held across SendDlgItemMessage or another callback.
  fn refresh(&self, dlg: HWND) {
    for element in &self.layout.elements {
      // SAFETY: only invalidate our own live controls, never a null HWND.
      unsafe {
        if let Ok(child) = GetDlgItem(Some(dlg), element.id.into()) {
          if element.id == SHARE {
            let _ = EnableWindow(child, self.model.selection().is_some());
          } else if element.id == FILTER_DISCORD {
            let p = self.model.prefs.get();
            let _ = EnableWindow(child, p.sound && !p.application_only);
          } else if element.id == APPLICATION {
            let _ = EnableWindow(
              child,
              self.model.windows.get() && self.model.prefs.get().sound,
            );
          }
          let _ = InvalidateRect(Some(child), None, false);
        }
      }
    }
  }
  fn fill(&self, dlg: HWND) -> bool {
    // SAFETY: the list is non-sorted and owns copies of its strings, so
    // displayed row i corresponds exactly to model.visible().nth(i).
    unsafe {
      let Ok(list) = GetDlgItem(Some(dlg), LIST.into()) else {
        return false;
      };
      let mut rect = Default::default();
      if GetClientRect(list, &mut rect).is_err() {
        return false;
      }
      let send = |msg, arg| SendDlgItemMessageW(dlg, LIST.into(), msg, WPARAM(0), LPARAM(arg)).0;
      send(LB_RESETCONTENT, 0);
      if send(LB_SETITEMHEIGHT, (rect.bottom / 3).clamp(1, 255) as isize) < 0 {
        return false;
      }
      for (pos, (_, row)) in self.model.visible().enumerate() {
        let title: Vec<u16> = format!("{} · {}\0", row.title, row.detail)
          .encode_utf16()
          .collect();
        if send(LB_ADDSTRING, title.as_ptr() as isize) != pos as isize {
          return false;
        }
      }
      if self.model.visible().next().is_none() {
        let text: Vec<u16> = empty_label(self.model.windows.get())
          .encode_utf16()
          .chain([0])
          .collect();
        if send(LB_ADDSTRING, text.as_ptr() as isize) < 0 {
          return false;
        }
      }
    }
    self.refresh(dlg);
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
    // SAFETY: the WM_DRAWITEM device context belongs to Windows and is
    // only used during this callback. All labels are bounded local strings.
    unsafe {
      if element.role == Role::Source {
        let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
        if let Some((_, row)) = self.model.visible().nth(item.itemID as usize) {
          self
            .paint
            .draw(item, Role::Source, &row.title, &row.detail, selected);
        } else if item.itemID == 0 && self.model.visible().next().is_none() {
          self.paint.draw(
            item,
            Role::Hint,
            empty_label(self.model.windows.get()),
            "",
            false,
          );
        } else {
          self.paint.draw(item, Role::Source, "", "", false);
        }
      } else {
        let detail = match element.id {
          SOUND if self.model.prefs.get().application_only => {
            "Cette application et ses sous-processus uniquement."
          }
          SOUND => SOUND_DETAIL,
          APPLICATION if !self.model.windows.get() => {
            "Choisis une fenêtre dans Applications pour isoler le son."
          }
          APPLICATION if self.model.prefs.get().application_only => {
            "Peut inclure ses autres onglets et fenêtres."
          }
          APPLICATION => "Désactivé : le son des autres applications peut être transmis.",
          FILTER_DISCORD if self.model.prefs.get().application_only => {
            "Les voix déjà mélangées dans l’application restent audibles."
          }
          FILTER_DISCORD if self.model.prefs.get().filter_discord => FILTER_DETAIL,
          FILTER_DISCORD => "Les voix peuvent revenir dans le son du partage.",
          _ => "",
        };
        self.paint.draw(
          item,
          element.role,
          element.title,
          detail,
          self.model.chosen(element.id),
        );
      }
    }
  }
}
fn empty_label(windows: bool) -> &'static str {
  if windows {
    "Aucune fenêtre disponible. Restaure une fenêtre et réessaie."
  } else {
    "Aucun écran disponible."
  }
}
unsafe extern "system" fn dialog_proc(dlg: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
  // SAFETY: all messages are for our own modal dialog. WM_INITDIALOG carries
  // a pointer to a Dialog on the calling thread, alive until DialogBox returns.
  // Only immutable references and Cells are used, including during reentry.
  unsafe {
    if msg == WM_MEASUREITEM && wp.0 == usize::from(LIST) && lp.0 != 0 {
      // Sent before WM_INITDIALOG. fill() will set the DPI-scaled height.
      let measure = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
      if measure.CtlType == ODT_LISTBOX {
        measure.itemHeight = 48;
        return 1;
      }
    }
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
        } else if !state.fill(dlg) || SetTimer(Some(dlg), TICK, 250, None) == 0 {
          end(-1);
        }
      }
      WM_CTLCOLORBTN | WM_CTLCOLORDLG | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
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
        match id {
          CLOSE | CANCEL => end(IDCANCEL.0 as isize),
          LIST if u32::from(notification) == LBN_SELCHANGE => {
            let row = SendDlgItemMessageW(dlg, LIST.into(), LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
            state.model.select(row as usize);
            state.refresh(dlg);
          }
          SHARE if notification == 0 => {
            if !valid() {
              end(IDCANCEL.0 as isize);
            } else if let Some(selected) = state.model.selection() {
              state.result.set(Some(selected));
              end(IDOK.0 as isize);
            }
          }
          SCREENS | WINDOWS if notification == 0 => {
            if state.model.windows.get() != (id == WINDOWS) {
              state.model.tab(id == WINDOWS);
              if !state.fill(dlg) {
                end(-1);
              }
            }
          }
          _ if notification == 0
            && (matches!(id, SOUND | FILTER_DISCORD | APPLICATION)
              || resolution(id).is_some()
              || rate(id).is_some()) =>
          {
            state.model.change(id);
            state.refresh(dlg);
          }
          _ => return 0,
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
  use ::windows::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{FillRect, HBRUSH},
    UI::Controls::ODS_DISABLED,
  };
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
          let [a, b, c, d] = prev.rect;
          assert!(x + w <= a || a + c <= x || y + h <= b || b + d <= y);
        }
      }
      assert!(i == bytes.len() || i + 1 == bytes.len());
    }
  }

  #[test]
  fn render_native_controls_only_in_memory() {
    for light in [false, true] {
      let model = Model::new(rows(), Choice { light, ..DEFAULTS });
      model.tab(light);
      if !light {
        model.select(0);
      }
      let state = Dialog {
        key: "fake".into(),
        model,
        layout: layout(true),
        paint: Paint::new(light).unwrap(),
        expires: Instant::now() + LIMIT,
        result: Cell::new(None),
      };
      let x = |x: u16| i32::from(x) * 7 / 4;
      let y = |y: u16| i32::from(y) * 15 / 8;
      let width = x(state.layout.width);
      let height = y(state.layout.height);
      let name = if light { "clair" } else { "sombre" };
      crate::screen::preview::render(name, width, height, |dc| {
        // SAFETY: this is a memory-only DC. No window handle or live
        // display, source enumeration or capture session is involved.
        unsafe {
          let brush = HBRUSH(state.paint.control(dc, false) as _);
          FillRect(
            dc,
            &RECT {
              left: 0,
              top: 0,
              right: width,
              bottom: height,
            },
            brush,
          );
          for e in &state.layout.elements {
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
            if e.id == LIST {
              let line = (y(b + h) - y(b)) / 3;
              for (n, (index, _)) in state.model.visible().enumerate().take(3) {
                item.itemID = n as u32;
                item.rcItem.top = y(b) + (n as i32) * line;
                item.rcItem.bottom = item.rcItem.top + line;
                item.itemState = if state.model.selected.get() == Some(index) {
                  ODS_SELECTED
                } else {
                  Default::default()
                };
                state.draw(&item);
              }
            } else {
              if e.id == SHARE && state.model.selection().is_none() {
                item.itemState = ODS_DISABLED;
              }
              state.draw(&item);
            }
          }
        }
      });
    }
  }
}
