use crate::log;

pub fn eval_js_imports(window: &tauri::WebviewWindow<crate::Runtime>, scripts: Vec<String>) {
  for script in scripts {
    match window.eval(script.as_str()) {
      Ok(r) => r,
      Err(e) => log(format!("Error evaluating import: {e}")),
    };
  }
}
