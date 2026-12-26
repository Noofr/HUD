use hud_core::config::{Launch, Term};
use hud_core::agents::{Agents, Cli};
use hud_core::features::launch::{inside, open_path, resume_command, resume_local, Launcher, Os};
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Default)]
struct Fake {
    found: HashMap<String, PathBuf>,
    ran: Mutex<Vec<(Vec<String>, PathBuf)>>,
    opened: Mutex<Vec<PathBuf>>,
    apps: Vec<&'static str>,
    saved: Mutex<Vec<String>>,
    /// What `run` prints.
    output: String,
}
impl Launcher for Fake {
    fn which(&self, name: &str) -> Option<PathBuf> {
        self.found.get(name).cloned()
    }
    fn spawn(&self, cmd: &[String], cwd: &Path) -> io::Result<()> {
        self.ran.lock().unwrap().push((cmd.to_vec(), cwd.to_path_buf()));
        Ok(())
    }
    fn open(&self, path: &Path) -> io::Result<()> {
        self.opened.lock().unwrap().push(path.to_path_buf());
        Ok(())
    }
    fn run(&self, cmd: &[String]) -> io::Result<String> {
        self.ran.lock().unwrap().push((cmd.to_vec(), PathBuf::new()));
        Ok(self.output.clone())
    }
    fn app(&self, name: &str) -> bool {
        self.apps.contains(&name)
    }
    fn save(&self, _: &Path, text: &str) -> io::Result<()> {
        self.saved.lock().unwrap().push(text.into());
        Ok(())
    }
}

fn cli(agent: &str) -> Cli {
    Agents::default().find(agent).unwrap().cli(SID).unwrap()
}

const SID: &str = "0a1b2c3d-1111-2222-3333-444455556666";

#[test]
fn resume_known_session_runs_claude_with_separate_args() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().into_owned();
    let mut f = Fake::default();
    f.found.insert("wt".into(), "C:/bin/wt.exe".into());
    f.found.insert("claude".into(), "C:/bin/claude.exe".into());
    resume_local(&cli("claude"), Some(&cwd), &Launch::default(), Os::Windows, &f).unwrap();
    let ran = f.ran.lock().unwrap();
    let want: Vec<String> = ["C:/bin/wt.exe", "-d", &cwd, "C:/bin/claude.exe", "--resume", SID].iter().map(|s| s.to_string()).collect();
    assert_eq!(ran.as_slice(), &[(want, PathBuf::from(&cwd))]);
}

/// Windows Terminal reads a bare `;` as the start of another command.
#[test]
fn a_semicolon_in_the_folder_is_escaped_for_wt() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("a;b");
    std::fs::create_dir(&cwd).unwrap();
    let cwd = cwd.to_string_lossy().into_owned();
    let mut f = Fake::default();
    f.found.insert("wt".into(), "C:/bin/wt.exe".into());
    resume_local(&cli("claude"), Some(&cwd), &Launch::default(), Os::Windows, &f).unwrap();
    assert_eq!(f.ran.lock().unwrap()[0].0[2], cwd.replace(';', "\\;"));
}

#[test]
fn resume_without_wt() {
    let f = Fake::default();
    assert_eq!(resume_command(&cli("claude"), "/x", &f), ["claude", "--resume", SID]);
    assert_eq!(resume_command(&cli("codex"), "/x", &f), ["codex", "resume", SID]);
}

#[test]
fn resume_refuses_unknown_or_missing_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let gone = tmp.path().join("gone").to_string_lossy().into_owned();
    let f = Fake::default();
    let resume = |cwd| resume_local(&cli("codex"), cwd, &Launch::default(), Os::Windows, &f);
    assert_eq!(resume(Some(&gone)), Err("Its project folder is no longer there".into()));
    assert_eq!(resume(None), Err("Its project folder is not known".into()));
    assert_eq!(resume(Some("")), Err("Its project folder is not known".into()));
    assert!(f.ran.lock().unwrap().is_empty());
}

