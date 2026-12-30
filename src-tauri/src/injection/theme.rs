use std::{fs, io::Read};

use crate::{
  config::with_config,
  util::http::blocking_client,
  util::paths::{get_theme_dir, is_plain_name},
};

#[tauri::command]
pub fn get_themes(localize: Option<bool>) -> Result<String, String> {
  let enabled = get_enabled_themes()?;
  read_themes(&enabled, localize)
}

pub(super) fn read_themes(enabled: &[String], localize: Option<bool>) -> Result<String, String> {
  if !enabled.iter().any(|name| name.ends_with(".css")) {
    return Ok(String::new());
  }
  let themes = get_theme_dir();
  let mut all_contents = String::new();

  for entry in fs::read_dir(themes).map_err(|e| format!("Error reading theme directory: {e}"))? {
    let entry = entry.map_err(|e| format!("Error reading theme directory: {e}"))?;
    let file_name = entry
      .file_name()
      .to_str()
      .map(|name| name.to_string())
      .filter(|name| name != "cache" && name != ".ds_store")
      .unwrap_or_default();

    if file_name.ends_with(".css")
      && enabled.contains(&file_name)
      && let Ok(mut file) = fs::File::open(entry.path())
    {
      // Append directly, keeping the previous all-or-nothing behavior per file.
      let start = all_contents.len();
      if file.read_to_string(&mut all_contents).is_err() {
        all_contents.truncate(start);
      }
    }
  }

  #[cfg(target_os = "windows")]
  if localize.unwrap_or(false) {
    return Ok(crate::processors::css_preprocess::order_imports(
      all_contents,
    ));
  }
  #[cfg(not(target_os = "windows"))]
  let _ = localize;
  Ok(all_contents)
}

#[tauri::command]
pub fn get_theme_names() -> Result<Vec<String>, String> {
  let themes_dir = get_theme_dir();
  let theme_folders =
    fs::read_dir(themes_dir).map_err(|e| format!("Error reading theme directory: {e}"))?;
  let names = theme_folders
    .filter_map(|entry| {
      entry.ok().and_then(|file| {
        file
          .file_name()
          .to_str()
          .map(|name| name.to_string())
          .filter(|name| {
            let lowercase = name.to_lowercase();
            lowercase != "cache" && lowercase != ".ds_store"
          })
      })
    })
    .map(|folder_name| format!("{folder_name:?}"))
    .collect();

  Ok(names)
}

#[tauri::command]
pub fn get_enabled_themes() -> Result<Vec<String>, String> {
  Ok(with_config(|c| c.themes.clone().unwrap_or_default()))
}

#[tauri::command]
pub fn theme_from_link(link: String, filename: Option<String>) -> String {
  let theme_name = filename
    .unwrap_or(link.split('/').next_back().unwrap_or("unnamed").to_string())
    .split('.')
    .next()
    .unwrap_or("unnamed")
    .to_string();

  let mut filename = theme_name.clone();

  if theme_name.is_empty() || !is_plain_name(&theme_name) {
    return String::new();
  }

  if !filename.ends_with(".css") {
    filename.push_str(".css");
  }

  let resp = blocking_client().get(&link).send();

  if resp.is_err() {
    return String::new();
  }

  let theme = resp.unwrap().text().unwrap_or_default();

  let path = get_theme_dir().join(&filename);

  if fs::write(path, theme).is_err() {
    return String::new();
  }

  filename
}
