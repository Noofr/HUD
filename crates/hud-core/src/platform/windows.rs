//! Windows.

pub mod player;
mod temps;

pub use temps::temperatures;

use super::Os;
use crate::features::media::Player;
use std::fs::{Metadata, OpenOptions};
use std::io;
use std::os::windows::{fs::MetadataExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

pub const OS: Os = Os::Windows;
pub const HOME_VAR: &str = "USERPROFILE";
/// This computer's name when it gives none.
pub const DEFAULT_NAME: &str = "PC";
/// What `media.player` can be; part of another program's name works too.
pub const PLAYERS: &[&str] = &["auto", "spotify", "none"];
/// More folders in the home folder where projects may be (`features/setup`).
pub const PROJECT_PLACES: &[&str] = &[r"source\repos", r"Documents\GitHub"];
/// Folders that the system lets a program look into only after asking the user.
pub const ASKS_FIRST: &[&str] = &[];
/// Opens a file or folder in the program that belongs to it.
pub const OPENER: &str = "explorer.exe";
/// The system watches a whole tree at once.
pub const WATCHES_TREES: bool = true;

const CREATE_NEW_CONSOLE: u32 = 0x10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The music player to follow; `None` where there is none. `want` is `media.player`.
pub fn player(want: &str) -> Option<Arc<dyn Player>> {
    (want != "none").then(|| Arc::new(player::WinPlayer::start_for(want)) as Arc<dyn Player>)
}

/// The current wallpaper image, if it is a file we can read.
pub fn wallpaper(home: &Path) -> Option<PathBuf> {
    let roaming = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Roaming"));
    let p = roaming.join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    p.is_file().then_some(p)
}

/// Claude Code's sign-in from the system's own store; here it is only in Claude Code's file.
pub fn stored_sign_in() -> Option<String> {
    None
}

pub fn is_executable(p: &Path) -> bool {
    // App Execution Aliases (wt.exe) are reparse points that metadata()/is_file() may reject.
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir()) || p.is_file()
}

/// The endings that make a file a program; `None` where the name alone does.
pub fn program_endings() -> Option<Vec<String>> {
    Some(std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()).split(';').map(str::to_string).collect())
}

/// Gives the program a console window of its own.
pub fn own_console(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NEW_CONSOLE);
}

/// Keeps a console window from flashing up.
pub fn no_window(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// Files opened with these options are created for this account alone. Here the user's folder already is.
pub fn owner_only(_: &mut OpenOptions) {}

/// Takes the rights of the group and of others away from an existing file or folder.
pub fn tighten(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Tells a file from another one that took its place.
pub fn file_id(meta: &Metadata) -> u64 {
    meta.creation_time()
}


/// Puts `from` in the place of `to` in one step. Windows refuses while another program has the file open, and a virus
/// scanner opens every new file for a moment: so it tries again for up to a second. "Access denied" can also mean that
/// this account may not write there, and waiting does not help that, so it is believed after a tenth of a second.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let start = std::time::Instant::now();
    loop {
        let done = std::fs::rename(from, to);
        let patience = match done.as_ref().err().and_then(io::Error::raw_os_error) {
            Some(SHARING_VIOLATION) => 1000,
            Some(ACCESS_DENIED) if in_use(to) => 1000,
            Some(ACCESS_DENIED) => 100, // or it was let go just now
            _ => return done,
        };
        if start.elapsed().as_millis() >= patience {
            return done;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Gives a folder another place on the same drive. Refused while a program has any file in it open, so this tries again
/// for up to a second as well.
pub fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
    let start = std::time::Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(ACCESS_DENIED | SHARING_VIOLATION)) && start.elapsed().as_secs() < 1 => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

const ACCESS_DENIED: i32 = 5;
const SHARING_VIOLATION: i32 = 32;

/// Whether another program holds the file open in a way that keeps it from being replaced.
fn in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000; // the right that replacing a file takes
    let open = OpenOptions::new().access_mode(DELETE).share_mode(1 | 2 | 4).open(path);
    open.is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Duration;

    /// Opens `path` the way a scanner does: others may read and write, but not replace the file.
    fn held(path: &Path) -> std::fs::File {
        OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(path)
            .unwrap()
    }

    #[test]
    fn moves_a_folder_with_a_file_that_was_open_for_a_moment() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("a"), "a").unwrap();
        let file = held(&from.join("a"));
        let scanner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(file);
        });
        move_folder(&from, &to).unwrap();
        scanner.join().unwrap();
        assert_eq!(std::fs::read(to.join("a")).unwrap(), b"a");
    }

    #[test]
    fn replaces_a_file_that_was_open_for_a_moment() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join("new"), dir.path().join("old"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&old, "old").unwrap();
        let open = held(&old);
        assert!(
            std::fs::rename(&new, &old).is_err(),
            "Windows refuses at first"
        );
        let scanner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(open);
        });
        replace(&new, &old).unwrap();
        scanner.join().unwrap();
        assert_eq!(std::fs::read(&old).unwrap(), b"new");
    }

    #[test]
    fn a_place_that_can_never_be_written_is_given_up_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (new, folder) = (dir.path().join("new"), dir.path().join("folder"));
        std::fs::write(&new, "new").unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("inside"), "kept").unwrap();
        let start = std::time::Instant::now();
        assert!(replace(&new, &folder).is_err());
        assert!(start.elapsed() < Duration::from_millis(1000)); // a tenth of a second, not the whole second
        assert_eq!(std::fs::read(folder.join("inside")).unwrap(), b"kept");
    }

    #[test]
    fn a_file_that_stays_open_is_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old) = (dir.path().join("new"), dir.path().join("old"));
        std::fs::write(&new, "new").unwrap();
        std::fs::write(&old, "old").unwrap();
        let _open = held(&old);
        assert!(replace(&new, &old).is_err());
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
    }
}