#[test]
fn open_only_inside_known_project() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp.path().join("work").join("p");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("a.py"), "x").unwrap();
    std::fs::create_dir_all(tmp.path().join("work").join("p2")).unwrap();
    let roots = HashSet::from([proj.to_string_lossy().into_owned()]);
    let f = Fake::default();
    let s = |p: &Path| p.to_string_lossy().into_owned();
    assert!(open_path(&s(&proj), &roots, &f));
    assert!(open_path(&s(&proj.join("a.py")), &roots, &f));
    assert!(!open_path(&s(tmp.path()), &roots, &f));
    assert!(!open_path(&s(&proj.join("..").join("p2")), &roots, &f));
    assert!(!open_path(&s(&tmp.path().join("work").join("p2")), &roots, &f));
    assert!(!open_path(&s(&proj.join("missing.txt")), &roots, &f));
    assert!(!inside("", &roots));
    assert_eq!(f.opened.lock().unwrap().len(), 2);
}

#[test]
fn which_finds_a_harmless_program() {
    if cfg!(unix) {
        assert!(hud_core::features::launch::SystemLauncher.which("sh").is_some());
        assert!(hud_core::features::launch::SystemLauncher.which("definitely-not-a-program-xyz").is_none());
    }
}

fn touch(p: &Path, body: &str) {
    std::fs::write(p, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn exts() -> Vec<String> {
    [".COM", ".EXE", ".BAT", ".CMD"].iter().map(|s| s.to_string()).collect()
}

#[cfg(not(target_os = "linux"))]   // needs a disk that takes `.CMD` for `.cmd`
#[test]
fn windows_search_skips_extensionless_shim() {
    let d = tempfile::tempdir().unwrap();
    touch(&d.path().join("claude"), "#!/bin/sh");
    touch(&d.path().join("claude.cmd"), "");
    let dirs = [d.path().to_path_buf()];
    let found = hud_core::features::launch::search("claude", &dirs, Some(&exts())).unwrap();
    // macOS filesystems are case-insensitive, so compare the name case-insensitively
    assert_eq!(found.file_name().unwrap().to_string_lossy().to_lowercase(), "claude.cmd");
}

#[cfg(not(target_os = "linux"))]   // needs a disk that takes `.CMD` for `.cmd`
#[test]
fn windows_search_extension_case_insensitive() {
    let d = tempfile::tempdir().unwrap();
    touch(&d.path().join("tool.cmd"), "");
    let dirs = [d.path().to_path_buf()];
    // bare name already ends with a PATHEXT extension (different case) -> used as is
    assert_eq!(hud_core::features::launch::search("tool.CMD", &dirs, Some(&exts())).map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase()), Some("tool.cmd".into()));
    // lowercase pathext entries match uppercase files
    touch(&d.path().join("x.EXE"), "");
    let lower: Vec<String> = vec![".exe".into()];
    assert!(hud_core::features::launch::search("x.EXE", &dirs, Some(&lower)).is_some());
    assert!(hud_core::features::launch::search("x", &dirs, Some(&lower)).is_some() || cfg!(unix));
}

#[test]
fn windows_search_bare_name_with_extension() {
    let d = tempfile::tempdir().unwrap();
    touch(&d.path().join("a.cmd"), "");
    touch(&d.path().join("a.cmd.exe"), "");
    let dirs = [d.path().to_path_buf()];
    assert_eq!(hud_core::features::launch::search("a.cmd", &dirs, Some(&exts())), Some(d.path().join("a.cmd")));
}

fn local(cwd: &str, t: Term, os: Os, found: &[&str], apps: &[&'static str]) -> (Result<(), String>, Fake) {
    let mut f = Fake { apps: apps.to_vec(), ..Fake::default() };
    for n in found.iter().chain(&["claude"]) {
        f.found.insert(n.to_string(), format!("/bin/{n}").into());
    }
    let cfg = Launch { terminal: t, custom: "my -e {cmd}".into(), ..Launch::default() };
    (resume_local(&cli("claude"), Some(cwd), &cfg, os, &f), f)
}

#[cfg(unix)]
#[test]
fn local_resume_opens_a_terminal_in_the_folder_on_mac_and_linux() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().into_owned();
    let line = format!("cd '{cwd}' && '/bin/claude' --resume {SID}");
    type Names = &'static [&'static str];
    let cases: [(Term, Os, Names, Names, Names); 8] = [
        (Term::Auto, Os::Mac, &["cmux", "osascript"], &["iTerm"], &["/bin/cmux", "new-workspace"]),
        (Term::Auto, Os::Mac, &["osascript"], &["iTerm", "Ghostty"], &["/bin/osascript", "-e"]),
        (Term::Auto, Os::Mac, &["osascript"], &["Ghostty", "Warp"], &["/usr/bin/open", "-na", "Ghostty", "--args", "-e", "/bin/sh", "-c"]),
        (Term::Auto, Os::Mac, &["osascript"], &["kitty", "Alacritty"], &["/usr/bin/open", "-na", "kitty", "--args", "/bin/sh", "-c"]),
        (Term::Auto, Os::Mac, &["osascript"], &[], &["/bin/osascript", "-e"]),
        (Term::Auto, Os::Other, &["alacritty"], &[], &["/bin/alacritty", "-e", "/bin/sh", "-c"]),
        (Term::Ghostty, Os::Other, &["ghostty"], &[], &["/bin/ghostty", "-e", "/bin/sh", "-c"]),
        (Term::Custom, Os::Mac, &[], &[], &["my", "-e", "/bin/sh", "-c"]),
    ];
    for (t, os, found, apps, want) in cases {
        let (r, f) = local(&cwd, t, os, found, apps);
        assert_eq!(r, Ok(()), "{want:?}");
        let ran = f.ran.lock().unwrap();
        assert_eq!(ran[0].0[..want.len()], *want);
        assert!(ran[0].0.last().unwrap().contains("--resume"), "{ran:?}");
    }
    let (_, f) = local(&cwd, Term::Cmux, Os::Mac, &["cmux"], &[]);
    assert_eq!(f.ran.lock().unwrap()[0].0.last(), Some(&line));
    let (r, f) = local(&cwd, Term::Warp, Os::Mac, &[], &["Warp"]);
    assert_eq!(r, Ok(()));
    assert!(f.saved.lock().unwrap()[0].contains(&format!("exec: \"{line}\"")));
    assert!(f.ran.lock().unwrap()[0].0[1].starts_with("warp://launch/"));
}

#[test]
fn local_resume_without_the_terminal_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().to_string_lossy().into_owned();
    for (t, os) in [(Term::Auto, Os::Other), (Term::Ghostty, Os::Mac), (Term::Warp, Os::Mac)] {
        let (r, f) = local(&cwd, t, os, &[], &[]);
        assert!(r.is_err(), "{t:?}");
        assert!(f.ran.lock().unwrap().is_empty());
    }
}

#[cfg(unix)]
#[test]
fn a_finished_program_leaves_no_dead_child_behind() {
    let dead = || {
        let out = std::process::Command::new("ps").args(["-axo", "ppid=,stat=,comm="]).output().unwrap();
        let me = std::process::id().to_string();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| {
                let mut w = l.split_whitespace();
                w.next() == Some(me.as_str()) && w.next().is_some_and(|s| s.starts_with('Z'))
            })
            .count()
    };
    let before = dead();
    hud_core::features::launch::Launcher::spawn(&hud_core::features::launch::SystemLauncher, &["true".to_string()], std::path::Path::new("/")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700)); // until it has ended
    let mut left = 100;
    while dead() > before {
        left -= 1;
        assert!(left > 0, "it stays behind as a dead child");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
