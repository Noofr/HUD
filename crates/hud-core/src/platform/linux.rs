//! Linux, and any other system without a file of its own. What is not built yet says so.

pub mod player;

pub use super::unix::*;

use super::Os;
use crate::features::media::Player;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const OS: Os = Os::Other;
/// This computer's name when it gives none.
pub const DEFAULT_NAME: &str = "PC";
/// What `media.player` can be.
pub const PLAYERS: &[&str] = &["auto", "spotify", "none"];
/// More folders in the home folder where projects may be (`features/setup`).
pub const PROJECT_PLACES: &[&str] = &[];
/// Folders that the system lets a program look into only after asking the user.
pub const ASKS_FIRST: &[&str] = &[];
/// Opens a file or folder in the program that belongs to it.
pub const OPENER: &str = "xdg-open";
/// inotify needs one watch for every folder below the projects folders, `node_modules` and `target` too, and they run out.
pub const WATCHES_TREES: bool = false;

/// The music player to follow; `None` where there is none. `want` is `media.player`.
pub fn player(want: &str) -> Option<Arc<dyn Player>> {
    (want != "none").then(|| Arc::new(player::Mpris(want.into())) as _)
}

/// The current wallpaper image, if it is a file we can read.
pub fn wallpaper(_home: &Path) -> Option<PathBuf> {
    None
}

/// Processor and graphics temperature.
pub fn temperatures() -> (Option<f64>, Option<f64>) {
    (None, None)
}

/// Claude Code's sign-in from the system's own store; here it is only in Claude Code's file.
pub fn stored_sign_in() -> Option<String> {
    None
}
