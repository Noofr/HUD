fn main() {
    println!("cargo:rerun-if-env-changed=HUD_VERSION");
    // Declaring the app's commands gives each an `allow-<name>` permission, which the capability
    // grants to the shell page served from the local core (a remote origin).
    const COMMANDS: &[&str] = &["get_settings", "save_settings", "widget_rect", "move_widget", "request_view", "view_done", "view_state", "typing", "ready", "quit", "hud_log"];
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)))
        .expect("tauri build");
}
