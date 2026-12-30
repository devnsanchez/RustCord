use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs};

use crate::{log, util::paths::get_plugin_dir};

use super::injection_runner;

#[derive(Serialize, Deserialize)]
pub struct PluginDetails {
  pub name: String,
  pub enabled: bool,
  pub preload: bool,
}

#[tauri::command]
pub fn get_js_imports(js: &str) -> Vec<String> {
  // Match the first directive with zero or one space after the slashes.
  // Preserve CR on CRLF input, just like the original regexp's (.*).
  const MARKER: &str = "URL_IMPORT ";
  for (start, _) in js.match_indices(MARKER) {
    let prefix = &js[..start];
    if prefix.ends_with("//") || prefix.ends_with("// ") {
      let body = &js[start + MARKER.len()..];
      return vec![body.split('\n').next().unwrap().to_owned()];
    }
  }
  Vec::new()
}

#[tauri::command]
pub fn load_plugins(win: tauri::WebviewWindow<crate::Runtime>, preload_only: Option<bool>) {
  let plugins_dir = get_plugin_dir();
  let plugins_list = get_plugin_list();
  let mut plugins = HashMap::new();
  let plugin_files = fs::read_dir(plugins_dir).unwrap();
  let preload_only = preload_only.unwrap_or(false);

  log!("Loading plugins...");
  log!("Preload only: {:?}", preload_only);

  for plugin in plugin_files {
    let plugin = plugin.unwrap();
    let plugin_name = plugin.file_name().to_str().unwrap().to_string();

    if !plugin_name.ends_with(".js") || plugin_name.eq_ignore_ascii_case("MenusFR.js") {
      continue;
    }

    let plugin_details = plugins_list.get(&plugin_name);

    if plugin_details.is_none() {
      continue;
    }

    let plugin_details = plugin_details.unwrap();

    if preload_only && !plugin_details.preload
      || !preload_only && plugin_details.preload
      || !plugin_details.enabled
    {
      log!("Skipping plugin: {}", plugin_details.name);
      continue;
    }

    let source = fs::File::open(plugin.path()).and_then(|file| {
      let len = file.metadata().map_or(0, |info| info.len() as usize);
      injection_runner::Plugin::read(&plugin_name, file, len)
    });
    match source {
      Ok(source) => {
        plugins.insert(plugin_name, source);
      }
      Err(err) => log!("Could not read plugin {}: {}", plugin_name, err),
    }
  }

  drop(plugins_list);
  injection_runner::load_plugins(&win, plugins);
}

#[tauri::command]
pub fn get_plugin_import_urls(plugin_js: String) -> Vec<String> {
  get_js_imports(&plugin_js)
}

#[tauri::command]
pub fn get_new_plugins() {
  let plugins_dir = get_plugin_dir();
  let mut plugins_list = get_plugin_list();

  let plugins = fs::read_dir(&plugins_dir).unwrap();

  // Not only do we add plugins, but we also remove plugins that don't exist anymore
  for plugin in plugins {
    let plugin = plugin.unwrap();
    let filename = plugin.file_name().to_str().unwrap().to_string();
    let mut plugin_name = filename.clone();

    if !plugin_name.ends_with(".js") || plugin_name.eq_ignore_ascii_case("MenusFR.js") {
      continue;
    }

    // Plugin name without the .js
    plugin_name = plugin_name.split('.').next().unwrap().to_string();

    let plugin_details = plugins_list.get(&filename);

    if plugin_details.is_none() {
      log!("Found new plugin: {}", plugin_name);

      plugins_list.insert(
        filename,
        PluginDetails {
          name: plugin_name,
          enabled: false,
          preload: false,
        },
      );
    }
  }

  let plugins_to_remove: Vec<String> = plugins_list
    .keys()
    .filter(|&plugin_name| {
      let plugin_path = plugins_dir.join(plugin_name);
      plugin_name.eq_ignore_ascii_case("MenusFR.js") || !plugin_path.exists()
    })
    .cloned()
    .collect();

  for plugin_name in plugins_to_remove {
    plugins_list.remove(&plugin_name);
  }

  write_plugins_json(plugins_list);

  log!("Plugins updated");
}

fn write_plugins_json(list: HashMap<String, PluginDetails>) {
  let plugins_dir = get_plugin_dir();
  let plugins_json = plugins_dir.join("plugins.json");

  let plugins_str = serde_json::to_string(&list).unwrap_or_default();

  // If it's empty, something got borked, so just write an empty array
  if plugins_str.is_empty() {
    fs::write(plugins_json, "{}").unwrap();
    return;
  }

  fs::write(plugins_json, plugins_str).unwrap();
}

#[tauri::command]
pub fn get_plugin_list() -> HashMap<String, PluginDetails> {
  let plugins_dir = get_plugin_dir();
  let plugins_json = plugins_dir.join("plugins.json");

  if !plugins_json.exists() {
    // Create the plugins list file
    log!("Plugins.json does not exit, recreating...");
    fs::write(plugins_json, "{}").unwrap();

    return HashMap::new();
  }

  let plugins_json = fs::read_to_string(plugins_json).unwrap_or_default();
  let plugins_json: HashMap<String, PluginDetails> = serde_json::from_str(&plugins_json)
    .unwrap_or_else(|_| {
      log!("Plugins.json invalid, recreating...");
      fs::write(plugins_json, "{}").unwrap_or_default();

      HashMap::new()
    });

  plugins_json
}

#[tauri::command]
pub fn toggle_plugin(name: String) -> bool {
  let mut plugins_list = get_plugin_list();
  let mut found = false;

  plugins_list.iter_mut().for_each(|p| {
    if p.0.as_str() == name {
      p.1.enabled = !p.1.enabled;
      found = true;
    }
  });

  write_plugins_json(plugins_list);

  if !found {
    log!("Plugin {} not found", name);
  }

  found
}

#[tauri::command]
pub fn toggle_preload(name: String) -> bool {
  let mut plugins_list = get_plugin_list();
  let mut found = false;

  plugins_list.iter_mut().for_each(|p| {
    if p.0.as_str() == name {
      p.1.preload = !p.1.preload;
      found = true;
    }
  });

  write_plugins_json(plugins_list);

  if !found {
    log!("Plugin {} not found", name);
  }

  found
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn import_scanner_keeps_exact_first_match() {
    let old = regex::Regex::new(r"//[ ]?URL_IMPORT (.*)").unwrap();
    for source in [
      "",
      "URL_IMPORT foo",
      "// URL_IMPORT ",
      "//URL_IMPORT one\r\n// URL_IMPORT two",
      "//  URL_IMPORT ignored\n/// URL_IMPORT which 🦀",
      "/*URL_IMPORT one*/ //URL_IMPORT two\n",
      "const s = 'URL_IMPORT '; // URL_IMPORT strings",
      "// URL_IMPORT with // URL_IMPORT another",
    ] {
      let expected: Vec<_> = old
        .captures(source)
        .map(|c| c[1].to_owned())
        .into_iter()
        .collect();
      assert_eq!(get_plugin_import_urls(source.into()), expected);
    }
  }
}
