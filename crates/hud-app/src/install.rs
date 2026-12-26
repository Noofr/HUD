//! `hud-app --install`, `--uninstall` and `--start`. Installing copies the program (exe, hook, `ui/`) from the folder
//! it was unzipped into to its place in the user's own folders, makes the entries that start it, and starts it. From then
//! on the updater keeps that copy current. Neither touches the user's settings; removing also takes the
//! permission hook out of Claude Code's settings, so that Claude Code does not ask a program that is gone.
//!
//! Where things go, and how the HUD is started and stopped there, is `platform::Installed`.
use crate::platform::{self, Installed, Names, EXE, NAMES, NAMES_BEFORE};
use crate::Job;
use hud_core::config::Paths;
use hud_core::hook_setup::{self, hook_beside};
use hud_core::platform::move_folder;
use hud_core::server_info;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// So long a new HUD has to show that it has its window: a virus scanner may look at it first.
const UP_WITHIN: Duration = Duration::from_secs(60);

/// Said when a HUD that is too old to be asked goes on.
pub const RUNNING: &str = "The HUD still runs. Quit it, then try again.";

/// Runs the system's own programs, and the HUD. The tests have one that only listens.
pub trait Shell: Send + Sync {
    /// Runs it to its end. True when it went well.
    fn run(&self, program: &str, args: &[&str]) -> bool;
    /// Starts it and lets it go.
    fn start(&self, program: &Path) -> io::Result<()>;
}

pub struct System;

impl Shell for System {
    fn run(&self, program: &str, args: &[&str]) -> bool {
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        hud_core::platform::no_window(&mut c);
        c.status().is_ok_and(|s| s.success())
    }
    fn start(&self, program: &Path) -> io::Result<()> {
        platform::relaunch(program, &[]) // never the installed copy itself
    }
}

impl Installed {
    pub fn exe(&self) -> PathBuf {
        self.dir().join(self.names.exe)
    }
    pub fn hook(&self) -> PathBuf {
        hook_beside(&self.exe())
    }
}

/// The names of the installed HUD. One from when it was called Claude HUD keeps those it has, also when it is replaced: the
/// hooks in Claude Code's settings, the job and the shortcuts that start it name its files. `dir` is where one lies.
pub(crate) fn names(dir: impl Fn(&Names) -> PathBuf) -> &'static Names {
    let before = dir(&NAMES_BEFORE);
    // an install that was cut off left it beside its place
    if [beside(&before, ".old"), before].iter().any(|d| d.join(NAMES_BEFORE.exe).is_file()) {
        &NAMES_BEFORE
    } else {
        &NAMES
    }
}

/// Gone is as good as removed.
pub fn gone(done: io::Result<()>) -> Result<(), String> {
    match done {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("removing the program: {e}")),
        _ => Ok(()),
    }
}

/// Waits until the program at `exe` has ended: Windows and Linux let nobody write to one that runs. The uninstaller is
/// that very program, and does not wait for itself.
pub fn ended(exe: &Path) -> Result<(), String> {
    if std::env::current_exe().is_ok_and(|me| same_folder(&me, exe)) {
        return Ok(());
    }
    for _ in 0..40 {
        match fs::OpenOptions::new().append(true).open(exe) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(250)),
            _ => return Ok(()),
        }
    }
    Err(RUNNING.into())
}

/// Whether both are the same folder or file on disk.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b))
}

fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let r = rel.join(e.file_name());
        if e.file_type()?.is_dir() {
            walk(&e.path(), &r, out)?;
        } else {
            out.push(r);
        }
    }
    Ok(())
}

/// The files of the program in `src` and where each goes in the folder of `to`: the exe, the hook and all of `ui/`. An
/// error if `src` is not a full app folder.
fn files(src: &Path, to: &Installed) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    // the download for HUDs from before the rename has the old names
    let exe = [EXE, NAMES_BEFORE.exe].into_iter().find(|f| src.join(f).is_file()).unwrap_or(EXE);
    let programs = [PathBuf::from(exe), hook_beside(Path::new(exe))];
    for need in programs.iter().map(PathBuf::as_path).chain([Path::new("ui/index.html")]) {
        if !src.join(need).is_file() {
            return Err(format!("{} is missing next to this program. Unzip the whole download first.", need.display()));
        }
    }
    let mut ui = Vec::new();
    walk(&src.join("ui"), Path::new("ui"), &mut ui).map_err(|e| format!("reading the ui folder: {e}"))?;
    let there = [PathBuf::from(to.names.exe), hook_beside(Path::new(to.names.exe))];
    Ok(programs.into_iter().zip(there).chain(ui.into_iter().map(|f| (f.clone(), f))).collect())
}

