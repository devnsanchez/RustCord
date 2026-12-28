//! Owner drawing for the local sharing dialog. All drawing stays in the
//! supplied control DC. No window, screen DC or input handling lives here.
use ::windows::{
  Win32::{
    Foundation::{COLORREF, RECT},
    Graphics::Gdi::{
      CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DC_BRUSH, DC_PEN,
      DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
      DeleteObject, DrawFocusRect, DrawTextW, FW_NORMAL, FW_SEMIBOLD, FillRect, GetStockObject,
      HBRUSH, HDC, HFONT, IntersectClipRect, OUT_DEFAULT_PRECIS, RestoreDC, RoundRect, SaveDC,
      SelectObject, SetBkColor, SetBkMode, SetDCBrushColor, SetDCPenColor, SetTextColor,
      TRANSPARENT,
    },
    UI::Controls::{
      DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_HOTLIGHT, ODS_NOFOCUSRECT, ODS_SELECTED,
    },
  },
  core::w,
};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Role {
  Title,
  Tab,
  Source,
  Segment,
  Sound,
  Cancel,
  Share,
  Close,
  Label,
  Hint,
}

// CSS #RRGGBB to GDI 0x00BBGGRR.
const fn rgb(value: u32) -> COLORREF {
  COLORREF((value >> 16) | (value & 0xff00) | ((value & 0xff) << 16))
}

#[derive(Clone, Copy)]
struct Palette {
  frame: COLORREF,
  panel: COLORREF,
  surface: COLORREF,
  raised: COLORREF,
  line: COLORREF,
  accent: COLORREF,
  selected: COLORREF,
  ink: COLORREF,
  muted: COLORREF,
  inverse: COLORREF,
}

impl Palette {
  // Selected controls mix 12% accent over the panel, as in src/extra.css.
  fn new(light: bool) -> Self {
    if light {
      Self {
        frame: rgb(0xf2f5f8),
        panel: rgb(0xffffff),
        surface: rgb(0xffffff),
        raised: rgb(0xe6ebf0),
        line: rgb(0xd3dae0),
        accent: rgb(0x185a8d),
        selected: rgb(0xe3ebf1),
        ink: rgb(0x18222c),
        muted: rgb(0x505f6f),
        inverse: rgb(0xffffff),
      }
    } else {
      Self {
        frame: rgb(0x111419),
        panel: rgb(0x191d23),
        surface: rgb(0x191d23),
        raised: rgb(0x242a32),
        line: rgb(0x303740),
        accent: rgb(0x92c8f6),
        selected: rgb(0x28323c),
        ink: rgb(0xf2f5f8),
        muted: rgb(0xaab5c2),
        inverse: rgb(0x101b25),
      }
    }
  }
}

pub(super) struct Paint {
  colors: Palette,
  panel: HBRUSH,
  fonts: RefCell<Vec<(i32, bool, HFONT)>>,
}

impl Drop for Paint {
  fn drop(&mut self) {
    // SAFETY: the dialog owns these objects. Each draw restores the DC before
    // returning, so none of our fonts remain selected at teardown.
    unsafe {
      for (_, _, font) in self.fonts.get_mut().drain(..) {
        let _ = DeleteObject(font.into());
      }
      let _ = DeleteObject(self.panel.into());
    }
  }
}

impl Paint {
  pub(super) fn new(light: bool) -> Option<Self> {
    let colors = Palette::new(light);
    // SAFETY: a solid brush is independent of any window or device context.
    let panel = unsafe { CreateSolidBrush(colors.panel) };
    if panel.is_invalid() {
      return None;
    }
    Some(Self {
      colors,
      panel,
      fonts: RefCell::new(Vec::new()),
    })
  }

