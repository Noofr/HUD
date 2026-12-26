//! What macOS and Linux share.

use std::fs::{self, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

pub const HOME_VAR: &str = "HOME";

pub fn is_executable(p: &Path) -> bool {
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The endings that make a file a program; `None` where the name alone does.
pub fn program_endings() -> Option<Vec<String>> {
    None
}

/// Gives the program a console window of its own.
pub fn own_console(_: &mut Command) {}

/// Keeps a console window from flashing up.
pub fn no_window(_: &mut Command) {}

/// Files opened with these options are created for this account alone.
pub fn owner_only(options: &mut OpenOptions) {
    options.mode(0o600);
}

/// Takes the rights of the group and of others away from an existing file or folder.
pub fn tighten(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    let mode = metadata.permissions().mode();
    if (metadata.is_file() || metadata.is_dir()) && mode & 0o077 != 0 {
        fs::set_permissions(path, Permissions::from_mode(mode & !0o077))?;
    }
    Ok(())
}

/// Tells a file from another one that took its place.
pub fn file_id(meta: &Metadata) -> u64 {
    meta.ino()
}


/// Puts `from` in the place of `to` in one step.
pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// Gives a folder another place on the same drive.
pub fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}
