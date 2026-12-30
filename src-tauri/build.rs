fn main() {
  if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
    // The originals are indexed PNGs. Decode once for Tauri's borrowed RGBA
    // images instead of inflating and converting the same badges on each event.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let mut badges = Vec::with_capacity(10 * 48 * 48 * 4);
    for name in ["some", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
      let path = format!("icons/notifications/{name}.png");
      println!("cargo:rerun-if-changed={path}");
      let rgba = image::open(path).unwrap().into_rgba8();
      assert_eq!(rgba.dimensions(), (48, 48));
      badges.extend_from_slice(rgba.as_raw());
    }
    std::fs::write(out.join("badges.rgba"), badges).unwrap();
  }
  tauri_build::build()
}
