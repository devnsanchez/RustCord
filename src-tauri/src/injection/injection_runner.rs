use std::{collections::HashMap, io::Read};

use crate::processors::js_preprocess::eval_js_imports;

use super::{client_mod::assemble, plugin::get_js_imports};

// These run on every startup. Borrow read-only, file-backed pages instead of
// keeping an inflated heap copy of each resource for the process lifetime.
const INJECTION: &str = include_str!("../../injection/postinject_min.js");
const PREINJECT: &str = include_str!("../../injection/preinject_min.js");

// WebView2 runs document-created scripts in embedded activities as well.
// Keep their postMessage shim, but never start a second Discord client there.
// A detached window is its own top-level document.
const BOOTSTRAP: &str = r#"if (window.self !== window.top) {
  window.__TAURI_POST_MESSAGE__ = () => null;
} else {
  if (window.__DORION_INIT__) throw new Error('Dorion already began initializing');
  window.__DORION_INIT__ = true;
  /*PREINJECT*/
  ;/*MODS*/
}"#;

fn bootstrap_parts() -> ([&'static str; 3], &'static str) {
  let (prefix, rest) = BOOTSTRAP.split_once("/*PREINJECT*/").unwrap();
  let (middle, end) = rest.split_once("/*MODS*/").unwrap();
  ([prefix, PREINJECT, middle], end)
}

pub fn bootstrap(mods: Vec<String>) -> String {
  let (prefix, end) = bootstrap_parts();
  let mut script = assemble(prefix.concat(), mods, "", "\n;", end.len());
  script.push_str(end);
  script
}

// Keep the exact same downloaded versions for the lifetime of the client
// without pinning a second full initialization script for rare popouts.
#[cfg(not(target_os = "macos"))]
pub struct PopoutScript {
  bytes: Box<[u8]>,
  original_len: usize,
  shared_prefix: bool,
  compressed: bool,
}

#[cfg(not(target_os = "macos"))]
impl PopoutScript {
  pub fn new(script: &str) -> Self {
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;
    // The executable already contains the exact prelude. Store only the
    // remaining bytes, retaining a lossless fallback for arbitrary scripts.
    let tail = bootstrap_parts()
      .0
      .into_iter()
      .try_fold(script, |rest, part| rest.strip_prefix(part));
    let source = tail.unwrap_or(script);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    let compressed = encoder
      .write_all(source.as_bytes())
      .and_then(|_| encoder.finish());
    let (bytes, compressed) = match compressed {
      Ok(data) if data.len() < source.len() => (data.into_boxed_slice(), true),
      _ => (source.as_bytes().into(), false),
    };
    Self {
      bytes,
      original_len: script.len(),
      shared_prefix: tail.is_some(),
      compressed,
    }
  }

  pub fn restore(&self) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};
    let mut script = String::with_capacity(self.original_len);
    if self.shared_prefix {
      script.extend(bootstrap_parts().0);
    }
    if self.compressed {
      flate2::bufread::DeflateDecoder::new(&self.bytes[..]).read_to_string(&mut script)?;
    } else {
      script.push_str(std::str::from_utf8(&self.bytes).map_err(Error::other)?);
    }
    if script.len() != self.original_len {
      return Err(ErrorKind::InvalidData.into());
    }
    Ok(script)
  }
}

#[tauri::command]
pub async fn get_injection_js(theme_js: &str) -> Result<String, ()> {
  const MARKER: &str = "/*! __THEMES__ */";
  let count = INJECTION.matches(MARKER).count();
  let mut script =
    String::with_capacity(INJECTION.len() - count * MARKER.len() + count * theme_js.len());
  let mut parts = INJECTION.split(MARKER);
  script.push_str(parts.next().unwrap());
  for tail in parts {
    script.push_str(theme_js);
    script.push_str(tail);
  }
  Ok(script)
}

pub(super) struct Plugin {
  script: String,
  imports: Vec<String>,
}