  fn font(&self, pixels: i32, bold: bool) -> HFONT {
    let mut fonts = self.fonts.borrow_mut();
    if let Some((_, _, font)) = fonts
      .iter()
      .find(|(size, weight, _)| *size == pixels && *weight == bold)
    {
      return *font;
    }
    let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL };
    // SAFETY: the name is a static UTF-16 literal. Negative height specifies
    // the character height, excluding the font's internal leading.
    let font = unsafe {
      CreateFontW(
        -pixels,
        0,
        0,
        0,
        weight.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        0,
        w!("Segoe UI"),
      )
    };
    if !font.is_invalid() {
      fonts.push((pixels, bold, font));
    }
    font
  }

  /// # Safety
  /// `dc` is the borrowed DC from WM_CTLCOLOR*. Keep Paint alive for the dialog.
  pub(super) unsafe fn control(&self, dc: HDC, muted: bool) -> isize {
    let c = self.colors;
    unsafe {
      SetTextColor(dc, if muted { c.muted } else { c.ink });
      SetBkColor(dc, c.panel);
    }
    self.panel.0 as isize
  }

  /// # Safety
  /// The WM_DRAWITEM device context and item must be valid until return.
  pub(super) unsafe fn draw(
    &self,
    item: &DRAWITEMSTRUCT,
    role: Role,
    text: &str,
    detail: &str,
    selected: bool,
  ) {
    let dc = item.hDC;
    let r = item.rcItem;
    let h = r.bottom.saturating_sub(r.top);
    if dc.is_invalid() || h <= 0 || r.right <= r.left {
      return;
    }
    let saved = unsafe { SaveDC(dc) };
    if saved == 0 {
      return;
    }
    let dlu = match role {
      Role::Title => 16,
      Role::Label => 11,
      Role::Source | Role::Hint => 28,
      Role::Sound => 30,
      _ => 20,
    };
    // Eight vertical dialog units equal one line of the dialog font. Use
    // actual control height so the same layout follows font and DPI changes.
    let row = Row {
      paint: self,
      dc,
      saved,
      em: ((h.min(1024) * 8 + dlu / 2) / dlu).clamp(8, 64),
    };
    unsafe {
      IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
      FillRect(dc, &r, self.panel);
      SetBkMode(dc, TRANSPARENT);
      SelectObject(dc, GetStockObject(DC_BRUSH));
      SelectObject(dc, GetStockObject(DC_PEN));
    }
    // Empty list boxes can request focus-only painting with itemID == -1.
    if role == Role::Source && (item.itemID == u32::MAX || text.is_empty()) {
      return;
    }
    row.draw(r, item.itemState.0, role, text, detail, selected);
  }
}

struct Row<'a> {
  paint: &'a Paint,
  dc: HDC,
  saved: i32,
  em: i32,
}

impl Drop for Row<'_> {
  fn drop(&mut self) {
    // SAFETY: scoped to the matching SaveDC in Paint::draw.
    unsafe {
      let _ = RestoreDC(self.dc, self.saved);
    }
  }
}

fn inset(r: RECT, x: i32, y: i32) -> RECT {
  RECT {
    left: r.left + x,
    top: r.top + y,
    right: r.right - x,
    bottom: r.bottom - y,
  }
}

