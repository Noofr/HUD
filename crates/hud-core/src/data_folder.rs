//! Where the HUD keeps its settings. The hook program is built from this file too: both must find the same folder.
use std::path::{Path, PathBuf};

/// `~/.hud-app`, or `~/.claude-hud` for whoever had the HUD when it was called that. Both may be there: the new one counts
/// once a HUD has run in it (`hud.lock`), not because somebody made it to put a module there.
pub fn data_folder(home: &Path, dev: bool) -> PathBuf {
    let [now, before] = if dev { [".hud-app-dev", ".claude-hud-dev"] } else { [".hud-app", ".claude-hud"] }.map(|name| home.join(name));
    if before.is_dir() && !now.join("hud.lock").exists() {
        before
    } else {
        now
    }
}