impl Plugin {
  // Read once, directly between the wrapper fragments. Imports must be
  // discovered only in the file contents, never in the filename or wrapper.
  pub(super) fn read(name: &str, mut file: impl Read, len: usize) -> std::io::Result<Self> {
    let name = serde_json::to_string(name)?;
    let mut script = format!(
      "
        console.log('Executing plugin: ' + {name})
        try {{
          "
    );
    let end = format!(
      "
        }} catch(e) {{
          console.error('Plugin ' + {name} + ` returned error: ${{e}}`)
          console.log('The plugin could still work! Just don\\'t expect it to.')
        }}"
    );
    let start = script.len();
    script.reserve_exact(len + end.len());
    file.read_to_string(&mut script)?;
    let imports = get_js_imports(&script[start..]);
    script.push_str(&end);
    Ok(Self { script, imports })
  }
}

pub(super) fn load_plugins(
  win: &tauri::WebviewWindow<crate::Runtime>,
  mut plugins: HashMap<String, Plugin>,
) {
  // Same iteration order for both passes. Transfer ownership of each source
  // to Tauri rather than keeping it here and cloning it in eval().
  for plugin in plugins.values_mut() {
    eval_js_imports(win, std::mem::take(&mut plugin.imports));
  }
  for plugin in plugins.into_values() {
    let _ = win.eval(plugin.script);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn startup_sources_match_original_text_and_module_boundaries() {
    let fallback = super::super::client_mod::shelter_fallback();
    assert_eq!(fallback, include_str!("../../injection/shelter.js"));
    for parts in [
      vec![],
      vec![String::from("a"), String::from("b // fin 🦀")],
      vec![
        String::from("/*MODS*/"),
        fallback,
        String::from("/*PREINJECT*/"),
      ],
    ] {
      let joined: String = parts.iter().map(|m| format!("{m}\n;")).collect();
      let expected = BOOTSTRAP
        .replace("/*PREINJECT*/", PREINJECT)
        .replace("/*MODS*/", &joined);
      assert_eq!(bootstrap(parts), expected);
    }
    let theme = "/* 🦀 */".repeat(8192);
    let js = tauri::async_runtime::block_on(get_injection_js(&theme)).unwrap();
    assert_eq!(js, INJECTION.replace("/*! __THEMES__ */", &theme));
    assert_eq!(js.capacity(), js.len());
  }

  #[test]
  fn plugin_is_read_directly_into_a_single_wrapped_string() {
    let source = format!("// URL_IMPORT first\n{}// fin 🦀", "x".repeat(1024 * 1024));
    let plugin = Plugin::read("l'été.js", source.as_bytes(), source.len()).unwrap();
    assert_eq!(plugin.imports, ["first"]);
    assert!(plugin.script.contains("\"l'été.js\""));
    assert!(plugin.script.contains(&source));
    assert_eq!(plugin.script.capacity(), plugin.script.len());
    assert!(Plugin::read("test.js", &[0xff][..], 1).is_err());
    println!(
      "single wrapped plugin bytes: input {}, output {}",
      source.len(),
      plugin.script.len()
    );
  }

  #[cfg(not(target_os = "macos"))]
  #[test]
  fn detached_windows_get_exactly_the_main_script() {
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;
    let script = bootstrap(vec![
      super::super::client_mod::shelter_fallback(),
      "// fin 🦀".into(),
    ]);
    let mut previous = DeflateEncoder::new(Vec::new(), Compression::fast());
    previous.write_all(script.as_bytes()).unwrap();
    let previous = previous.finish().unwrap();
    let stored = PopoutScript::new(&script);
    assert!(stored.shared_prefix);
    assert!(stored.bytes.len() < previous.len());
    println!(
      "popout cache bytes: {} -> {}; read-only script bytes: {} + {}",
      previous.len(),
      stored.bytes.len(),
      PREINJECT.len(),
      INJECTION.len()
    );
    for _ in 0..2 {
      assert_eq!(stored.restore().unwrap(), script);
    }
    for short in ["", "a", "é"] {
      assert_eq!(PopoutScript::new(short).restore().unwrap(), short);
    }
    let empty = bootstrap(vec![]);
    let stored = PopoutScript::new(&empty);
    assert!(stored.shared_prefix);
    assert!(!stored.compressed);
    assert_eq!(stored.restore().unwrap(), empty);
    let modified = empty.replacen(PREINJECT, "/* autre */", 1);
    assert_eq!(PopoutScript::new(&modified).restore().unwrap(), modified);
    assert!(script.ends_with("// fin 🦀\n;\n}"));
  }
}
