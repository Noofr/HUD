//! macOS.

pub mod player;
mod wallpaper;

pub use super::unix::*;
pub use wallpaper::wallpaper;

use super::Os;
use crate::features::media::Player;
use std::sync::Arc;

pub const OS: Os = Os::Mac;
/// This computer's name when it gives none.
pub const DEFAULT_NAME: &str = "Mac";
/// What `media.player` can be.
pub const PLAYERS: &[&str] = &["auto", "spotify", "music", "none"];
/// More folders in the home folder where projects may be (`features/setup`).
pub const PROJECT_PLACES: &[&str] = &[];
/// Folders in the home folder that the system lets a program look into only after asking the user, and other disks.
pub const ASKS_FIRST: &[&str] = &["Documents", "Desktop", "Downloads", "Library", "/Volumes"];
/// Opens a file or folder in the program that belongs to it.
pub const OPENER: &str = "open";
/// The system watches a whole tree at once.
pub const WATCHES_TREES: bool = true;

/// The music player to follow; `None` where there is none. `want` is `media.player`.
pub fn player(want: &str) -> Option<Arc<dyn Player>> {
    match want {
        "none" => None,
        "spotify" => Some(Arc::new(player::MacPlayer)),
        "music" => Some(Arc::new(player::MusicPlayer)),
        _ => Some(Arc::new(player::AutoPlayer)),
    }
}

/// Processor and graphics temperature.
pub fn temperatures() -> (Option<f64>, Option<f64>) {
    (None, None)
}

/// Claude Code's sign-in from the Keychain, read through Apple's `security` tool (the item lets that tool read it,
/// so no prompt).
pub fn stored_sign_in() -> Option<String> {
    let user = std::env::var("USER").ok();
    sign_in_questions(user.as_deref()).into_iter().find_map(|args| {
        let out = std::process::Command::new("/usr/bin/security").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })
}

/// Claude Code files its sign-in under the user's name, and one started without a user leaves a second entry that is never
/// renewed. Without a name the Keychain gives either, so the user's own is asked for first.
fn sign_in_questions(user: Option<&str>) -> Vec<Vec<&str>> {
    let any = vec!["find-generic-password", "-s", "Claude Code-credentials", "-w"];
    let own = user.filter(|u| !u.is_empty()).map(|u| [&any[..3], &["-a", u, "-w"]].concat());
    own.into_iter().chain([any]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_sign_in_is_asked_for_before_any_other() {
        let any = ["find-generic-password", "-s", "Claude Code-credentials", "-w"];
        let own = ["find-generic-password", "-s", "Claude Code-credentials", "-a", "alex", "-w"];
        assert_eq!(sign_in_questions(Some("alex")), [&own[..], &any[..]]);
        assert_eq!(sign_in_questions(Some("")), [&any[..]]);
        assert_eq!(sign_in_questions(None), [&any[..]]);
    }
}
