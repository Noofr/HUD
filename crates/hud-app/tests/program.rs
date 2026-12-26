//! The built program itself.
use hud_app::update::{starts, VERSION};
use std::path::Path;

const HUD: &str = env!("CARGO_BIN_EXE_hud-app");

#[test]
fn an_update_is_tried_before_it_replaces_anything() {
    assert!(starts(Path::new(HUD), VERSION));
    assert!(!starts(Path::new(HUD), "9.9.9"), "not the version it is said to be");
    let d = tempfile::tempdir().unwrap();
    let text = d.path().join("hud-app.exe");
    std::fs::write(&text, "not a program").unwrap();
    assert!(!starts(&text, VERSION));
}
