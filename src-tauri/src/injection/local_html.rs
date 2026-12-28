use include_flate::flate;

flate!(static SPLASH: str from "./html/index.html");
flate!(static EXTRA_CSS: str from "./html/extra.css");

#[tauri::command]
pub fn get_index() -> String {
  SPLASH.to_string()
}

#[tauri::command]
pub fn get_extra_css() -> String {
  EXTRA_CSS.to_string()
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