fn beside(dest: &Path, ending: &str) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    dest.with_file_name(name)
}

/// What the installer and the updater put into the program's folder. Anything else there is the user's.
fn ours(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    let name = name.strip_suffix(".old").unwrap_or(&name);
    name == "ui" || [&NAMES, &NAMES_BEFORE].iter().any(|n| name == n.exe || hook_beside(Path::new(n.exe)) == Path::new(name))
}

/// Moves what is not the program's from the folder of the version before into the installed one.
fn keep(old: &Path, dest: &Path) {
    for e in fs::read_dir(old).into_iter().flatten().flatten().filter(|e| !ours(&e.file_name())) {
        let _ = fs::rename(e.path(), dest.join(e.file_name()));
    }
}

/// Copies the files into a folder beside `dest`, then swaps it in. The folder with the version from before, when there was
/// one, is the answer.
fn swap(src: &Path, files: &[(PathBuf, PathBuf)], dest: &Path) -> Result<Option<PathBuf>, String> {
    let (new, old) = (beside(dest, ".new"), beside(dest, ".old"));
    let _ = fs::remove_dir_all(&new);
    keep(&old, dest); // an install that was cut off had not got that far
    let _ = fs::remove_dir_all(&old);
    let copied = files.iter().try_for_each(|(from, to)| {
        let target = new.join(to);
        fs::create_dir_all(target.parent().unwrap_or(&new))?;
        fs::copy(src.join(from), &target).map(|_| ())
    });
    let copied = copied.and_then(|()| files[..2].iter().try_for_each(|(_, program)| platform::make_runnable(&new.join(program))));
    let failed = |what: &str, e: io::Error| {
        let _ = fs::remove_dir_all(&new);
        Err(format!("{what}: {e}"))
    };
    if let Err(e) = copied {
        return failed(&format!("copying the program to {}", dest.display()), e);
    }
    let had = dest.exists();
    if had {
        // a virus scanner may still read what was just written, so these moves try again for a moment
        if let Err(e) = move_folder(dest, &old) {
            return failed("replacing the old version", e);
        }
    }
    if let Err(e) = move_folder(&new, dest) {
        if had {
            let _ = move_folder(&old, dest);
        }
        return failed("moving the new version into place", e);
    }
    Ok(had.then_some(old))
}

/// Moves the new version out again and the one from before, when there was one, back. False when the new one is held.
fn put_back(dest: &Path, old: Option<&Path>) -> bool {
    let new = beside(dest, ".new");
    let _ = fs::remove_dir_all(&new);
    if move_folder(dest, &new).is_err() {
        return false;
    }
    if old.is_some_and(|old| move_folder(old, dest).is_err()) {
        let _ = move_folder(&new, dest);
        return false;
    }
    let _ = fs::remove_dir_all(&new);
    true
}

