//! Copies an add-on out of a zip file or folder into a folder of ours, and refuses what does not belong in one.

use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

const MAX_FILES: usize = 200;
const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_DEPTH: usize = 8;
const MANIFEST: &str = "module.json";

/// Whether a file or folder may have this name on both Windows and the Mac.
pub(super) fn plain_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || stem.strip_prefix("com").or_else(|| stem.strip_prefix("lpt")).is_some_and(|n| n.chars().count() == 1 && !n.starts_with(|c: char| c.is_ascii_alphabetic()));
    (1..=100).contains(&name.len())
        && !device
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
}

/// Files for the owner's own tools, such as `.git`; the Mac puts `__MACOSX` into its zip files.
fn hidden(name: &str) -> bool {
    (name.starts_with('.') && name != "." && name != "..") || name == "__MACOSX"
}

struct Copy<'a> {
    to: &'a Path,
    seen: HashSet<String>,
    bytes: u64,
}

impl Copy<'_> {
    /// `path` is inside the add-on, with `/` between its parts.
    fn file(&mut self, path: &str, from: impl Read) -> Result<(), String> {
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() > MAX_DEPTH || !parts.iter().all(|p| plain_name(p)) {
            return Err(format!("It holds a file with a name that is not allowed: {}", path.escape_debug()));
        }
        // one file on Windows and the Mac, two elsewhere
        if !self.seen.insert(path.to_lowercase()) {
            return Err(format!("It holds {path} twice."));
        }
        if self.seen.len() > MAX_FILES {
            return Err(format!("It has more than {MAX_FILES} files."));
        }
        let failed = |e: std::io::Error| format!("{path} could not be copied: {e}");
        let to = parts.iter().fold(self.to.to_path_buf(), |p, part| p.join(part));
        fs::create_dir_all(to.parent().unwrap_or(self.to)).map_err(failed)?;
        let mut file = fs::File::options().write(true).create_new(true).open(&to).map_err(failed)?;
        // counted here: what a zip file says about its sizes may be wrong
        self.bytes += std::io::copy(&mut from.take(MAX_BYTES - self.bytes + 1), &mut file).map_err(failed)?;
        if self.bytes > MAX_BYTES {
            return Err("It is larger than 5 MB.".into());
        }
        Ok(())
    }
}

/// Fills the new folder `to`, or leaves nothing behind.
fn into(to: &Path, fill: impl FnOnce(&mut Copy) -> Result<(), String>) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("No folder could be made for it: {e}"))?;
    let _ = crate::platform::tighten(to);
    let done = fill(&mut Copy { to, seen: HashSet::new(), bytes: 0 });
    if done.is_err() {
        let _ = fs::remove_dir_all(to);
    }
    done
}

/// The folder in a zip file that holds the add-on, ending in `/` unless it is the outermost: `inside`, or `inside` in
/// the one folder that zip files often start with.
fn base(names: &[String], inside: &str) -> Result<String, String> {
    let inside = if inside.is_empty() { String::new() } else { format!("{inside}/") };
    let wanted = format!("{inside}{MANIFEST}");
    if names.contains(&wanted) {
        return Ok(inside);
    }
    let mut outer = names.iter().filter_map(|n| n.split_once('/').filter(|(first, rest)| !hidden(first) && *rest == wanted).map(|(first, _)| first));
    match (outer.next(), outer.next()) {
        (Some(first), None) => Ok(format!("{first}/{inside}")),
        (Some(_), Some(_)) => Err("There is more than one add-on in it. Name the folder of the one you want.".into()),
        (None, _) => Err("There is no add-on in it: no module.json was found.".into()),
    }
}

/// `inside`: the add-on's folder in the zip file, empty for the outermost.
pub fn zip(bytes: &[u8], inside: &str, to: &Path) -> Result<(), String> {
    let broken = |e: zip::result::ZipError| format!("The zip file cannot be read: {e}");
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(broken)?;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        names.push(archive.by_index_raw(i).map_err(broken)?.name().map_err(broken)?.into_owned());
    }
    let base = base(&names, inside)?;
    into(to, |copy| {
        for (i, name) in names.iter().enumerate() {
            let Some(path) = name.strip_prefix(&base).filter(|p| !p.is_empty() && !p.ends_with('/') && !p.split('/').any(hidden)) else { continue };
            let file = archive.by_index(i).map_err(broken)?;
            if file.is_symlink() {
                return Err(format!("It holds a link: {}", path.escape_debug()));
            }
            copy.file(path, file)?;
        }
        Ok(())
    })
}

pub fn folder(from: &Path, to: &Path) -> Result<(), String> {
    if !from.join(MANIFEST).is_file() {
        return Err("There is no add-on in that folder: no module.json was found.".into());
    }
    into(to, |copy| walk(copy, from, ""))
}

