use rsrpc::{
  RPCConfig, RPCServer,
  detection::{DetectableActivity, Executable},
};
use std::sync::{
  Arc, Mutex,
  atomic::{AtomicBool, Ordering},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use tauri::{Emitter, Listener};
use window_titles::ConnectionTrait;

use crate::{
  config::with_config, log, util::http::blocking_client, util::paths::custom_detectables_path,
};

// We keep track of this A) To not spam enable and B) to allow for the user to manually disable without it being re-enabled automatically
static OBS_OPEN: AtomicBool = AtomicBool::new(false);

#[derive(Clone, serde::Deserialize)]
struct Payload {
  name: String,
  exe: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Window {
  title: String,
  process_name: String,
  pid: u32,
}

#[tauri::command]
pub fn get_local_detectables() -> Vec<DetectableActivity> {
  let path = custom_detectables_path();

  // Make if doesn't exist
  if !path.exists() {
    std::fs::write(path, "[]").unwrap_or_default();
    return vec![];
  }

  let contents = std::fs::read_to_string(path).unwrap_or_default();
  let detectables: Vec<DetectableActivity> = serde_json::from_str(&contents).unwrap_or_default();

  detectables
}

pub fn append_to_local(detectables: Vec<DetectableActivity>) {
  let mut local_detectables = get_local_detectables();

  local_detectables.extend(detectables);

  let path = custom_detectables_path();

  // Write back to file
  std::fs::write(
    path,
    serde_json::to_string(&local_detectables).unwrap_or_default(),
  )
  .unwrap_or_default();
}

// rsRPC 0.29 build_ac_patterns only indexes non-launcher executables.
// Stream the public catalogue one record at a time and preserve every byte
// of the entries that can match, including alternate names and arguments.
// The user's local additions never go through this filter.
fn scan_catalog(reader: impl std::io::Read) -> Result<String, serde_json::Error> {
  use serde::{
    Deserialize, Deserializer,
    de::{SeqAccess, Visitor},
  };
  use serde_json::value::RawValue;
  #[derive(Deserialize)]
  struct Entry {
    executables: Option<Vec<Program>>,
  }
  #[derive(Deserialize)]
  struct Program {
    is_launcher: bool,
  }
  struct Catalog;
  impl<'de> Visitor<'de> for Catalog {
    type Value = String;
    fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
      out.write_str("an array of Discord applications")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
      let mut output = String::from("[");
      while let Some(raw) = seq.next_element::<Box<RawValue>>()? {
        // On schema changes defer to rsRPC's own deserializer.
        if let Ok(entry) = serde_json::from_str::<Entry>(raw.get())
          && entry
            .executables
            .as_deref()
            .unwrap_or_default()
            .iter()
            .all(|e| e.is_launcher)
        {
          continue;
        }
        if output.len() != 1 {
          output.push(',');
        }
        output.push_str(raw.get());
      }
      output.push(']');
      output.shrink_to_fit();
      Ok(output)
    }
  }
  let mut json = serde_json::Deserializer::from_reader(std::io::BufReader::new(reader));
  let output = json.deserialize_seq(Catalog)?;
  json.end()?;
  Ok(output)
}

pub fn start_rpc_server(win: tauri::WebviewWindow<crate::Runtime>) {
  #[cfg(debug_assertions)]
  unsafe {
    std::env::set_var("RSRPC_LOGS_ENABLED", "1")
  };

  let detectable = match blocking_client()
    .get("https://discord.com/api/v9/applications/detectable")
    .send()
  {
    Ok(resp) => match scan_catalog(resp) {
      Ok(text) => text,
      Err(e) => {
        log!("Failed to read detectable.json response: {:?}", e);
        return;
      }
    },
    Err(e) => {
      log!("Request for detectable.json failed: {:?}", e);
      return;
    }
  };

  let rpc_config = with_config(|config| RPCConfig {
    enable_process_scanner: config.rpc_process_scanner.unwrap_or(true),
    enable_ipc_connector: config.rpc_ipc_connector.unwrap_or(true),
    enable_websocket_connector: config.rpc_websocket_connector.unwrap_or(true),
    enable_secondary_events: config.rpc_secondary_events.unwrap_or(true),
    port: config.rpc_port.unwrap_or(1337),
  });
  let server = match RPCServer::from_json_str(detectable, rpc_config) {
    Ok(server) => Arc::new(Mutex::new(server)),
    Err(e) => {
      log!("Failed to start RPC server: {:?}", e);
      log!("If you use an external RPC server, you should disable the integrated one!");
      return;
    }
  };
  let add_server = server.clone();
  let remove_server = server.clone();

  // When the "add_detectable" event is emitted, add the detectable to the server
  win.listen("add_detectable", move |event| {
    let payload: Payload = serde_json::from_str(event.payload()).unwrap_or(Payload {
      name: String::from(""),
      exe: String::from(""),
    });

    if payload.name.is_empty() || payload.exe.is_empty() {
      return;
    }

    let mut detectable = blank_activity();

    // Set the executable
    detectable.executables = Some(vec![Executable {
      name: payload.exe.clone(),
      is_launcher: false,

      #[cfg(target_os = "windows")]
      os: "win32".to_string(),

      #[cfg(target_os = "linux")]
      os: "linux".to_string(),

      #[cfg(target_os = "macos")]
      os: "darwin".to_string(),

      arguments: None,
    }]);

    detectable.name.clone_from(&payload.name);

    // Save the detectable to the local file
    append_to_local(vec![detectable.clone()]);

    add_server
      .lock()
      .unwrap()
      .append_detectables(vec![detectable]);
    add_server.lock().unwrap().scan_for_processes();
  });

  win.listen("remove_detectable", move |event| {
    let payload: Payload = serde_json::from_str(event.payload()).unwrap_or(Payload {
      name: String::from(""),
      exe: String::from(""),
    });

    // We only care about the name
    if payload.name.is_empty() {
      return;
    }

    // Remove from rsRPC instance
    remove_server
      .lock()
      .unwrap()
      .remove_detectable_by_name(payload.name.clone());

    let local_detectables = get_local_detectables();

    // Remove the detectable from the local file
    let new_detectables: Vec<DetectableActivity> = local_detectables
      .into_iter()
      .filter(|d| d.name != payload.name)
      .collect();

    // Write back to file
    let path = custom_detectables_path();

    std::fs::write(
      path,
      serde_json::to_string(&new_detectables).unwrap_or_default(),
    )
    .unwrap_or_default();
  });

  if with_config(|c| c.streamer_mode_detection.unwrap_or(false)) {
    server
      .lock()
      .unwrap()
      .on_process_scan_complete(move |state| {
        if !OBS_OPEN.load(Ordering::Relaxed) && state.obs_open {
          OBS_OPEN.store(true, Ordering::Relaxed);
          win.emit("streamer_mode_toggle", true).unwrap_or_default();
        }

        if OBS_OPEN.load(Ordering::Relaxed) && !state.obs_open {
          OBS_OPEN.store(false, Ordering::Relaxed);
          win.emit("streamer_mode_toggle", false).unwrap_or_default();
        }
      });
  }

  if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
    server.lock().unwrap().start();
  })) {
    log!("RPC server start panicked: {:?}", e);
    return;
  }

  // Add any local custom detectables
  server
    .lock()
    .unwrap()
    .append_detectables(get_local_detectables());

  loop {
    std::thread::park();
  }
}

