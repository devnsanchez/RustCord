use windows::Win32::{
  Foundation::HWND,
  Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
  },
};

fn colors(theme: tauri::Theme) -> [u32; 3] {
  match theme {
    tauri::Theme::Light => [0xf5f5f5, 0xdadada, 0x222222],
    _ => [0x1d1d1d, 0x373737, 0xf5f5f5],
  }
}

pub fn apply(win: &tauri::WebviewWindow<crate::Runtime>) {
  if let Ok(handle) = win.hwnd() {
    apply_theme(HWND(handle.0), win.theme().unwrap_or(tauri::Theme::Dark));
  }
}

pub fn apply_theme(hwnd: HWND, theme: tauri::Theme) {
  let [caption, border, text] = colors(theme);
  for (attribute, color) in [
    (DWMWA_CAPTION_COLOR, caption),
    (DWMWA_BORDER_COLOR, border),
    (DWMWA_TEXT_COLOR, text),
  ] {
    // SAFETY: this is Dorion's own live Tauri window. DWM copies a single
    // COLORREF synchronously. Older Windows versions keep the system frame.
    unsafe {
      let _ = DwmSetWindowAttribute(
        hwnd,
        attribute,
        std::ptr::from_ref(&color).cast(),
        size_of_val(&color) as u32,
      );
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bundled_shell_and_splash_use_the_neutral_palette() {
    let css = crate::injection::local_html::get_extra_css();
    assert!(css.contains("--dorion-frame"));
    assert!(css.contains("--background-base-lowest"));
    assert!(css.contains("--background-surface-high"));
    assert!(css.contains(".theme-light"));
    let splash = crate::injection::local_html::get_index();
    assert!(splash.contains("#141414") && splash.contains("#f5f5f5"));
    assert!(!splash.contains("#2f3136"));
  }

  #[test]
  fn neutral_frame_with_contrasting_title() {
    for theme in [tauri::Theme::Light, tauri::Theme::Dark] {
      let [caption, border, text] = colors(theme);
      for color in [caption, border, text] {
        let [r, g, b, reserved] = color.to_le_bytes();
        assert_eq!((r, g, reserved), (g, b, 0));
      }
      assert!((caption as u8).abs_diff(text as u8) > 180);
    }
  }
}
