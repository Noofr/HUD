//! Where an agent has no hooks but takes plug-ins: a file of the HUD's own, which calls the hook program.

use super::{bad, called, is_read_only, read, read_only, runs, write_atomic, Change, Hook, MARKS};
use std::io;
use std::path::Path;

const TEXT: &str = include_str!("../agents/opencode.js");
const HOOK: &str = "const HOOK = ";

/// The last line: what the lines before it add up to, so that the HUD knows its own file, whichever version wrote it, from
/// one that somebody has changed.
const SUM: &str = "// hud ";

pub(super) fn text(hook_exe: &Path) -> String {
    signed(&TEXT.replacen("__HOOK__", &serde_json::Value::from(hook_exe.display().to_string()).to_string(), 1))
}

fn signed(text: &str) -> String {
    format!("{text}{SUM}{:016x}\n", sum(text))
}

/// FNV-1a. It finds changes; it does not keep anybody from making them.
fn sum(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The hook program that a HUD's plug-in calls; `None` for a file of somebody else.
fn program(text: &str) -> Option<String> {
    let (before, _) = text.rsplit_once(SUM)?;
    if signed(before) != text {
        return None;
    }
    let line = before.lines().find_map(|l| l.strip_prefix(HOOK))?;
    serde_json::from_str(line.trim_end().trim_end_matches(';')).ok()
}

fn not_ours(file: &Path) -> String {
    format!("{} is not the HUD's, or was changed by hand", called(file))
}

pub(super) fn look(file: &Path, hook_exe: &Path) -> Hook {
    let found = match read(file) {
        Ok(found) => found,
        Err(e) => return Hook::Broken(e.to_string()),
    };
    match found.as_deref().map(|t| (t == text(hook_exe), program(t))) {
        None => Hook::Off,
        Some((true, _)) => Hook::On,
        Some((_, None)) => Hook::Broken(not_ours(file)),
        Some(_) if read_only(file) => Hook::Broken(is_read_only(file)),
        Some((_, Some(program))) => Hook::Other(program),
    }
}

/// The file is the HUD's alone, so there is nothing in it to keep a copy of.
fn done(before: Option<&str>) -> Change {
    let program = before.and_then(program);
    Change { backup: None, removed: program.map(|p| MARKS.iter().find(|m| runs(&p, m)).map_or(p.clone(), |m| (*m).into())).into_iter().collect() }
}

pub(super) fn install(file: &Path, hook_exe: &Path) -> io::Result<Change> {
    let before = read(file)?;
    if before.as_deref().is_some_and(|t| program(t).is_none()) {
        return Err(bad(&not_ours(file)));
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_atomic(file, &text(hook_exe))?;
    Ok(done(before.as_deref()))
}

/// Takes the plug-in out: any HUD's, or only that which calls `hook_exe`.
pub(super) fn uninstall(file: &Path, hook_exe: Option<&Path>) -> io::Result<Change> {
    let Some(before) = read(file)? else { return Ok(Change::default()) };
    let Some(program) = program(&before) else { return Ok(Change::default()) };
    if hook_exe.is_some_and(|exe| program != exe.display().to_string()) {
        return Ok(Change::default());
    }
    std::fs::remove_file(file)?;
    Ok(done(Some(&before)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_of_an_earlier_version_is_still_a_huds() {
        let before = signed("// An earlier one.\nconst HOOK = \"/a/hud-hook\";\n");
        assert_eq!(program(&before).as_deref(), Some("/a/hud-hook"));
        assert_eq!(program(&before.replace("/a/", "/b/")), None);
        assert_eq!(program(&format!("{before}more\n")), None);
    }
}
