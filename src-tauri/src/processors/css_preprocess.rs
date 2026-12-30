use regex::Regex;
use std::fs;

#[cfg(not(target_os = "windows"))]
use crate::log;
#[cfg(not(target_os = "windows"))]
use crate::util::http::blocking_client;
use crate::util::paths::get_theme_dir;
#[cfg(not(target_os = "windows"))]
use crate::util::paths::is_plain_name;

#[tauri::command]
pub async fn clear_css_cache() {
  let cache_path = get_theme_dir().join("cache");

  if fs::metadata(&cache_path).is_ok() {
    let files = fs::read_dir(&cache_path).expect("Failed to read cache directory!");

    // Remove all files within
    for file in files.flatten() {
      fs::remove_file(file.path()).expect("Failed to remove file!");
    }
  }
}

#[cfg(not(target_os = "windows"))]
const MAX_IMPORT_DEPTH: u8 = 8;

#[cfg(not(target_os = "windows"))]
#[tauri::command]
pub fn localize_imports(
  win: tauri::WebviewWindow<crate::Runtime>,
  css: String,
  name: String,
) -> String {
  localize_imports_with_depth(win, css, name, 0)
}

#[cfg(not(target_os = "windows"))]
fn localize_imports_with_depth(
  win: tauri::WebviewWindow<crate::Runtime>,
  css: String,
  name: String,
  depth: u8,
) -> String {
  use tauri::Emitter;

  use crate::config::get_config;

  let reg = Regex::new(r#"(?m)^@import url\((?:"|'|)(?:|.+?)\/\/(.+?)(?:"|'|)\);"#).unwrap();
  let mut seen_urls: Vec<String> = vec![];
  let mut new_css = css.clone();

  let mut tasks = Vec::new();

  // If we need to cache CSS, first check and use cache if it exists
  if get_config().cache_css.unwrap_or(true) && is_plain_name(&name) {
    let cache_path = get_theme_dir().join("cache");

    let cache_file = cache_path.join(format!("{name}_cache.css"));

    if fs::metadata(&cache_file).is_ok() {
      log!("Using cached CSS for {}", name);

      // if reading to string succeeds, return that
      if let Ok(cached) = fs::read_to_string(cache_file) {
        return cached;
      }
    }
  }

  for groups in reg.captures_iter(&css) {
    let full_import = groups.get(0).unwrap().as_str().to_string();
    let url = groups.get(1).unwrap().as_str().replace(['\'', '\"'], "");

    if url.is_empty() {
      new_css = new_css.replace(&full_import, "");
      continue;
    }

    if seen_urls.contains(&url) {
      // Remove the import statement from the css
      new_css = new_css.replace(&full_import, "");
      continue;
    }

    let win_clone = win.clone(); // For use within the thread

    seen_urls.push(url.clone());

    tasks.push(std::thread::spawn(move || {
      log!("Getting: {}", &url);

      let response = match blocking_client().get(format!("https://{}", url)).send() {
        Ok(r) => r,
        Err(e) => {
          log!("Request failed: {}", e);
          log!("URL: {}", &url);

          return Some((full_import.to_owned(), String::new()));
        }
      };

      let status = response.status();

      if status != 200 {
        log!("Request failed: {}", status);
        log!("URL: {}", &url);

        return Some((full_import.to_owned(), String::new()));
      }

      let text = response.text().expect("CSS import text failed to parse!");

      // Emit a loading log
      win_clone
        .emit(
          "loading_log",
          format!("Processed CSS import: {}", url.clone()),
        )
        .unwrap_or_default();

      Some((full_import.to_owned(), text))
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

    log!("Joining (localize_imports)...");

    if result.is_none() {
      continue;
    }

    let (url, processed) = result.unwrap();

    log!(
      "Replacing URL: {} with CSS that is {} characters long",
      url,
      processed.len()
    );

    new_css = new_css.replace(url.as_str(), processed.as_str());
  }

  // If any of this css still contains imports, we need to re-process it
  if reg.is_match(new_css.as_str()) {
    if depth < MAX_IMPORT_DEPTH {
      log!("Re-processing CSS imports...");
      new_css = localize_imports_with_depth(win.clone(), new_css, name.clone(), depth + 1);
    } else {
      log!("Too many nested CSS imports, skipping the rest");
    }
  }

  win
    .emit(
      "loading_log",
      format!("Finished processing {} CSS imports", seen_urls.len()),
    )
    .unwrap_or_default();

  // Now localize images to base64 data representations
  new_css = localize_images(win.clone(), new_css);

  // If we need to cache css, do that
  if get_config().cache_css.unwrap_or(true) && is_plain_name(&name) {
    let cache_path = get_theme_dir().join("cache");

    // Ensure cache path exists
    if fs::metadata(&cache_path).is_err() {
      fs::create_dir(&cache_path).expect("Failed to create cache directory!");
    }

    let cache_file = cache_path.join(format!("{name}_cache.css"));

    fs::write(cache_file, new_css.clone()).expect("Failed to write cache file!");
  }

  new_css
}

#[cfg(target_os = "windows")]
#[tauri::command]
pub fn localize_imports(
  _win: tauri::WebviewWindow<crate::Runtime>,
  css: String,
  _name: String,
) -> String {
  order_imports(css)
}

#[cfg(target_os = "windows")]
pub(crate) fn order_imports(css: String) -> String {
  if !css.contains("@import url(") {
    return css;
  }
  // Keep the existing order and URL normalization for the public command
  // and for the combined Windows theme load.
  let mut imports: Vec<String> = Vec::new();
  let mut removed = std::collections::HashSet::new();
  let mut ranges = Vec::new();
  let mut output_len = css.len();

  static IMPORTS: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(r#"@import url\((?:"|'|)(?:|.+?)\/\/(.+?)(?:"|'|)\);"#).unwrap()
  });

  for groups in IMPORTS.captures_iter(css.as_str()) {
    let matched = groups.get(0).unwrap();
    if !removed.contains(matched.as_str()) {
      let url = groups[1].replace(['\'', '"'], "");
      // Only identical spellings were removed globally. Preserve later
      // alternate spellings of a normalized URL in their original positions.
      if url.is_empty() || imports.contains(&url) {
        continue;
      }
      output_len += "@import url(\"https://\");\n".len() + url.len();
      imports.push(url);
      removed.insert(matched.as_str());
    }
    output_len -= matched.len();
    ranges.push(matched.range());
  }

  if ranges.is_empty() {
    return css;
  }
  // Imports are usually a few lines ahead of a much larger sheet. Compact
  // UTF-8 byte ranges in their original allocation. A growing prefix needs
  // one memmove, never a second complete copy of the body.
  drop(removed);
  let mut bytes = css.into_bytes();
  let mut begin = 0;
  let mut written = 0;
  for range in ranges {
    bytes.copy_within(begin..range.start, written);
    written += range.start - begin;
    begin = range.end;
  }
  bytes.copy_within(begin.., written);
  written += bytes.len() - begin;
  bytes.truncate(written);
  bytes.reserve_exact(output_len - written);
  bytes.resize(output_len, 0);
  let header = output_len - written;
  bytes.copy_within(0..written, header);
  let mut at = 0;
  for url in imports.iter().rev() {
    for piece in ["@import url(\"https://", url.as_str(), "\");\n"] {
      bytes[at..at + piece.len()].copy_from_slice(piece.as_bytes());
      at += piece.len();
    }
  }
  debug_assert_eq!(at, header);
  String::from_utf8(bytes).expect("imports cut only at regex UTF-8 boundaries")
}

#[cfg(not(target_os = "windows"))]
pub fn localize_images(win: tauri::WebviewWindow<crate::Runtime>, css: String) -> String {
  use base64::{Engine as _, engine::general_purpose};
  use tauri::Emitter;

  let img_reg = Regex::new(r#"url\((?:'|"|)(http.+?)(?:'|"|)\)"#).unwrap();
  let mut new_css = css.clone();

  let mut seen_urls: Vec<String> = vec![];

  // This could be pretty computationally expensive for just a count, so I should change this sometime
  let count = img_reg.captures_iter(&css).count();

  let mut tasks = Vec::new();

  // Check if the matches iter is more than 50
  // If it is, we should just skip it
  if count > 50 {
    win
      .emit(
        "loading_log",
        format!("Too many images to process ({count}), skipping...",),
      )
      .unwrap_or_default();
    return new_css;
  }

  for groups in img_reg.captures_iter(&css) {
    let url = groups.get(1).unwrap().as_str().to_string();
    let mut filetype = url.split('.').next_back().unwrap().to_string();

    // SVGs require the filetype to be svg+xml because they're special I guess
    if filetype == "svg" {
      filetype = "svg+xml".to_string();
    }

    // CORS allows discord media
    if url.is_empty()
            || url.contains(".css")
            || url.contains("data:image")
            || url.contains("media.discordapp")
            || url.contains("cdn.discordapp")
            || url.contains("discord.com/assets")
            // Imgur is allowed(?)
            || url.contains("i.imgur.com")
    {
      continue;
    }

    if seen_urls.contains(&url) {
      continue;
    }

    seen_urls.push(url.clone());

    let win_clone = win.clone(); // Clone the Window handle for use in the async block

    tasks.push(std::thread::spawn(move || {
      log!("Getting: {}", &url);

      let response = match blocking_client().get(url.as_str()).send() {
        Ok(r) => r,
        Err(e) => {
          log!("Request failed: {}", e);
          log!("URL: {}", &url);

          win_clone
            .emit("loading_log", "An image failed to import...".to_string())
            .unwrap();

          return None;
        }
      };
      let bytes = response.bytes().unwrap();
      let b64 = general_purpose::STANDARD.encode(&bytes);

      win_clone
        .emit("loading_log", format!("Processed image import: {}", url))
        .unwrap_or_default();

      if url.is_empty() {
        return None;
      }

      Some((url, format!("data:image/{filetype};base64,{b64}")))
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

    if result.is_none() {
      continue;
    }

    let (url, b64) = result.unwrap();

    new_css = new_css.replace(url.as_str(), b64.as_str());
  }

  new_css
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
  use super::order_imports;

  #[test]
  fn large_theme_compacts_in_its_original_allocation() {
    let rule = ".café { content: '🦀'; }\n";
    let import = "@import url(\"https://example.test/one.css\");";
    let mut css = String::with_capacity(rule.len() * 100_000 + 2 * import.len());
    for _ in 0..50_000 {
      css.push_str(rule);
    }
    css.push_str(import);
    for _ in 0..50_000 {
      css.push_str(rule);
    }
    css.push_str(import);
    let address = css.as_ptr();
    let before = css.len();
    let result = order_imports(css);
    assert_eq!(result.as_ptr(), address);
    let rest = result
      .strip_prefix(import)
      .unwrap()
      .strip_prefix('\n')
      .unwrap();
    assert_eq!(rest.len(), rule.len() * 100_000);
    assert_eq!(rest.matches(rule).count(), 100_000);
    println!(
      "theme original bytes {before}, second full sheet avoided {}",
      result.len()
    );
    assert_eq!(
      order_imports(format!("{import}🦀")),
      format!("{import}\n🦀")
    );
  }

  #[test]
  fn plain_styles_keep_their_buffer_and_imports_keep_their_precedence() {
    let style = String::from("body{color:red}");
    let address = style.as_ptr();
    let result = order_imports(style);
    assert_eq!(result, "body{color:red}");
    assert_eq!(result.as_ptr(), address);
    let first = "@import url(\"https://example.test/first.css\");";
    let second = "@import url(\"https://example.test/next.css\");";
    let css = format!("body{{}}{first}\n{second}\n{first}");
    assert_eq!(
      order_imports(css),
      format!("{second}\n{first}\nbody{{}}\n\n")
    );
    let variant = "@import url('https://example.test/first.css');";
    let css = format!("é{first}{variant}body{{}}{first}{variant}終");
    assert_eq!(
      order_imports(css),
      format!("{first}\né{variant}body{{}}{variant}終")
    );
    assert_eq!(
      order_imports("@import url(local);".into()),
      "@import url(local);"
    );
  }
}
