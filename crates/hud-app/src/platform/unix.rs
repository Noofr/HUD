//! What macOS and Linux share.

use std::fs;
use std::io;
use std::os::unix::{fs::PermissionsExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use tauri::WebviewWindow;

/// The programs in a download.
pub const EXE: &str = "hud-app";
pub const HOOK: &str = "hud-hook";

/// Makes an unpacked file a program: zip entries carry no unix mode.
pub fn make_runnable(file: &Path) -> io::Result<()> {
    fs::set_permissions(file, fs::Permissions::from_mode(0o755))
}

/// Only Windows shows a box of its own for a program that cannot be loaded.
pub fn no_error_boxes<T>(start: impl FnOnce() -> T) -> T {
    start()
}

/// Starts a program that outlives this one and the terminal it came from.
pub fn spawn(exe: &Path, args: &[String]) -> io::Result<Child> {
    let mut c = Command::new(exe);
    c.current_dir(exe.parent().unwrap_or(Path::new("/"))); // or it would hold on to the folder this one was started in
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    c.spawn()
}

/// The web view's own files.
pub fn web_folder(data: &Path) -> PathBuf {
    data.join("webview")
}

/// Why the HUD ends is in hud.log; only Windows says it too. Not on the Mac: launchd starts a HUD that failed again, so a
/// message would come back each time.
pub fn cannot_start(_why: &str) {}

/// Only Windows needs to tell this program's windows apart.
pub fn raw_window(_: &WebviewWindow) -> isize {
    0
}