impl Row<'_> {
  fn px(&self, n: i32) -> i32 {
    ((self.em * n + 8) / 16).max(1)
  }

  fn round(&self, r: RECT, radius: i32, color: COLORREF) {
    if r.right <= r.left || r.bottom <= r.top {
      return;
    }
    let diameter = (radius * 2).min(r.right - r.left).min(r.bottom - r.top);
    // SAFETY: the scoped DC has stock DC_BRUSH and DC_PEN selected.
    unsafe {
      SetDCBrushColor(self.dc, color);
      SetDCPenColor(self.dc, color);
      let _ = RoundRect(
        self.dc, r.left, r.top, r.right, r.bottom, diameter, diameter,
      );
    }
  }

  fn text(&self, r: RECT, value: &str, size: i32, bold: bool, color: COLORREF, center: bool) {
    if value.is_empty() || r.right <= r.left || r.bottom <= r.top {
      return;
    }
    let font = self.paint.font(self.px(size), bold);
    let mut line: Vec<u16> = value.encode_utf16().collect();
    let mut bounds = r;
    let align = if center { DT_CENTER } else { DT_LEFT };
    // SAFETY: DrawTextW reads the slice's explicit length. DT_NOPREFIX keeps
    // ampersands in application titles literal. Never request DT_MODIFYSTRING.
    unsafe {
      if !font.is_invalid() {
        SelectObject(self.dc, font.into());
      }
      SetTextColor(self.dc, color);
      DrawTextW(
        self.dc,
        &mut line,
        &mut bounds,
        align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
      );
    }
  }

  fn draw(&self, r: RECT, state: u32, role: Role, text: &str, detail: &str, selected: bool) {
    let c = self.paint.colors;
    let px = |n| self.px(n);
    let disabled = state & ODS_DISABLED.0 != 0;
    let hot = !disabled && state & (ODS_HOTLIGHT.0 | ODS_SELECTED.0) != 0;
    let ink = if disabled { c.muted } else { c.ink };
    let active = selected && !disabled;
    let edge = if active { c.accent } else { c.line };
    let fill = if disabled {
      c.frame
    } else if active {
      c.selected
    } else if hot {
      c.raised
    } else {
      c.surface
    };
    let one = px(1);
    let card = |area| {
      self.round(area, px(8), edge);
      self.round(inset(area, one, one), px(7), fill);
    };
    let mid = r.top + (r.bottom - r.top) / 2;
    match role {
      Role::Title => self.text(r, text, 22, true, ink, false),
      Role::Label => self.text(r, text, 14, true, ink, false),
      Role::Hint => self.text(r, text, 13, false, c.muted, false),
      Role::Tab => {
        let height = if active { px(3) } else { one };
        let bar = RECT {
          top: r.bottom - height,
          ..r
        };
        self.round(bar, one, edge);
        self.text(
          inset(r, px(3), 0),
          text,
          15,
          true,
          if active || hot { ink } else { c.muted },
          true,
        );
      }
      Role::Source | Role::Sound => {
        let source = role == Role::Source;
        let mut lines = inset(r, if source { px(13) } else { px(4) }, px(6));
        if source {
          card(inset(r, one, px(2)));
          let size = px(17);
          let top = mid - size / 2;
          let right = lines.right;
          let radio = RECT {
            left: right - size,
            top,
            right,
            bottom: top + size,
          };
          self.round(radio, size, if active { c.accent } else { c.muted });
          let ring = if active { px(5) } else { px(2) };
          self.round(inset(radio, ring, ring), size, fill);
          lines.right -= size + px(10);
        } else {
          self.round(
            RECT {
              bottom: r.top + one,
              ..r
            },
            one,
            c.line,
          );
          let size = px(24);
          let top = mid - size / 2;
          let right = lines.right;
          let rail = RECT {
            left: right - px(43),
            top,
            right,
            bottom: top + size,
          };
          self.round(
            rail,
            size,
            if active {
              c.accent
            } else if disabled {
              c.line
            } else {
              rgb(0x737373)
            },
          );
          let mut knob = inset(rail, px(3), px(3));
          let diameter = knob.bottom - knob.top;
          if selected {
            knob.left = knob.right - diameter;
          } else {
            knob.right = knob.left + diameter;
          }
          self.round(knob, size, if active { c.inverse } else { rgb(0xffffff) });
          lines.right = rail.left - px(12);
        }
        if detail.is_empty() {
          self.text(lines, text, 15, true, ink, false);
        } else {
          self.text(
            RECT {
              bottom: mid + one,
              ..lines
            },
            text,
            15,
            true,
            ink,
            false,
          );
          self.text(
            RECT {
              top: mid + one,
              ..lines
            },
            detail,
            13,
            false,
            c.muted,
            false,
          );
        }
      }
      Role::Segment => {
        card(r);
        self.text(
          inset(r, px(3), 0),
          text,
          14,
          true,
          if active || hot { ink } else { c.muted },
          true,
        );
      }
      Role::Share => {
        self.round(
          r,
          px(8),
          if disabled {
            c.line
          } else if hot {
            c.ink
          } else {
            c.accent
          },
        );
        self.text(
          r,
          text,
          15,
          true,
          if disabled { c.muted } else { c.inverse },
          true,
        );
      }
      Role::Cancel | Role::Close => {
        if hot {
          self.round(r, px(8), c.raised);
        }
        if role == Role::Close {
          self.text(r, "×", 24, false, if hot { ink } else { c.muted }, true);
        } else {
          self.text(r, text, 15, true, ink, true);
        }
      }
    }
    if !disabled && state & ODS_FOCUS.0 != 0 && state & ODS_NOFOCUSRECT.0 == 0 {
      // SAFETY: the focus cue is clipped to the item by Paint::draw.
      unsafe {
        let _ = DrawFocusRect(self.dc, &inset(r, px(3), px(4)));
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn palette_matches_rustcord_and_keeps_text_legible() {
    fn luminance(c: COLORREF) -> f64 {
      let channel = |shift: u32| {
        let v = f64::from((c.0 >> shift) & 255) / 255.0;
        if v <= 0.04045 {
          v / 12.92
        } else {
          ((v + 0.055) / 1.055).powf(2.4)
        }
      };
      0.2126 * channel(0) + 0.7152 * channel(8) + 0.0722 * channel(16)
    }
    assert_eq!(rgb(0x123456).0, 0x563412);
    for (light, expected) in [
      (
        false,
        [0x111419, 0x191d23, 0x191d23, 0x242a32, 0x303740, 0x92c8f6],
      ),
      (
        true,
        [0xf2f5f8, 0xffffff, 0xffffff, 0xe6ebf0, 0xd3dae0, 0x185a8d],
      ),
    ] {
      let c = Palette::new(light);
      assert_eq!(
        [c.frame, c.panel, c.surface, c.raised, c.line, c.accent],
        expected.map(rgb)
      );
      for (text, bg) in [
        (c.ink, c.panel),
        (c.muted, c.surface),
        (c.muted, c.raised),
        (c.muted, c.selected),
        (c.inverse, c.accent),
        (c.muted, c.line),
      ] {
        let (x, y) = (luminance(text), luminance(bg));
        assert!((x.max(y) + 0.05) / (x.min(y) + 0.05) >= 4.5);
      }
    }
  }
}
