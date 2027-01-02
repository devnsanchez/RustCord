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
  Display,
  Current,
  Arrow,
  Page,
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
  inactive: COLORREF,
  selected: COLORREF,
  ink: COLORREF,
  muted: COLORREF,
  inverse: COLORREF,
}

impl Palette {
  // Discord's sharing surfaces are independent of the RustApps window chrome.
  fn new(light: bool) -> Self {
    if light {
      Self {
        frame: rgb(0xf2f3f5),
        panel: rgb(0xffffff),
        surface: rgb(0xebedef),
        raised: rgb(0xe3e5e8),
        line: rgb(0xd9dbdf),
        accent: rgb(0x5865f2),
        inactive: rgb(0xcacdf9),
        selected: rgb(0x4752c4),
        ink: rgb(0x060607),
        muted: rgb(0x4e5058),
        inverse: rgb(0xffffff),
      }
    } else {
      Self {
        frame: rgb(0x2b2d31),
        panel: rgb(0x313338),
        surface: rgb(0x1e1f22),
        raised: rgb(0x404249),
        line: rgb(0x3f4147),
        accent: rgb(0x5865f2),
        inactive: rgb(0x39417f),
        selected: rgb(0x4752c4),
        ink: rgb(0xf2f3f5),
        muted: rgb(0xb5bac1),
        inverse: rgb(0xffffff),
      }
    }
  }
}