/// Installs the program in `src`, or replaces the installed one with it. `quit` asks a running HUD to end, `runs` says
/// whether one still answers, `up` waits for the new one and says whether it got its window. True when none was
/// installed before.
pub fn install(to: &Installed, src: &Path, mut quit: impl FnMut(), runs: impl FnOnce() -> bool, up: impl FnOnce() -> bool) -> Result<bool, String> {
    let dest = to.dir();
    if same_folder(src, &dest) {
        return Err("This is the installed copy already. To install a new version, run the downloaded one.".into());
    }
    let files = files(src, to)?;
    // one that was cut off between its two moves left the version from before beside its place
    if !dest.exists() {
        let _ = move_folder(&beside(&dest, ".old"), &dest);
    }
    let first = !to.exe().exists();
    quit();
    // it was asked to end: whatever keeps the files from being replaced, it must run again
    to.stop().inspect_err(|_| {
        if !first {
            let _ = to.start();
        }
    })?;
    if runs() {
        return Err(RUNNING.into());
    }
    let old = swap(src, &files, &dest).inspect_err(|_| {
        if !first {
            let _ = to.start();
        }
    })?;
    let why = match to.enter(first).and_then(|()| to.start()) {
        Err(e) if first => e,
        Err(e) => format!("The new version did not start. {e}"),
        Ok(()) => {
            let came = up();
            if came || first {
                if let Some(old) = old {
                    keep(&old, &dest);
                    let _ = fs::remove_dir_all(&old);
                }
                // a first one stays: it may only be slow, and there is no other
                return if came {
                    Ok(first)
                } else {
                    Err("It is installed, but its window did not appear within a minute. hud.log may say why.".into())
                };
            }
            "The new version did not show its window within a minute (hud.log may say why).".into()
        }
    };
    quit(); // it may run after all
    if to.stop().is_err() || !put_back(&dest, old.as_deref()) {
        return Err(format!("{why} It could not be taken out again: end the HUD, then run the install again."));
    }
    if first {
        let _ = to.leave();
        return Err(format!("Nothing was installed. {why}"));
    }
    Err(match to.enter(false).and_then(|()| to.start()) {
        Ok(()) => format!("{why} So the one from before is back and was started."),
        Err(e) => format!("{why} The one from before is back, but did not start: {e}"),
    })
}

/// Where a HUD says that it has its window.
fn window_mark(paths: &Paths) -> PathBuf {
    paths.data.join("window")
}

/// Called by the HUD once its window is there: it keeps a copy of what tells where it answers, so a mark from an earlier
/// run does not count.
pub fn has_window(paths: &Paths) {
    let _ = fs::copy(&paths.server_info, window_mark(paths));
}

