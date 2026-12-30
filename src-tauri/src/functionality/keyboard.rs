#[cfg(not(target_os = "macos"))]
#[cfg(feature = "hotkeys")]
use livesplit_hotkey::Hotkey;
#[cfg(feature = "hotkeys")]
#[cfg(not(target_os = "macos"))]
use livesplit_hotkey::KeyCode;
use serde::{Deserialize, Serialize};

#[cfg(feature = "hotkeys")]
#[derive(Serialize, Deserialize, Debug)]
pub struct KeybindChangedEvent {
  pub keys: Vec<KeyStruct>,
  pub key: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct KeyStruct {
  pub name: String,
  pub code: String,
}

#[cfg(feature = "hotkeys")]
#[cfg(not(target_os = "macos"))]
fn js_keycode_to_key(keycode: &str) -> Option<KeyCode> {
  match keycode {
    // TODO fix for PTT since it uses a slightly different system that doesn't differentiate
    "Control" => Some(KeyCode::ControlLeft),
    "Shift" => Some(KeyCode::ShiftLeft),
    "Alt" => Some(KeyCode::AltLeft),
    "Meta" => Some(KeyCode::MetaLeft),
    _ => {
      use std::str::FromStr;

      KeyCode::from_str(keycode).ok()
    }
  }
}

#[cfg(feature = "hotkeys")]
#[cfg(not(target_os = "macos"))]
pub fn keystructs_to_hotkey(keys: &[KeyStruct]) -> Option<Hotkey> {
  codes_to_hotkey(keys.iter().map(|k| k.code.as_str()))
}

#[cfg(all(feature = "hotkeys", not(target_os = "macos")))]
pub fn codes_to_hotkey<'a>(mut codes: impl DoubleEndedIterator<Item = &'a str>) -> Option<Hotkey> {
  use livesplit_hotkey::Modifiers;

  let key = codes.next_back().and_then(js_keycode_to_key);
  let mut modifiers = Modifiers::empty();

  if let Some(key_code) = key {
    // Everything from before the last key should be a modifier
    for code in codes {
      if let Some(modifier) = js_keycode_to_key(code) {
        match modifier {
          KeyCode::ControlLeft => modifiers.insert(Modifiers::CONTROL),
          KeyCode::ControlRight => modifiers.insert(Modifiers::CONTROL),
          KeyCode::ShiftLeft => modifiers.insert(Modifiers::SHIFT),
          KeyCode::ShiftRight => modifiers.insert(Modifiers::SHIFT),
          KeyCode::AltLeft => modifiers.insert(Modifiers::ALT),
          KeyCode::AltRight => modifiers.insert(Modifiers::ALT),
          KeyCode::MetaLeft => modifiers.insert(Modifiers::META),
          KeyCode::MetaRight => modifiers.insert(Modifiers::META),
          _ => continue,
        }
      }
    }

    return Some(Hotkey {
      key_code,
      modifiers,
    });
  }

  None
}

#[cfg(all(test, feature = "hotkeys", target_os = "windows"))]
#[test]
fn compact_and_legacy_binding_data_are_equivalent() {
  // Pure conversions of stored names. No hook or OS event is involved.
  for codes in [
    vec!["ControlRight", "Shift", "KeyA"],
    vec!["AltLeft", "F8"],
    vec!["Space"],
    vec!["Control", "UnknownTestCode"],
    vec![],
  ] {
    let old: Vec<KeyStruct> = codes
      .iter()
      .map(|&code| KeyStruct {
        code: code.into(),
        name: String::from("display"),
      })
      .collect();
    let short = codes_to_hotkey(codes.iter().copied());
    assert_eq!(keystructs_to_hotkey(&old), short);
    if codes.len() == 3 {
      let hotkey = short.unwrap();
      assert_eq!(hotkey.key_code, KeyCode::KeyA);
      assert_eq!(
        hotkey.modifiers,
        livesplit_hotkey::Modifiers::CONTROL | livesplit_hotkey::Modifiers::SHIFT
      );
    }
  }
}
