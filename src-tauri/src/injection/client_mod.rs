use include_flate::flate;
use phf::phf_map;
use std::{
  io::Read,
  sync::{Arc, OnceLock},
  time::Duration,
};
use tauri::async_runtime::{self, JoinHandle};

use crate::{
  config::{get_config, set_config, with_config},
  log,
  util::http::{async_client, blocking_client},
};

// Shelter is only needed when the download fails. Keep the compressed image
// in the executable and release the decoded source with the bootstrap.
flate!(static FALLBACK: IFlate from "./injection/shelter.js" with deflate);

pub(super) fn shelter_fallback() -> String {
  const LEN: usize = include_str!("../../injection/shelter.js").len();
  let mut source = String::with_capacity(LEN);
  flate2::bufread::DeflateDecoder::new(FALLBACK.compressed())
    .read_to_string(&mut source)
    .expect("Invalid embedded Shelter source");
  source
}

pub struct ClientMod {
  script: &'static str,
  styles: &'static str,
}

pub static CLIENT_MODS: phf::Map<&'static str, ClientMod> = phf_map! {
  "Shelter" => ClientMod {
    script: "https://raw.githubusercontent.com/uwu/shelter-builds/main/shelter.js",
    styles: "",
  },
  "Vencord" => ClientMod {
    script: "https://github.com/Vendicated/Vencord/releases/download/devbuild/browser.js",
    styles: "https://github.com/Vendicated/Vencord/releases/download/devbuild/browser.css",
  },
  "Equicord" => ClientMod {
    script: "https://github.com/Equicord/Equicord/releases/download/latest/browser.js",
    styles: "https://github.com/Equicord/Equicord/releases/download/latest/browser.css",
  },
};

#[tauri::command]
pub fn available_mods() -> Vec<String> {
  CLIENT_MODS.keys().map(|s| s.to_string()).collect()
}

pub fn load_mods_js() -> Vec<String> {
  let mut enabled_mods = with_config(|c| c.client_mods.clone().unwrap_or_default());

  // if enabled_mods does not include shelter, add it and save the config
  if !enabled_mods.iter().any(|name| name == "Shelter") {
    log!("Shelter not detected as client mod: adding to config!");
    let mut config = get_config();
    // add shelter to the enabled mods while keeping the others. shelter is always first
    enabled_mods.insert(0, "Shelter".to_string());
    config.client_mods = Option::from(enabled_mods.clone());

    set_config(config);
  }

  let mut exec = Vec::with_capacity(enabled_mods.len());
  let mut tasks = Vec::with_capacity(enabled_mods.len());
  // Initialize on a blocking worker, share one pool and drop it after startup.
  let pool = Arc::new(OnceLock::new());

  for mod_name in enabled_mods {
    let script_url = CLIENT_MODS
      .get(mod_name.as_str())
      .unwrap_or(
        // Prevent panics
        &ClientMod {
          script: "",
          styles: "",
        },
      )
      .script;

    let pool = Arc::clone(&pool);
    tasks.push(std::thread::spawn(move || {
      let response = match pool.get_or_init(blocking_client).get(script_url).send() {
        Ok(r) => r,
        Err(e) => {
          log!("Failed to load client mod JS for {}: {:?}", mod_name, e);

          if mod_name == "Shelter" {
            log!("Shelter detected: loading fallback!");
            return shelter_fallback();
          }

          return String::new();
        }
      };

      let status = response.status();

      if status != 200 {
        log!(
          "Failed to load client mod JS for {}: Status {:?}",
          mod_name,
          status
        );

        if mod_name == "Shelter" {
          log!("Shelter detected: loading fallback!");
          return shelter_fallback();
        }

        return String::new();
      }

      response.text().expect("Failed to parse client mod JS!")
    }));
  }

  for task in tasks {
    let result = match task.join() {
      Ok(r) => r,
      Err(e) => {
        log!("Error joining thread: {:?}", e);
        continue;
      }
    };

    log!("Joining (load_mods_js)...");

    if result.is_empty() {
      continue;
    }

    exec.push(result);
  }

  exec
}

#[tauri::command]
pub async fn load_mods_css() -> String {
  let tasks = start_styles(with_config(|c| c.client_mods.clone().unwrap_or_default()));
  append_styles(String::new(), tasks).await
}