/// Waits until the HUD that answers has its window.
async fn came_up(paths: &Paths, within: Duration) -> bool {
    let end = Instant::now() + within;
    loop {
        let marked = fs::read(window_mark(paths)).is_ok_and(|m| fs::read(&paths.server_info).is_ok_and(|s| s == m));
        if marked && server_info::already_running(&paths.server_info).await {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Removes the program and its entries, and first its hooks in the settings of the agents under `home`.
pub fn uninstall(from: &Installed, home: &Path, quit: impl FnOnce(), runs: impl FnOnce() -> bool) -> Result<(), String> {
    hook_setup::uninstall_everywhere(home, &from.hook())
        .map_err(|e| format!("The program was not removed: its hook cannot be taken out of the settings of an agent. {e}"))?;
    quit();
    from.stop()?;
    if runs() {
        return Err(RUNNING.into());
    }
    from.leave()?;
    // what an install that was cut off left behind; before the program, so that the folder around them can go too
    for ending in [".new", ".old"] {
        clear(&beside(&from.dir(), ending))?;
    }
    from.clear()
}

/// Removes the program from its folder, and the folder when nothing else is in it.
pub(crate) fn clear(dir: &Path) -> Result<(), String> {
    let names = match fs::read_dir(dir) {
        Ok(all) => all.flatten().filter(|e| ours(&e.file_name())),
        Err(e) => return gone(Err(e)),
    };
    for e in names {
        gone(if e.path().is_dir() { fs::remove_dir_all(e.path()) } else { fs::remove_file(e.path()) })?;
    }
    // Windows keeps the folder of a program that has not quite ended
    for _ in 0..40 {
        if fs::remove_dir(dir).is_ok() || fs::read_dir(dir).map_or(true, |mut left| left.next().is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

pub fn start(hud: &Installed) -> Result<(), String> {
    if !hud.exe().is_file() {
        return Err("It is not installed. Run --install from the download.".into());
    }
    hud.start()
}

/// Has the installed HUD open its setup window, and starts it first if it does not run.
pub fn open_setup(hud: &Installed, paths: &Paths) -> Result<(), String> {
    start(hud)?;
    show_setup(paths)
}

/// Has the running HUD open its setup window, for about a minute at most: one that has just been started refuses at first,
/// and on a slow computer the window takes longer than an answer may.
pub fn show_setup(paths: &Paths) -> Result<(), String> {
    let end = Instant::now() + UP_WITHIN;
    tauri::async_runtime::block_on(async {
        loop {
            match server_info::act(&paths.server_info, "setup/window", serde_json::json!({"on": true})).await {
                Err(_) if Instant::now() < end => tokio::time::sleep(Duration::from_millis(250)).await,
                done => return done,
            }
        }
    })
}

/// Asks the running HUD to end until it has: one that has just been started refuses at first. One that is too old to know
/// the question goes on.
fn quit(paths: &Paths) {
    tauri::async_runtime::block_on(async {
        for _ in 0..40 {
            if !server_info::already_running(&paths.server_info).await {
                return;
            }
            let _ = server_info::act(&paths.server_info, "setup/quit", serde_json::json!({})).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
}

/// What to say after an install. `known`: there were settings already; `hooked`: the permission hook is in place.
fn installed_text(first: bool, known: bool, hooked: bool) -> &'static str {
    match (first, known, hooked) {
        (true, false, _) => "HUD is installed and starts when you sign in. A window opens now to set it up.",
        (true, true, true) => "HUD is installed with your settings from before, and starts when you sign in.",
        // removing took the hook out, and settings alone do not bring it back
        (true, true, false) => "HUD is installed with your settings from before, and starts when you sign in. The permission hook is not set up: add it under Setup, when you edit the dashboard.",
        (false, _, _) => "HUD is replaced with this version and runs again.",
    }
}

fn run(job: Job) -> Result<String, String> {
    let (hud, home) = (Installed::mine()?, hud_core::machine::home().map_err(|e| e.to_string())?);
    let paths = Paths::live(&home);
    let quit = || quit(&paths);
    let runs = || tauri::async_runtime::block_on(server_info::already_running(&paths.server_info));
    if matches!(job, Job::Install | Job::Start) {
        platform::screen()?; // before the HUD that runs is stopped
    }
    match job {
        Job::Install => {
            let (exe, known) = (std::env::current_exe().map_err(|e| e.to_string())?, paths.config.exists());
            let up = || tauri::async_runtime::block_on(came_up(&paths, UP_WITHIN));
            let first = install(&hud, exe.parent().unwrap_or(Path::new(".")), quit, runs, up)
                .map_err(|e| e.replace("hud.log", &paths.hud_log.display().to_string()))?;
            let hooked = hook_setup::on_anywhere(&home, &hud.hook());
            Ok(installed_text(first, known, hooked).into())
        }
        Job::Uninstall => uninstall(&hud, &home, quit, runs)
            .map(|()| format!("HUD is removed. Your settings stay in {}; delete that folder if you do not need them.", paths.data.display())),
        Job::Start => start(&hud).map(|()| "HUD runs.".into()),
        Job::Version => Ok(crate::update::VERSION.into()),
    }
}

/// Does the job and says how it went; the program's exit code.
pub fn cli(job: Job) -> i32 {
    let done = run(job);
    let text = match &done {
        Ok(text) => text.clone(),
        Err(e) => format!("HUD: {e}"),
    };
    // only the app in Applications starts it this way, and that has nowhere to write to
    platform::say(&text, done.is_err() && job == Job::Start);
    i32::from(done.is_err())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::platform::HOOK;
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};

    /// Writes down what it is asked to run. `launchctl print` succeeds while the job is loaded, as the real one does.
    #[derive(Default, Clone)]
    pub struct Heard(pub Arc<Mutex<State>>);

    #[derive(Default)]
    pub struct State {
        said: Vec<String>,
        loaded: bool,
        /// So often the HUD does not start.
        refuse: usize,
    }

    impl Heard {
        pub fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap().said)
        }
        /// Was starting the HUD the last thing that happened?
        fn started(&self) -> bool {
            self.take().last().is_some_and(|l| l.starts_with("start ") || l.starts_with("launchctl bootstrap "))
        }
    }

    impl State {
        fn starts(&mut self) -> bool {
            self.refuse = self.refuse.checked_sub(1).unwrap_or_else(|| {
                self.loaded = true;
                0
            });
            self.loaded
        }
    }

    impl Shell for Heard {
        fn run(&self, program: &str, args: &[&str]) -> bool {
            let mut h = self.0.lock().unwrap();
            if args[0] == "print" {
                return h.loaded;
            }
            let name = Path::new(program).file_name().unwrap().to_string_lossy().into_owned();
            h.said.push(format!("{name} {}", args.join(" ")));
            match args[0] {
                "bootstrap" => h.starts(),
                "bootout" => !std::mem::take(&mut h.loaded),
                _ => true,
            }
        }
        fn start(&self, program: &Path) -> io::Result<()> {
            let mut h = self.0.lock().unwrap();
            h.said.push(format!("start {}", program.file_name().unwrap().to_string_lossy()));
            h.loaded = false;
            h.starts().then_some(()).ok_or(io::ErrorKind::PermissionDenied.into())
        }
    }

    pub fn put(hud: &Installed, src: &Path) -> Result<bool, String> {
        install(hud, src, || (), || false, || true)
    }

    pub fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    pub fn download(root: &Path, version: &str) -> PathBuf {
        let src = root.join("unzipped").join(version);
        write(&src.join(EXE), version);
        write(&src.join(HOOK), "hook");
        write(&src.join("ui/index.html"), "idx");
        write(&src.join("ui/sub/a.js"), "a");
        write(&src.join("README.txt"), "not installed");
        src
    }

    /// Every file under `dir`, but not the download.
    pub fn all(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        walk(dir, Path::new(""), &mut out).unwrap();
        let mut out: Vec<String> = out.iter().map(|p| p.to_string_lossy().replace('\\', "/")).filter(|p| !p.starts_with("unzipped/")).collect();
        out.sort();
        out
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn installs_replaces_and_removes_without_a_trace() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(t.path(), Box::new(heard.clone()));
        let settings = t.path().join(".claude/settings.json");
        write(&settings, r#"{"model": "opus"}"#);
        let mut asked = 0;

        assert_eq!(install(&hud, &download(t.path(), "1"), || asked += 1, || false, || true), Ok(true));
        assert_eq!((read(&hud.dir().join(EXE)), read(&hud.dir().join("ui/sub/a.js"))), ("1".into(), "a".into()));
        assert!(!hud.dir().join("README.txt").exists());
        assert_eq!(hud.login(), Some(true), "a HUD that is gone after a restart looks broken");
        assert!(heard.started());

        // over it: files that the new version no longer has go, and the user's choice stays
        write(&hud.dir().join("ui/stale.js"), "stale");
        hud.set_login(false).unwrap();
        assert_eq!(install(&hud, &download(t.path(), "2"), || asked += 1, || false, || true), Ok(false));
        assert_eq!((read(&hud.dir().join(EXE)), hud.dir().join("ui/stale.js").exists(), hud.login()), ("2".into(), false, Some(false)));

        hook_setup::install_hook_exe(&settings, &hud.dir().join(HOOK)).unwrap();
        uninstall(&hud, t.path(), || asked += 1, || false).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&read(&settings)).unwrap(), json!({"model": "opus"}));
        assert!(all(t.path()).iter().all(|p| p.starts_with(".claude/")), "{:?}", all(t.path()));
        assert_eq!((asked, hud.login()), (3, None));
        assert!(start(&hud).unwrap_err().contains("not installed"));
        // half of it gone, or all
        uninstall(&hud, t.path(), || (), || false).unwrap();
    }

    #[test]
    fn a_failure_leaves_the_version_from_before_running() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(t.path(), Box::new(heard.clone()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let (before, src) = (all(t.path()), download(t.path(), "2"));
        heard.take();
        // vanishes after it was looked for
        assert!(install(&hud, &src, || fs::remove_file(src.join(HOOK)).unwrap(), || false, || true).is_err());
        assert_eq!((read(&hud.dir().join(EXE)), all(t.path())), ("1".into(), before.clone()));
        assert!(heard.started());
        // not a whole download: nothing is stopped for it
        assert!(install(&hud, &src, || panic!("asked to quit"), || false, || true).unwrap_err().contains(HOOK));
        assert_eq!((heard.take().len(), all(t.path())), (0, before));
        assert!(install(&hud, &hud.dir(), || panic!("asked to quit"), || false, || true).unwrap_err().contains("installed copy already"));
    }

    #[test]
    fn says_that_the_hook_is_gone_after_installing_again() {
        let again = installed_text(true, true, false);
        assert!(again.contains("settings from before") && again.ends_with("add it under Setup, when you edit the dashboard."), "{again}");
        assert!(!installed_text(true, true, true).contains("hook"));
        assert!(installed_text(true, false, false).contains("A window opens now"));
        assert!(installed_text(false, true, false).contains("is replaced"));
    }

    #[test]
    fn removes_nothing_while_claude_code_would_still_ask_it() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let settings = t.path().join(".claude/settings.json");
        write(&settings, "{ broken hud-hook");
        let before = all(t.path());
        assert!(uninstall(&hud, t.path(), || panic!("asked to quit"), || false).unwrap_err().contains("The program was not removed"));
        assert_eq!(all(t.path()), before);
        // of two hooks only this one's goes
        let theirs = json!({"hooks": [{"command": "\"/other/hud-hook\""}]});
        let of = |groups: Value| json!({"hooks": {"PermissionRequest": groups}});
        let mine = json!({"hooks": [{"command": format!("\"{}\"", hud.dir().join(HOOK).display())}]});
        write(&settings, &of(json!([mine, theirs])).to_string());
        uninstall(&hud, t.path(), || (), || false).unwrap();
        assert_eq!((serde_json::from_str::<Value>(&read(&settings)).unwrap(), hud.dir().exists()), (of(json!([theirs])), false));
    }

    #[test]
    fn a_version_that_does_not_start_gives_way_to_the_one_before() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(t.path(), Box::new(heard.clone()));
        heard.0.lock().unwrap().refuse = 1;
        let e = put(&hud, &download(t.path(), "1")).unwrap_err();
        assert!(e.starts_with("Nothing was installed.") && !e.contains("Applications"), "{e}");
        assert_eq!((all(t.path()), hud.login()), (vec![], None), "a first one leaves nothing behind");

        put(&hud, &download(t.path(), "1")).unwrap();
        let before = all(t.path());
        heard.0.lock().unwrap().refuse = 1;
        assert!(put(&hud, &download(t.path(), "2")).is_err());
        assert_eq!((read(&hud.dir().join(EXE)), all(t.path())), ("1".into(), before.clone()));
        assert!(heard.started());

        // a HUD that is too old to be asked, and that the system did not start
        assert_eq!(install(&hud, &download(t.path(), "2"), || (), || true, || true), Err(RUNNING.into()));
        assert_eq!((read(&hud.dir().join(EXE)), all(t.path())), ("1".into(), before));
        assert_eq!(uninstall(&hud, &t.path().join("nobody"), || (), || true), Err(RUNNING.into()));
        assert_eq!(read(&hud.dir().join(EXE)), "1");
    }

    #[test]
    fn a_version_that_never_gets_its_window_gives_way_to_the_one_before() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(t.path(), Box::new(heard.clone()));
        // a first one stays: it may only be slow, and there is no other
        let e = install(&hud, &download(t.path(), "1"), || (), || false, || false).unwrap_err();
        assert!(e.starts_with("It is installed, but") && e.contains("hud.log"), "{e}");
        assert_eq!((read(&hud.dir().join(EXE)), hud.login()), ("1".into(), Some(true)));

        write(&hud.dir().join("mine.txt"), "mine");
        let (before, old, mut asked) = (all(t.path()), beside(&hud.dir(), ".old"), 0);
        let e = install(&hud, &download(t.path(), "2"), || asked += 1, || false, || {
            assert_eq!((read(&hud.dir().join(EXE)), read(&old.join(EXE))), ("2".into(), "1".into()));
            assert!(heard.started());
            false
        });
        let e = e.unwrap_err();
        assert!(e.contains("the one from before is back") && e.contains("hud.log"), "{e}");
        assert_eq!((read(&hud.dir().join(EXE)), all(t.path()), asked), ("1".into(), before, 2), "the new one is asked to end too");
        assert!(heard.started());
    }

    #[test]
    fn a_hud_has_come_up_when_the_one_that_answers_has_its_window() {
        use std::io::{Read, Write};
        let t = tempfile::tempdir().unwrap();
        let mut paths = Paths::live(t.path());
        paths.server_info = t.path().join("server.json");
        let came = |paths: &Paths, ms| tauri::async_runtime::block_on(came_up(paths, Duration::from_millis(ms)));
        let hud = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        write(&paths.server_info, &json!({"port": hud.local_addr().unwrap().port(), "token": "now"}).to_string());
        std::thread::spawn(move || {
            for c in hud.incoming() {
                let mut c = c.unwrap();
                let _ = c.read(&mut [0; 4096]);
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
            }
        });
        assert!(!came(&paths, 0), "it answers, but has no window yet");
        write(&paths.data.join("window"), r#"{"port": 1, "token": "before"}"#);
        assert!(!came(&paths, 0), "that was the window of an earlier one");
        has_window(&paths);
        assert!(came(&paths, 0));
        write(&paths.server_info, r#"{"port": 1, "token": "gone"}"#);
        has_window(&paths);
        assert!(!came(&paths, 300), "it has gone");
    }

    /// On a slow computer the first setup window takes longer than an answer may.
    #[test]
    fn the_setup_window_may_take_its_time() {
        use std::io::{Read, Write};
        let t = tempfile::tempdir().unwrap();
        let mut paths = Paths::live(t.path());
        paths.server_info = t.path().join("server.json");
        let hud = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        write(&paths.server_info, &json!({"port": hud.local_addr().unwrap().port(), "token": "now"}).to_string());
        std::thread::spawn(move || {
            let mut asked = Vec::new();
            for c in hud.incoming() {
                let mut c = c.unwrap();
                let _ = c.read(&mut [0; 4096]);
                if !asked.is_empty() {
                    let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
                }
                asked.push(c); // the first one hears nothing
            }
        });
        assert_eq!(show_setup(&paths), Ok(()));
    }

    /// A HUD that has just been started answers before it can end.
    #[test]
    fn asks_a_hud_that_is_still_starting_again() {
        use std::io::{Read, Write};
        let t = tempfile::tempdir().unwrap();
        let mut paths = Paths::live(t.path());
        paths.server_info = t.path().join("server.json");
        let hud = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        write(&paths.server_info, &json!({"port": hud.local_addr().unwrap().port(), "token": "t"}).to_string());
        let answers = std::thread::spawn(move || {
            let mut asked = 0;
            while asked < 2 {
                let (mut c, _) = hud.accept().unwrap();
                let mut head = [0; 4096];
                let n = c.read(&mut head).unwrap();
                asked += usize::from(head[..n].starts_with(b"POST /api/setup/quit"));
                let status = if head.starts_with(b"POST") && asked < 2 { "400 Bad Request" } else { "200 OK" };
                write!(c, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
            }
        });
        quit(&paths);
        assert!(answers.is_finished());
        answers.join().unwrap();
    }

    #[test]
    fn a_file_of_the_users_beside_the_program_stays() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        write(&hud.dir().join("mine.txt"), "mine");
        write(&hud.dir().join("ui.old/index.html"), "the updater's");
        put(&hud, &download(t.path(), "2")).unwrap();
        assert_eq!((read(&hud.dir().join("mine.txt")), hud.dir().join("ui.old").exists()), ("mine".into(), false));
        uninstall(&hud, &t.path().join("nobody"), || (), || false).unwrap();
        assert_eq!(fs::read_dir(hud.dir()).unwrap().count(), 1);
    }

    /// What a HUD from before the rename left. Everything that starts it or asks it names its files, so a new version takes their names.
    #[test]
    fn an_install_from_before_the_name_is_replaced_and_removed_under_its_own() {
        let t = tempfile::tempdir().unwrap();
        let mut old = Installed::under(t.path(), Box::new(Heard::default()));
        old.names = &NAMES_BEFORE;
        put(&old, &download(t.path(), "1")).unwrap();
        write(&old.dir().join("ui.old/index.html"), "the updater's");
        write(&beside(&old.exe(), ".old"), "the updater's");
        let named = |p: PathBuf| p.file_stem().unwrap().to_string_lossy().into_owned();
        assert_eq!((named(old.exe()), named(old.hook())), ("claude-hud".into(), "claude-hud-hook".into()));
        let settings = t.path().join(".claude/settings.json");
        write(&settings, r#"{"model": "opus"}"#);
        hook_setup::install_hook_exe(&settings, &old.hook()).unwrap();
        old.set_login(false).unwrap();
        let asks = read(&settings);

        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        assert_eq!(hud.dir(), old.dir());
        assert_eq!(put(&hud, &download(t.path(), "2")), Ok(false), "it was there already");
        assert_eq!((read(&hud.exe()), hud.login(), read(&settings)), ("2".into(), Some(false), asks));
        assert_eq!(hook_setup::look(&settings, &hud.hook()), hook_setup::Hook::On);
        let mut names: Vec<_> = fs::read_dir(hud.dir()).unwrap().map(|e| named(e.unwrap().path())).collect();
        names.sort();
        assert_eq!(names, ["claude-hud", "claude-hud-hook", "ui"], "nothing of it twice, and no leftovers");
        // an install that was cut off between its two moves: it is still that one
        fs::rename(hud.dir(), beside(&hud.dir(), ".old")).unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        assert_eq!((hud.dir(), put(&hud, &download(t.path(), "3"))), (old.dir(), Ok(false)));

        uninstall(&hud, t.path(), || (), || false).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&read(&settings)).unwrap(), json!({"model": "opus"}));
        assert!(all(t.path()).iter().all(|p| p.starts_with(".claude/")), "{:?}", all(t.path()));
        // whoever installs again after that gets the new names
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        assert_eq!((put(&hud, &download(t.path(), "3")), named(hud.exe()), named(hud.hook())), (Ok(true), "hud-app".into(), "hud-hook".into()));
        assert_ne!(hud.dir(), old.dir());
    }

    /// Releases also carry a download under the names from before, for the updaters from before the rename.
    #[test]
    fn the_download_for_older_huds_installs_under_the_new_names_too() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        let src = download(t.path(), "1");
        let exe = src.join(NAMES_BEFORE.exe);
        fs::rename(src.join(EXE), &exe).unwrap();
        fs::rename(src.join(HOOK), hook_beside(&exe)).unwrap();
        put(&hud, &src).unwrap();
        assert_eq!((read(&hud.dir().join(EXE)), read(&hud.dir().join(HOOK))), ("1".into(), "hook".into()));
    }

    #[test]
    fn removing_takes_along_what_an_install_that_was_cut_off_left() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let (new, old) = (beside(&hud.dir(), ".new"), beside(&hud.dir(), ".old"));
        for f in [EXE, HOOK, "ui/sub/a.js"] {
            write(&new.join(f), "half");
            write(&old.join(f), "before");
        }
        write(&old.join("mine.txt"), "mine");
        uninstall(&hud, &t.path().join("nobody"), || (), || false).unwrap();
        assert_eq!((hud.dir().exists(), new.exists(), all(&old)), (false, false, vec!["mine.txt".to_string()]));
        // the next install brings back what is not the program's
        put(&hud, &download(t.path(), "1")).unwrap();
        assert_eq!((read(&hud.dir().join("mine.txt")), old.exists()), ("mine".into(), false));
    }

    #[test]
    fn the_next_install_loses_nothing_of_one_that_was_cut_off() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        write(&hud.dir().join("mine.txt"), "mine");
        let old = beside(&hud.dir(), ".old");
        // between the two moves: the version from before is all there is, and this one does not get further either
        fs::rename(hud.dir(), &old).unwrap();
        let src = download(t.path(), "2");
        assert!(install(&hud, &src, || fs::remove_file(src.join(HOOK)).unwrap(), || false, || true).is_err());
        assert_eq!((read(&hud.dir().join(EXE)), read(&hud.dir().join("mine.txt"))), ("1".into(), "mine".into()));
        // later: the new one is in place, and the user's file was not brought over yet
        write(&old.join("later.txt"), "later");
        put(&hud, &download(t.path(), "2")).unwrap();
        assert_eq!((read(&hud.dir().join("later.txt")), read(&hud.dir().join("mine.txt")), old.exists()), ("later".into(), "mine".into(), false));
    }
}
