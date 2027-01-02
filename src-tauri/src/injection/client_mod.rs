use include_flate::flate;
use phf::phf_map;
use sha2::{Digest, Sha256};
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

// Use only the bundled, build-verified Shelter. Keep it compressed between launches.
flate!(static FALLBACK: IFlate from "./injection/shelter.js" with deflate);

pub(super) fn shelter_fallback() -> String {
  const LEN: usize = include_str!("../../injection/shelter.js").len();
  let mut source = String::with_capacity(LEN);
  flate2::bufread::DeflateDecoder::new(FALLBACK.compressed())
    .read_to_string(&mut source)
    .expect("Invalid embedded Shelter source");
  source
}

#[derive(Clone, Copy)]
struct Asset {
  url: &'static str,
  size: usize,
  sha256: &'static str,
}

impl Asset {
  fn verify(&self, bytes: Vec<u8>) -> Option<String> {
    if bytes.len() != self.size || format!("{:x}", Sha256::digest(&bytes)) != self.sha256 {
      return None;
    }
    String::from_utf8(bytes).ok()
  }

  fn download(&self, client: &reqwest::blocking::Client) -> Option<String> {
    let response = client
      .get(self.url)
      .timeout(Duration::from_secs(30))
      .send()
      .ok()?;
    if response.status() != reqwest::StatusCode::OK {
      return None;
    }
    let mut bytes = Vec::with_capacity(self.size);
    response
      .take(self.size as u64 + 1)
      .read_to_end(&mut bytes)
      .ok()?;
    self.verify(bytes)
  }

  async fn stylesheet(&self, client: reqwest::Client) -> Option<String> {
    let mut response = client
      .get(self.url)
      .timeout(Duration::from_secs(30))
      .send()
      .await
      .ok()?;
    if response.status() != reqwest::StatusCode::OK {
      return None;
    }
    let mut bytes = Vec::with_capacity(self.size);
    while let Some(chunk) = response.chunk().await.ok()? {
      if chunk.len() > self.size - bytes.len() {
        return None;
      }
      bytes.extend_from_slice(&chunk);
    }
    self.verify(bytes)
  }
}

struct ClientMod {
  script: Asset,
  styles: Asset,
}

// Match both files against the publisher's release digests when refreshing a pin.
// Vencord build 39263b0 is archived at a fixed commit by the upstream project.
static CLIENT_MODS: phf::Map<&'static str, ClientMod> = phf_map! {
  "Vencord" => ClientMod {
    script: Asset {
      url: "https://raw.githubusercontent.com/Vencord/builds/4ed2541e642f6490f66606fc700c45eee1cf0ba6/browser.js",
      size: 760022,
      sha256: "5cc45964e3821bcedadb59ca41bbeec04a6a12c761a9e05b62a1b9ee62d1a63d",
    },
    styles: Asset {
      url: "https://raw.githubusercontent.com/Vencord/builds/4ed2541e642f6490f66606fc700c45eee1cf0ba6/browser.css",
      size: 42720,
      sha256: "6c9576ba7bae4ca767357bd29cff0d2a61f7763526e1b44122fe5e9defd30e9b",
    },
  },
  "Equicord" => ClientMod {
    script: Asset {
      url: "https://github.com/Equicord/Equicord/releases/download/2026-12-15/browser.js",
      size: 2650674,
      sha256: "235a68050a5861a841dfd28bfdc614a7327eb84be61dff3721c3d350c2911bb9",
    },
    styles: Asset {
      url: "https://github.com/Equicord/Equicord/releases/download/2026-12-15/browser.css",
      size: 214724,
      sha256: "7c3e970415e67572618ea8421936224d931fd04c2befc34042373de68ad04633",
    },
  },
};

#[tauri::command]
pub fn available_mods() -> Vec<String> {
  std::iter::once("Shelter")
    .chain(CLIENT_MODS.keys().copied())
    .map(str::to_owned)
    .collect()
}

fn selected(names: &[String]) -> Vec<&'static ClientMod> {
  let mut result = Vec::new();
  for (index, name) in names.iter().enumerate() {
    if let Some(module) = CLIENT_MODS.get(name.as_str()) {
      if !names[..index].contains(name) {
        result.push(module);
      }
    }
  }
  result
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

  let pool = Arc::new(OnceLock::new());
  let mut tasks = Vec::new();
  for module in selected(&enabled_mods) {
    let pool = Arc::clone(&pool);
    tasks.push(std::thread::spawn(move || {
      module.script.download(pool.get_or_init(blocking_client))
    }));
  }
  let mut exec = vec![shelter_fallback()];
  for task in tasks {
    match task.join() {
      Ok(Some(script)) => exec.push(script),
      _ => log!("Optional client script unavailable or not verified"),
    }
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
  for module in selected(&enabled_mods) {
    let client = client.get_or_insert_with(async_client).clone();
    tasks.push(async_runtime::spawn(async move {
      module.styles.stylesheet(client).await.unwrap_or_else(|| {
        log!("Optional client stylesheet unavailable or not verified");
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
  fn only_the_pinned_utf8_bytes_are_accepted() {
    let fixture = Asset {
      url: "https://example.invalid/fixture",
      size: 3,
      sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };
    assert_eq!(fixture.verify(b"abc".to_vec()).as_deref(), Some("abc"));
    for input in ["", "ab", "abd", "abcd"] {
      assert!(fixture.verify(input.as_bytes().to_vec()).is_none());
    }
    let names = ["Shelter", "Vencord", "Vencord", "other", "Equicord"].map(str::to_owned);
    let mods = selected(&names);
    assert_eq!(mods.len(), 2);
    assert!(mods[0].script.url.contains("/Vencord/"));
    assert!(mods[1].styles.url.contains("/Equicord/"));
    assert_eq!(available_mods().len(), 3);
    for module in mods {
      for asset in [module.script, module.styles] {
        assert!(asset.url.starts_with("https://"));
        assert!(!asset.url.contains("/devbuild/") && !asset.url.contains("/latest/"));
        assert_eq!(asset.sha256.len(), 64);
        assert!(asset.sha256.bytes().all(|c| c.is_ascii_hexdigit()));
        assert!((1..=4_000_000).contains(&asset.size));
      }
    }
  }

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