fn start_styles(enabled_mods: Vec<String>) -> Vec<JoinHandle<String>> {
  let mut client = None;
  let mut tasks = Vec::new();

  for mod_name in enabled_mods {
    let Some(client_mod) = CLIENT_MODS.get(mod_name.as_str()) else {
      continue;
    };
    let styles_url = client_mod.styles;
    if styles_url.is_empty() {
      continue;
    }

    // Keep network waits off the UI thread. Share the connection pool and
    // retain the previous blocking client's 30-second request timeout.
    let client = client.get_or_insert_with(async_client).clone();
    tasks.push(async_runtime::spawn(async move {
      let response = match client
        .get(styles_url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
      {
        Ok(r) => r,
        Err(e) => {
          log!("Failed to load client mod CSS for {}: {:?}", mod_name, e);
          return String::new();
        }
      };

      let status = response.status();

      if status != 200 {
        log!(
          "Failed to load client mod CSS for {}: Status {:?}",
          mod_name,
          status
        );
        return String::new();
      }

      response.text().await.unwrap_or_else(|e| {
        log!("Failed to read client mod CSS for {}: {:?}", mod_name, e);
        String::new()
      })
    }));
  }

  tasks
}

// Reserve once for the complete cascade (or bootstrap). If a large downloaded
// source dominates its prefix, move that allocation into the result. Prepend
// the prefix once, never shift the source once per preceding module.
pub(super) fn assemble(
  mut base: String,
  parts: Vec<String>,
  before: &str,
  after: &str,
  trailer: usize,
) -> String {
  let mut total = base.len();
  let mut reuse = None;
  for (i, part) in parts.iter().enumerate() {
    if part.len() > total + before.len() {
      reuse = Some((i, total + before.len()));
    }
    total += before.len() + part.len() + after.len();
  }
  let mut parts = parts.into_iter();
  if let Some((index, prefix_len)) = reuse {
    base.reserve_exact(prefix_len - base.len());
    for part in parts.by_ref().take(index) {
      base.push_str(before);
      base.push_str(&part);
      base.push_str(after);
    }
    base.push_str(before);
    let mut body = parts.next().unwrap();
    body.reserve_exact(total + trailer - body.len());
    body.insert_str(0, &base);
    base = body;
    base.push_str(after);
  } else {
    base.reserve_exact(total + trailer - base.len());
  }
  for part in parts {
    base.push_str(before);
    base.push_str(&part);
    base.push_str(after);
  }
  base
}

// Download concurrently but keep the configured CSS cascade order.
async fn append_styles(exec: String, tasks: Vec<JoinHandle<String>>) -> String {
  let mut styles = Vec::with_capacity(tasks.len());
  for task in tasks {
    let result = match task.await {
      Ok(r) => r,
      Err(e) => {
        log!("Error loading client mod CSS: {:?}", e);
        continue;
      }
    };

    if result.is_empty() {
      continue;
    }

    styles.push(result);
  }

  assemble(exec, styles, ";", "", 4)
}

// UTF-8 theme, UTF-8 mod styles, then the theme's length in bytes (u32 LE).
// The assembler leaves room for the boundary in the same allocation.
#[cfg(target_os = "windows")]
async fn style_packet(
  theme: String,
  tasks: Vec<JoinHandle<String>>,
) -> Result<Vec<u8>, &'static str> {
  let boundary = u32::try_from(theme.len()).map_err(|_| "Theme too large")?;
  let mut packet = append_styles(theme, tasks).await.into_bytes();
  packet.extend_from_slice(&boundary.to_le_bytes());
  Ok(packet)
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub async fn rustcord_startup_styles() -> Result<tauri::ipc::Response, &'static str> {
  let (mods, names) = with_config(|c| (c.client_mods.clone(), c.themes.clone()));
  let tasks = start_styles(mods.unwrap_or_default());
  let names = names.unwrap_or_default();
  let theme = if names.iter().any(|name| name.ends_with(".css")) {
    // Keep file I/O off the UI and async worker threads while downloads run.
    async_runtime::spawn_blocking(move || super::theme::read_themes(&names, Some(true)))
      .await
      .unwrap_or_else(|e| Err(e.to_string()))
      .unwrap_or_else(|e| {
        log!("Failed to load local themes: {e}");
        String::new()
      })
  } else {
    String::new()
  };
  style_packet(theme, tasks)
    .await
    .map(tauri::ipc::Response::new)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn assembly_reuses_a_dominant_allocation_without_reordering() {
    for (before, after) in [("", "\n;"), (";", "")] {
      for position in 0..=2 {
        let mut large = String::with_capacity(1024 * 1024 + 128);
        large.push_str(&"A".repeat(1024 * 1024));
        let allocation = large.as_ptr();
        let mut parts = vec!["a".to_owned(), "🦀".to_owned()];
        parts.insert(position, large);
        let mut expected = "pré".to_owned();
        for part in &parts {
          expected.push_str(before);
          expected.push_str(part);
          expected.push_str(after);
        }
        let result = assemble("pré".to_owned(), parts, before, after, 4);
        assert_eq!(result, expected);
        assert_eq!(result.as_ptr(), allocation);
        assert!(result.capacity() >= result.len() + 4);
      }
    }
  }

  #[test]
  fn styles_preserve_cascade_order_and_ignore_missing_responses() {
    async_runtime::block_on(async {
      assert_eq!(append_styles(String::new(), vec![]).await, "");
      let first = async_runtime::spawn(async { ".a{color:red}".to_owned() });
      let missing = async_runtime::spawn(async { String::new() });
      let last = async_runtime::spawn(async { ".a{color:blue}".to_owned() });
      assert_eq!(
        append_styles(String::new(), vec![first, missing, last]).await,
        ";.a{color:red};.a{color:blue}"
      );
    });
  }

  #[cfg(target_os = "windows")]
  #[test]
  fn startup_styles_split_at_utf8_byte_boundary_and_keep_empty_slots() {
    async_runtime::block_on(async {
      for theme in ["", ".café { content: '🦀'; }"] {
        for module in ["", ".mod { color: red; }"] {
          let task = async_runtime::spawn(async move { module.to_owned() });
          let packet = style_packet(theme.to_owned(), vec![task]).await.unwrap();
          let (body, footer) = packet.split_at(packet.len() - 4);
          let size = u32::from_le_bytes(footer.try_into().unwrap()) as usize;
          let (theme_bytes, mod_bytes) = body.split_at(size);
          assert_eq!(theme_bytes, theme.as_bytes());
          let expected = if module.is_empty() {
            String::new()
          } else {
            format!(";{module}")
          };
          assert_eq!(mod_bytes, expected.as_bytes());
        }
      }
    });
  }
}
