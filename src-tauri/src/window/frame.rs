use windows::Win32::{
  Foundation::HWND,
  Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
  },
};

fn colors(theme: tauri::Theme) -> [u32; 3] {
  let rgb: [u32; 3] = match theme {
    tauri::Theme::Light => [0xf2f5f8, 0xd3dae0, 0x18222c],
    _ => [0x111419, 0x303740, 0xf2f5f8],
  };
  // DWM stores COLORREF as 0x00BBGGRR.
  rgb.map(|value| value.swap_bytes() >> 8)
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
  fn bundled_shell_and_splash_use_the_suite_palette() {
    let css = crate::injection::local_html::get_extra_css();
    assert!(css.contains("--dorion-frame"));
    assert!(css.contains("--background-base-lowest"));
    assert!(css.contains("--background-surface-high"));
    assert!(css.contains(".theme-light"));
    let splash = crate::injection::local_html::get_index();
    for color in ["#111419", "#f2f5f8", "#18222c"] {
      assert!(splash.contains(color));
      assert!(css.contains(color));
    }
    assert!(css.contains("#92c8f6") && css.contains("#185a8d"));
    assert!(!splash.contains("#2f3136"));
  }

  #[test]
  fn titlebar_matches_the_shell_in_windows_colorref_order() {
    assert_eq!(colors(tauri::Theme::Dark), [0x191411, 0x403730, 0xf8f5f2]);
    assert_eq!(colors(tauri::Theme::Light), [0xf8f5f2, 0xe0dad3, 0x2c2218]);
  }
}
