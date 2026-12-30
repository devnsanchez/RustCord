const SPLASH: &str = include_str!("../../html/index.html");
const EXTRA_CSS: &str = include_str!("../../html/extra.css");

#[tauri::command]
pub fn get_index() -> &'static str {
  SPLASH
}

#[tauri::command]
pub fn get_extra_css() -> &'static str {
  EXTRA_CSS
}

#[cfg(test)]
mod tests {
  #[test]
  fn rustcord_brand_is_embedded_for_discord_origin() {
    // Both resources are injected into a remote webview. A local asset URL
    // would resolve relative to discord.com and leave the logo missing.
    for bundled in [super::get_index(), super::get_extra_css()] {
      assert!(bundled.contains("RustCord"));
      assert!(bundled.contains("data:image/svg+xml"));
    }
  }
}
