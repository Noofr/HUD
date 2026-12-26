//! Atomic writes for HUD files that contain secrets.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Publish a complete private file, atomically replacing the target if it exists.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    publish(path, bytes, |temp| crate::platform::replace(temp, path))
}

/// Publish a complete private file only if the destination does not exist.
pub(crate) fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    create_with(path, bytes, |temp| fs::hard_link(temp, path))
}

fn create_with(path: &Path, bytes: &[u8], link: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    match publish(path, bytes, link) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => {} // some drives have no hard links
        done => return done,
    }
    drop(new_file().open(path)?); // the name is ours now, so replacing it takes nobody's file
    write(path, bytes).inspect_err(|_| _ = fs::remove_file(path))
}

/// Opens only a file that does not exist yet, readable by this account alone.
fn new_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    crate::platform::owner_only(&mut options);
    options
}

/// A new file of its own name in `dir`, to be written and then put in the place of another.
pub(crate) fn temp_in(dir: &Path) -> io::Result<(PathBuf, File)> {
    loop {
        let temp = dir.join(format!(".hud-{}.tmp", uuid::Uuid::new_v4()));
        match new_file().open(&temp) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            made => return made.map(|file| (temp, file)),
        }
    }
}

/// A temporary file as old as this is written by nobody any more.
const LEFT_AFTER: Duration = Duration::from_secs(60);

/// Takes away the copies that a HUD left in `dir` when it was ended while it saved: they hold what the settings hold.
pub(crate) fn clear_leftovers(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let ours = name.to_str().is_some_and(|n| n.strip_prefix(".hud-").and_then(|n| n.strip_suffix(".tmp")).is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()));
        let age = || e.metadata().ok()?.modified().ok()?.elapsed().ok();
        if ours && age().is_some_and(|age| age > LEFT_AFTER) {
            let _ = fs::remove_file(e.path());
        }
    }
}

fn publish(path: &Path, bytes: &[u8], install: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    fs::create_dir_all(parent)?;
    let (temp, mut file) = temp_in(parent)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| install(&temp));
    let _ = fs::remove_file(&temp);
    result
}

/// Remove group and other permissions from an existing HUD file or directory.
pub fn tighten(path: &Path) {
    let _ = crate::platform::tighten(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_links(_: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// A HUD that was ended while it saved leaves a copy of the settings, pairing key and all.
    #[test]
    fn clears_what_an_ended_save_left() {
        let dir = tempfile::tempdir().unwrap();
        let old = std::time::SystemTime::now() - 2 * LEFT_AFTER;
        let (gone, stays) = (".hud-6f1f1c5e-1a53-4d8e-9a3b-0b6c1c7a1f00.tmp", ".hud-07f1f1c5-1a53-4d8e-9a3b-0b6c1c7a1f00.tmp");
        for (name, time) in [(gone, old), (stays, std::time::SystemTime::now()), (".hud-notes.tmp", old), ("config.json", old), ("mine.tmp", old)] {
            fs::write(dir.path().join(name), "x").unwrap();
            fs::File::options().write(true).open(dir.path().join(name)).unwrap().set_modified(time).unwrap();
        }
        clear_leftovers(dir.path());
        let mut left: Vec<_> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [stays, ".hud-notes.tmp", "config.json", "mine.tmp"], "one that is being written stays, and what is not ours");
    }

    #[test]
    fn creates_on_a_drive_without_hard_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        create_with(&path, b"one", no_links).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        assert_eq!(create_with(&path, b"two", no_links).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"one");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file stays behind");
    }
}