fn walk(copy: &mut Copy, dir: &Path, path: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("The folder cannot be read: {e}");
    let mut entries = fs::read_dir(dir).map_err(failed)?.collect::<Result<Vec<_>, _>>().map_err(failed)?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if hidden(&name) {
            continue;
        }
        let (kind, path) = (e.file_type().map_err(failed)?, if path.is_empty() { name } else { format!("{path}/{name}") });
        if !kind.is_dir() && !kind.is_file() {
            return Err(format!("It holds a link: {path}")); // or a pipe, which would never end
        } else if kind.is_dir() {
            if path.split('/').count() >= MAX_DEPTH {
                return Err(format!("Its folders are too deep: {path}"));
            }
            walk(copy, &e.path(), &path)?;
        } else {
            copy.file(&path, fs::File::open(e.path()).map_err(failed)?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    pub fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            z.start_file(*name, SimpleFileOptions::default()).unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn files(dir: &Path) -> Vec<String> {
        fn go(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                if e.path().is_dir() {
                    go(root, &e.path(), out);
                } else {
                    out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        go(dir, dir, &mut out);
        out.sort();
        out
    }

    /// The error, once it is sure that nothing is left behind, inside the folder or next to it.
    fn refused(bytes: &[u8]) -> String {
        let d = tempfile::tempdir().unwrap();
        let why = zip(bytes, "", &d.path().join("a/new")).unwrap_err();
        assert_eq!(files(d.path()), [""; 0], "{why}");
        assert!(!d.path().join("a/new").exists());
        why
    }

    #[test]
    fn finds_the_addon_in_a_zip_with_one_outer_folder() {
        let d = tempfile::tempdir().unwrap();
        let bytes = zipped(&[("repo-1/readme.md", b"r"), ("repo-1/addon/module.json", b"{}"), ("repo-1/addon/img/a.png", b"p"), ("repo-1/addon2/module.json", b"{}")]);
        zip(&bytes, "addon", &d.path().join("x")).unwrap();
        assert_eq!(files(&d.path().join("x")), ["img/a.png", "module.json"]);
        assert_eq!(fs::read(d.path().join("x/img/a.png")).unwrap(), b"p");
        for (i, name) in ["module.json", "any/module.json"].into_iter().enumerate() {
            zip(&zipped(&[(name, b"{}")]), "", &d.path().join(i.to_string())).unwrap();
        }
        assert!(refused(&bytes).contains("no module.json"));
        assert!(refused(&zipped(&[("a/module.json", b"{}"), ("b/module.json", b"{}")])).contains("more than one"));
        assert!(refused(b"not a zip").contains("cannot be read"));
    }

    #[test]
    fn leaves_out_hidden_files() {
        let d = tempfile::tempdir().unwrap();
        let bytes = zipped(&[("module.json", b"{}"), (".git/config", b"x"), ("a/.env", b"x"), ("__MACOSX/._module.json", b"x"), ("a/b.js", b"x")]);
        zip(&bytes, "", &d.path().join("x")).unwrap();
        assert_eq!(files(&d.path().join("x")), ["a/b.js", "module.json"]);
        fs::create_dir_all(d.path().join("from/.git")).unwrap();
        for f in ["from/module.json", "from/.git/config", "from/b.js"] {
            fs::write(d.path().join(f), "x").unwrap();
        }
        folder(&d.path().join("from"), &d.path().join("y")).unwrap();
        assert_eq!(files(&d.path().join("y")), ["b.js", "module.json"]);
    }

    #[test]
    fn refuses_names_that_lead_elsewhere() {
        for name in [
            "../x", "a/../../x", "a/..", "./x", "/etc/x", "C:x", "C:/x", "a\\..\\..\\b", "\\\\host\\x", "a//b", "x:stream", "nul", "a/CON.txt", "com1.js", "lpt\u{b9}", "x.", "x ",
            "a\u{0}b", "a\nb", "a/b/c/d/e/f/g/h/i",
        ] {
            assert!(refused(&zipped(&[("module.json", b"{}"), (name, b"x")])).contains("not allowed"), "{name:?}");
        }
        assert!(refused(&zipped(&[("module.json", b"{}"), (&"n".repeat(101), b"x")])).contains("not allowed"));
    }

    #[test]
    fn refuses_two_names_that_differ_only_in_case() {
        assert!(refused(&zipped(&[("module.json", b"{}"), ("a.js", b"1"), ("A.js", b"2")])).contains("twice"));
        assert!(!refused(&zipped(&[("module.json", b"{}"), ("a", b"1"), ("a/b", b"2")])).is_empty(), "a file is not a folder");
    }

    #[test]
    fn refuses_links() {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        z.start_file("module.json", SimpleFileOptions::default()).unwrap();
        z.add_symlink("x.js", "/etc/passwd", SimpleFileOptions::default()).unwrap();
        assert!(refused(&z.finish().unwrap().into_inner()).contains("link"));
    }

    #[test]
    fn refuses_what_is_too_large() {
        let small = zipped(&[("module.json", b"{}"), ("big", &vec![0; 6 * 1024 * 1024])]);
        assert!(small.len() < 100_000, "it looks harmless");
        assert!(refused(&small).contains("5 MB"));
        let half = vec![0; 3 * 1024 * 1024];
        assert!(refused(&zipped(&[("module.json", b"{}"), ("a", &half), ("b", &half)])).contains("5 MB"));
        let names: Vec<String> = (0..200).map(|i| format!("f{i}")).collect();
        let mut many: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        many.push(("module.json", b"{}"));
        assert!(refused(&zipped(&many)).contains("200 files"));
        zip(&zipped(&many[1..]), "", &tempfile::tempdir().unwrap().path().join("x")).unwrap();
    }
}