pub(super) struct Paint {
  colors: Palette,
  panel: HBRUSH,
  footer: HBRUSH,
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
      let _ = DeleteObject(self.footer.into());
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
    // SAFETY: both brushes are private GDI resources owned by this painter.
    let footer = unsafe { CreateSolidBrush(colors.frame) };
    if footer.is_invalid() {
      unsafe {
        let _ = DeleteObject(panel.into());
      }
      return None;
    }
    Some(Self {
      colors,
      panel,
      footer,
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
  /// Use only with a borrowed WM_ERASEBKGND DC or a private memory bitmap.
  pub(super) unsafe fn background(&self, dc: HDC, area: RECT, footer: u16, height: u16) {
    let edge = area.top + (area.bottom - area.top) * i32::from(footer) / i32::from(height);
    unsafe {
      FillRect(
        dc,
        &RECT {
          bottom: edge,
          ..area
        },
        self.panel,
      );
      FillRect(dc, &RECT { top: edge, ..area }, self.footer);
    }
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
      Role::Source | Role::Display => 69,
      Role::Hint => 14,
      Role::Page | Role::Arrow | Role::Segment => 18,
      Role::Sound => 21,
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
      let brush = if matches!(role, Role::Cancel | Role::Share) {
        self.footer
      } else {
        self.panel
      };
      FillRect(dc, &r, brush);
      SetBkMode(dc, TRANSPARENT);
      SelectObject(dc, GetStockObject(DC_BRUSH));
      SelectObject(dc, GetStockObject(DC_PEN));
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
    let one = px(1);
    let mid = r.top + (r.bottom - r.top) / 2;
    match role {
      Role::Title => self.text(r, text, 24, true, ink, true),
      Role::Label => self.text(r, &text.to_uppercase(), 13, true, c.muted, false),
      Role::Hint => self.text(r, text, 16, false, c.muted, true),
      Role::Page => self.text(r, text, 14, false, c.muted, true),
      Role::Arrow => {
        if hot {
          self.round(r, px(4), c.raised);
        }
        self.text(
          r,
          text,
          24,
          false,
          if disabled { c.line } else { ink },
          true,
        );
      }
      Role::Tab => {
        self.round(
          RECT {
            top: r.bottom - if active { px(3) } else { one },
            ..r
          },
          one,
          if active { c.accent } else { c.line },
        );
        self.text(
          inset(r, px(2), 0),
          text,
          16,
          true,
          if active || hot { ink } else { c.muted },
          true,
        );
      }
      Role::Source | Role::Display => {
        let title = RECT {
          top: r.bottom - px(25),
          ..r
        };
        let tile = RECT {
          bottom: title.top - px(3),
          ..r
        };
        self.round(tile, px(5), if hot { c.accent } else { c.surface });
        self.round(
          inset(tile, px(2), px(2)),
          px(4),
          if hot { c.raised } else { c.surface },
        );
        let center = (r.left + r.right) / 2;
        let icon = RECT {
          left: center - px(56),
          right: center + px(56),
          top: tile.top + px(12),
          bottom: tile.bottom - px(32),
        };
        if role == Role::Display {
          self.round(icon, px(4), c.muted);
          let display = inset(icon, px(3), px(3));
          self.round(display, px(2), c.selected);
          self.text(
            display,
            text.split_whitespace().last().unwrap_or(""),
            23,
            true,
            c.inverse,
            true,
          );
          self.round(
            RECT {
              left: center - px(4),
              right: center + px(4),
              top: icon.bottom,
              bottom: icon.bottom + px(6),
            },
            one,
            c.muted,
          );
          self.round(
            RECT {
              left: center - px(15),
              right: center + px(15),
              top: icon.bottom + px(6),
              bottom: icon.bottom + px(9),
            },
            one,
            c.muted,
          );
        } else {
          // A local application glyph avoids reading source pixels. The
          // title and dimensions below it identify the exact window.
          let initial = text.chars().find(|c| c.is_alphanumeric()).unwrap_or('•');
          let tints = [0x4752c4, 0x206b59, 0x89529e, 0xa44258, 0x2165a8];
          let tint = rgb(tints[initial as usize % tints.len()]);
          self.round(icon, px(4), tint);
          self.round(
            RECT {
              top: icon.top + px(11),
              ..icon
            },
            px(2),
            c.frame,
          );
          for i in 0..3 {
            let left = icon.left + px(5 + i * 6);
            self.round(
              RECT {
                left,
                right: left + px(3),
                top: icon.top + px(4),
                bottom: icon.top + px(7),
              },
              px(2),
              c.inverse,
            );
          }
          self.text(
            RECT {
              top: icon.top + px(11),
              ..icon
            },
            &initial.to_uppercase().to_string(),
            23,
            true,
            ink,
            true,
          );
        }
        self.text(
          RECT {
            top: tile.bottom - px(20),
            ..tile
          },
          detail,
          13,
          false,
          c.muted,
          true,
        );
        self.text(title, text, 15, true, ink, true);
      }
      Role::Current => {
        self.round(r, px(4), if hot { c.raised } else { c.surface });
        let button = RECT {
          left: r.right - px(85),
          ..r
        };
        self.text(
          button,
          "Modifier",
          14,
          true,
          if hot { ink } else { c.muted },
          true,
        );
        let lines = RECT {
          left: r.left + px(12),
          right: button.left,
          ..r
        };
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
          RECT { top: mid, ..lines },
          detail,
          12,
          false,
          c.muted,
          false,
        );
      }
      Role::Sound => {
        let size = px(21);
        let box_rect = RECT {
          right: r.left + size,
          top: mid - size / 2,
          bottom: mid - size / 2 + size,
          ..r
        };
        self.round(
          box_rect,
          px(4),
          if active {
            c.accent
          } else if disabled {
            c.line
          } else {
            c.muted
          },
        );
        if !active {
          self.round(inset(box_rect, one, one), px(3), c.panel);
        }
        if selected {
          self.text(
            box_rect,
            "✓",
            16,
            true,
            if active { c.inverse } else { c.muted },
            true,
          );
        }
        let lines = RECT {
          left: box_rect.right + px(10),
          ..r
        };
        self.text(
          RECT {
            bottom: mid + one,
            ..lines
          },
          text,
          15,
          false,
          ink,
          false,
        );
        self.text(
          RECT { top: mid, ..lines },
          detail,
          12,
          false,
          c.muted,
          false,
        );
      }
      Role::Segment => {
        self.round(r, px(2), if active { c.accent } else { c.line });
        if !active {
          self.round(
            inset(r, one, one),
            one,
            if hot { c.raised } else { c.surface },
          );
        }
        self.text(
          inset(r, px(1), 0),
          text,
          15,
          true,
          if active { c.inverse } else { ink },
          true,
        );
      }
      Role::Share => {
        self.round(
          r,
          px(4),
          if disabled {
            c.inactive
          } else if hot {
            c.selected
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
          self.round(r, px(4), c.raised);
        }
        if role == Role::Close {
          self.text(r, "×", 26, false, if hot { ink } else { c.muted }, true);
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
  fn discord_surfaces_keep_text_legible() {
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
        [0x2b2d31, 0x313338, 0x1e1f22, 0x404249, 0x3f4147, 0x5865f2],
      ),
      (
        true,
        [0xf2f3f5, 0xffffff, 0xebedef, 0xe3e5e8, 0xd9dbdf, 0x5865f2],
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
        (c.inverse, c.selected),
        (c.inverse, c.accent),
        (c.muted, c.inactive),
        (c.muted, c.line),
      ] {
        let (x, y) = (luminance(text), luminance(bg));
        assert!((x.max(y) + 0.05) / (x.min(y) + 0.05) >= 4.5);
      }
    }
  }
}