fn blank_activity() -> DetectableActivity {
  serde_json::from_str::<DetectableActivity>(
    r#"
  {
    "bot_public": true,
    "bot_require_code_grant": false,
    "description": "",
    "executables": [],
    "name": "",
    "flags": 0,
    "hook": true,
    "id": "1337",
    "summary": "",
    "type": 1
  }
  "#,
  )
  .unwrap()
}

#[tauri::command(async)]
pub fn get_windows() -> Vec<Window> {
  let conn = window_titles::Connection::new().expect("Failed to connect to window titles");
  let titles = conn.window_titles().unwrap_or_default();
  if titles.is_empty() {
    return Vec::new();
  }
  // Only process names are displayed. Skip command lines, environment,
  // CPU, memory and disk counters for unrelated processes.
  let pids: Vec<_> = titles.iter().map(|w| Pid::from_u32(w.pid)).collect();
  let mut system = System::new();
  system.refresh_processes_specifics(
    ProcessesToUpdate::Some(&pids),
    false,
    ProcessRefreshKind::nothing(),
  );

  let windows: Vec<Window> = titles
    .into_iter()
    .map(|w| {
      let proc = system.process(sysinfo::Pid::from_u32(w.pid));
      let process_name = if let Some(proc) = proc {
        proc.name().to_string_lossy().to_string()
      } else {
        format!("Unknown ({})", w.pid)
      };

      Window {
        title: w.title,
        pid: w.pid,
        process_name,
      }
    })
    .collect();

  windows
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn public_catalog_preserves_every_matchable_entry_in_order() {
    let inert = r#"{"id":"0","hook":false,"name":"launcher","executables":[{"is_launcher":true,"name":"a.exe","os":"win32"}]}"#;
    let mixed = r#"{"id":"1","name":"Édition 🦀","hook":true,"executables":[{"is_launcher":true,"name":"a.exe","os":"win32"},{"is_launcher":false,"name":">java","os":"win32","arguments":"game.main"}]}"#;
    let second = r#"{"id":"2","name":"Two","hook":false,"executables":[{"is_launcher":false,"name":"b","os":"linux"}]}"#;
    let input = format!(
      "[{}{mixed},{{\"executables\":null}},{{\"executables\":[]}},{{}},{second}]",
      format!("{inert},").repeat(2048)
    );
    let output = scan_catalog(input.as_bytes()).unwrap();
    assert_eq!(output, format!("[{mixed},{second}]"));
    let entries: Vec<DetectableActivity> = serde_json::from_str(&output).unwrap();
    assert_eq!(
      entries[0].executables.as_ref().unwrap()[1]
        .arguments
        .as_deref(),
      Some("game.main")
    );
    assert_eq!(scan_catalog(b"[]".as_slice()).unwrap(), "[]");
    assert!(scan_catalog(b"[{}] trailing".as_slice()).is_err());
    assert!(scan_catalog(b"[".as_slice()).is_err());
    println!(
      "synthetic RPC catalog bytes {} -> {}",
      input.len(),
      output.len()
    );
  }
}
