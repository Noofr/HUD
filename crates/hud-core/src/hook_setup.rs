//! Add or remove the HUD's hooks where an agent looks for them: `~/.claude/settings.json`, and
//! the files of the others that have the same form.

mod plug_in;

use crate::agents::{Agent, Agents, CLAUDE};
use crate::config::Paths;
use crate::platform::{Os, OS};
use serde_json::{json, Map, Value};
use std::io;
use std::path::{Path, PathBuf};

/// A hook command that runs one of these belongs to a HUD.
const MARKS: [&str; 3] = ["permission_hook.py", "claude-hud-hook", "hud-hook"];

/// The hook program beside the HUD's program `exe`. An installed HUD from when it was called Claude HUD keeps both names.
pub fn hook_beside(exe: &Path) -> PathBuf {
    let before = exe.file_stem().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("claude-hud"));
    exe.with_file_name(format!("{}{}", if before { "claude-hud-hook" } else { "hud-hook" }, std::env::consts::EXE_SUFFIX))
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// What an install/uninstall did: the settings backup (when a file existed) and which of our
/// hooks it replaced or removed (`permission_hook.py` is the old Python hook, `claude-hud-hook` the one from
/// before it was called HUD).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Change {
    pub backup: Option<PathBuf>,
    pub removed: Vec<String>,
}

/// Whether `command` runs the program `name`: its whole file name, at the start or at the end of a path (a script also
/// after the program that runs it), not one that only contains the letters and not a word said to another program.
fn runs(command: &str, name: &str) -> bool {
    let more = |c: char| c.is_alphanumeric() || "-_./\\".contains(c);
    command.match_indices(name).any(|(at, _)| {
        let (before, after) = (&command[..at], &command[at + name.len()..]);
        let after = after.strip_prefix(".exe").unwrap_or(after);
        (before.ends_with(['/', '\\']) || before.trim_start_matches(['"', '\'']).is_empty() || name.ends_with(".py") && before.ends_with(' ')) && !after.starts_with(more)
    })
}

/// Which HUD's hook this is, if one's.
fn mark(hook: &Value) -> Option<&'static str> {
    let command = hook.get("command")?.as_str()?;
    MARKS.iter().copied().find(|m| runs(command, m))
}

/// Any HUD's hook.
fn huds(hook: &Value) -> bool {
    mark(hook).is_some()
}

/// The file's name, for what is said about it.
fn called(file: &Path) -> std::borrow::Cow<'_, str> {
    file.file_name().unwrap_or_default().to_string_lossy()
}

/// An empty file says as much as none, and some editors put a byte order mark in front.
fn parse(file: &Path, text: Option<&str>) -> io::Result<Value> {
    let text = text.unwrap_or_default();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text).map_err(|e| bad(&format!("{} is not valid JSON: {e}", called(file))))
}

/// Where an agent looks for its hooks, and which of its events the HUD hears.
pub struct Place {
    pub file: PathBuf,
    events: Vec<String>,
    /// The agent that says its name when it calls; Claude Code does not.
    agent: Option<String>,
    timeout: u64,
    plug_in: bool,
}

/// So many seconds an agent waits for the click.
const TIMEOUT: u64 = 120;

/// The settings with our entry in (`Some(hook)`) or without it (`None`), and the entries of ours that were dropped:
/// a HUD's, if `ours` says so too. Hooks of others stay, also those that share an entry with ours.
fn changed(place: &Place, text: Option<&str>, hook: Option<&Value>, ours: &dyn Fn(&Value) -> bool) -> io::Result<(Value, Vec<String>)> {
    let file = &place.file;
    let mut data = parse(file, text)?;
    let root = data.as_object_mut().ok_or_else(|| bad(&format!("{} is not a JSON object", called(file))))?;
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let hooks = hooks.as_object_mut().ok_or_else(|| bad("\"hooks\" is not an object"))?;
    let mut removed: Vec<String> = Vec::new();
    for event in &place.events {
        let mut groups = match hooks.get(event) {
            None => vec![],
            Some(Value::Array(a)) => a.clone(),
            Some(_) => return Err(bad(&format!("\"hooks.{event}\" is not a list"))),
        };
        groups.retain_mut(|g| {
            let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let before = list.len();
            list.retain(|h| {
                let ours = mark(h).filter(|_| ours(h));
                removed.extend(ours.filter(|m| !removed.iter().any(|r| r == m)).map(String::from));
                ours.is_none()
            });
            list.len() == before || !list.is_empty()
        });
        groups.extend(hook.map(entry));
        if groups.is_empty() {
            hooks.shift_remove(event);
        } else {
            hooks.insert(event.clone(), Value::Array(groups));
        }
    }
    if hooks.is_empty() {
        root.shift_remove("hooks");
    }
    Ok((data, removed))
}

fn read(settings: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(settings) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn is_read_only(file: &Path) -> String {
    format!("{} is read-only", called(file))
}

fn read_only(settings: &Path) -> bool {
    std::fs::metadata(settings).is_ok_and(|m| m.permissions().readonly())
}

/// Changes the file and keeps a copy of what was there. The agent writes it too, so if it did meanwhile, this starts again.
fn edit(place: &Place, hook: Option<&Value>, ours: &dyn Fn(&Value) -> bool, mut meanwhile: impl FnMut()) -> io::Result<Change> {
    let settings = place.file.as_path();
    for _ in 0..5 {
        let before = read(settings)?;
        // nothing of ours in it: it need not even be JSON
        if hook.is_none() && !before.as_deref().is_some_and(|t| MARKS.iter().any(|m| t.contains(m))) {
            return Ok(Change::default());
        }
        let (data, removed) = changed(place, before.as_deref(), hook, ours)?;
        if hook.is_none() && removed.is_empty() {
            return Ok(Change::default());
        }
        if read_only(settings) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, is_read_only(settings)));
        }
        meanwhile();
        if read(settings)? != before {
            continue;
        }
        let backup = before.map(|t| keep(settings, &t)).transpose()?;
        if let Some(dir) = settings.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_atomic(settings, &serde_json::to_string_pretty(&data).map_err(io::Error::other)?)?;
        return Ok(Change { backup, removed });
    }
    Err(io::Error::other(format!("{} is being changed by another program; try again", called(settings))))
}

/// Writes `text` beside the settings, under a name of its own.
fn keep(settings: &Path, text: &str) -> io::Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    for n in 1.. {
        let more = if n == 1 { String::new() } else { format!("-{n}") };
        let copy = settings.with_file_name(format!("{}.bak-{stamp}{more}", called(settings)));
        match crate::private_file::create(&copy, text.as_bytes()) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            done => return done.map(|_| copy),
        }
    }
    Err(io::Error::other("no name left for a copy"))
}

/// Write to a temp file beside `path`, sync it, then rename over the target (a crash never leaves half a file).
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    // Write through a symlink to the real file, so the link survives.
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let perms = std::fs::metadata(&real).ok().map(|m| m.permissions());
    let path = real.as_path();
    let (tmp, mut f) = crate::private_file::temp_in(path.parent().unwrap_or(Path::new("")))?;
    let res = (|| {
        f.write_all(text.as_bytes())?;
        if let Some(p) = perms {
            f.set_permissions(p)?;
        }
        f.sync_all()?;
        drop(f);
        crate::platform::replace(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Whose hooks are in an agent's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hook {
    Off,
    /// This program's.
    On,
    /// The command of another HUD: an old one, or one in another folder. Also of this one, when it hears too little.
    Other(String),
    /// The settings cannot be read or changed, and why.
    Broken(String),
}

fn in_shell(command: &str) -> Value {
    json!({"type": "command", "command": command, "timeout": TIMEOUT})
}

/// `path` as it stands between double quotes in a Unix shell.
fn in_quotes(path: &str) -> String {
    path.chars().flat_map(|c| "\\\"$`".contains(c).then_some('\\').into_iter().chain([c])).collect()
}

fn entry(hook: &Value) -> Value {
    json!({"matcher": "*", "hooks": [hook]})
}

impl Place {
    pub fn claude(settings: &Path) -> Place {
        Place { file: settings.into(), events: vec!["PermissionRequest".into()], agent: None, timeout: TIMEOUT, plug_in: false }
    }

    /// `None`: the HUD has no hooks for it.
    pub fn of(agent: &Agent, home: &Path) -> Option<Place> {
        let h = agent.hooks.as_ref()?;
        Some(Place {
            file: h.file.split('/').fold(home.into(), |dir: PathBuf, name| dir.join(name)),
            events: h.events.keys().cloned().collect(),
            agent: (agent.id != CLAUDE).then(|| agent.id.clone()),
            timeout: if h.milliseconds { TIMEOUT * 1000 } else { TIMEOUT },
            plug_in: h.plug_in,
        })
    }

    /// The hook that runs `hook_exe`. A path in quotes is a mere text to PowerShell, which prints it: Claude Code then refuses
    /// every request. With `args` it starts the program itself. Codex knows no `args`, and which shell it takes is its own
    /// choice; `cmd /c` is understood by both.
    fn hook(&self, hook_exe: &Path, os: Os) -> Value {
        let path = match OS {
            Os::Windows => hook_exe.display().to_string(),
            _ => in_quotes(&hook_exe.display().to_string()),
        };
        let command = match (&self.agent, os) {
            (None, Os::Windows) => return json!({"type": "command", "command": path.to_string(), "args": [], "timeout": self.timeout}),
            (None, _) => format!("\"{path}\""),
            (Some(id), Os::Windows) => format!("cmd /c \"{path}\" --agent {id}"),
            (Some(id), _) => format!("\"{path}\" --agent {id}"),
        };
        json!({"type": "command", "command": command, "timeout": self.timeout})
    }

    /// What [`Place::install`] adds, to show before it does.
    pub fn lines(&self, hook_exe: &Path) -> String {
        if self.plug_in {
            return plug_in::text(hook_exe);
        }
        let hook = self.hook(hook_exe, OS);
        let events: Map<String, Value> = self.events.iter().map(|e| (e.clone(), json!([entry(&hook)]))).collect();
        format!("{:#}", json!({"hooks": events}))
    }

    /// Reads only.
    pub fn look(&self, hook_exe: &Path) -> Hook {
        if self.plug_in {
            return plug_in::look(&self.file, hook_exe);
        }
        match self.found(hook_exe) {
            Hook::Off | Hook::Other(_) if read_only(&self.file) => Hook::Broken(is_read_only(&self.file)),
            hook => hook,
        }
    }

    fn found(&self, hook_exe: &Path) -> Hook {
        let data = match read(&self.file).and_then(|t| parse(&self.file, t.as_deref())) {
            Ok(v) => v,
            Err(e) => return Hook::Broken(e.to_string()),
        };
        let Some(root) = data.as_object() else { return Hook::Broken(format!("{} is not a JSON object", called(&self.file))) };
        let hooks = match root.get("hooks") {
            None => return Hook::Off,
            Some(Value::Object(hooks)) => hooks,
            Some(_) => return Hook::Broken("\"hooks\" is not an object".into()),
        };
        // on Windows, older versions wrote for Claude Code what the others still do
        let mine = [Os::Windows, Os::Other].map(|os| self.hook(hook_exe, os));
        let is_mine = |h: &Value| mine.iter().any(|m| (m.get("command"), m.get("args")) == (h.get("command"), h.get("args")));
        let (mut heard, mut some) = (0, None);
        for event in &self.events {
            let groups = match hooks.get(event) {
                None => continue,
                Some(Value::Array(groups)) => groups,
                Some(_) => return Hook::Broken(format!("\"hooks.{event}\" is not a list")),
            };
            let ours: Vec<&Value> = groups.iter().filter_map(|g| g.get("hooks")?.as_array()).flatten().filter(|h| huds(h)).collect();
            let command = |h: &Value| h["command"].as_str().unwrap_or_default().to_owned();
            if let Some(other) = ours.iter().find(|h| !is_mine(h)) {
                return Hook::Other(command(other));
            }
            heard += usize::from(!ours.is_empty());
            some = some.or_else(|| ours.first().map(|h| command(h)));
        }
        match some {
            Some(command) if heard < self.events.len() => Hook::Other(command),
            Some(_) => Hook::On,
            None => Hook::Off,
        }
    }

    /// Install pointing at the hook executable; errors (touching nothing) when it does not exist.
    pub fn install(&self, hook_exe: &Path) -> io::Result<Change> {
        if !hook_exe.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("hook executable not found: {} (it belongs next to the HUD's program)", hook_exe.display()),
            ));
        }
        if self.plug_in {
            return plug_in::install(&self.file, hook_exe);
        }
        edit(self, Some(&self.hook(hook_exe, OS)), &huds, || ())
    }

    pub fn uninstall(&self) -> io::Result<Change> {
        if self.plug_in {
            return plug_in::uninstall(&self.file, None);
        }
        edit(self, None, &huds, || ())
    }

    /// Takes out only the hooks that run `hook_exe`, whatever other HUDs have theirs there.
    pub fn uninstall_exe(&self, hook_exe: &Path) -> io::Result<Change> {
        if self.plug_in {
            return plug_in::uninstall(&self.file, Some(hook_exe));
        }
        let exe = hook_exe.display().to_string();
        let quoted = in_quotes(&exe);
        edit(self, None, &|h| h["command"].as_str().is_some_and(|c| c.contains(&exe) || c.contains(&quoted)), || ())
    }
}

/// [`Place::lines`] for Claude Code.
pub fn lines(hook_exe: &Path) -> String {
    Place::claude(Path::new("")).lines(hook_exe)
}

pub fn look(settings: &Path, hook_exe: &Path) -> Hook {
    Place::claude(settings).look(hook_exe)
}

pub fn install_hook_exe(settings: &Path, hook_exe: &Path) -> io::Result<Change> {
    Place::claude(settings).install(hook_exe)
}

pub fn install(settings: &Path, hook_command: &str) -> io::Result<Change> {
    edit(&Place::claude(settings), Some(&in_shell(hook_command)), &huds, || ())
}

pub fn uninstall(settings: &Path) -> io::Result<Change> {
    Place::claude(settings).uninstall()
}

pub fn uninstall_hook_exe(settings: &Path, hook_exe: &Path) -> io::Result<Change> {
    Place::claude(settings).uninstall_exe(hook_exe)
}

/// Takes the hooks that run `hook_exe` out of every agent's settings. An agent whose settings cannot be read or changed does
/// not keep the others from it.
pub fn uninstall_everywhere(home: &Path, hook_exe: &Path) -> Result<(), String> {
    let failed: Vec<String> = Agents::with_described(&Paths::live(home).agents())
        .0
        .all()
        .filter_map(|a| Some((a, Place::of(a, home)?)))
        .filter_map(|(a, place)| place.uninstall_exe(hook_exe).err().map(|e| format!("{}: {e}", a.name)))
        .collect();
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

/// Whether this HUD's hook is in the settings of any agent.
pub fn on_anywhere(home: &Path, hook_exe: &Path) -> bool {
    let agents = Agents::with_described(&Paths::live(home).agents()).0;
    let on = agents.all().filter_map(|a| Place::of(a, home)).any(|place| place.look(hook_exe) == Hook::On);
    on
}

fn hook_cli(install: bool) -> io::Result<String> {
    let settings = crate::machine::home()?.join(".claude").join("settings.json");
    let change = if install {
        let exe = hook_beside(&std::env::current_exe()?);
        install_hook_exe(&settings, &exe)?
    } else {
        uninstall(&settings)?
    };
    let mut said = Vec::new();
    if let Some(b) = &change.backup {
        said.push(format!("Backed up settings to {}", b.display()));
    }
    if !change.removed.is_empty() {
        let python = change.removed.iter().any(|r| r == "permission_hook.py");
        if install && python {
            said.push("Replaced the Python HUD hook (permission_hook.py)".into());
        } else {
            said.push(format!("{}: {}", if install { "Replaced" } else { "Removed" }, change.removed.join(", ")));
        }
    }
    said.push(format!("{} PermissionRequest hook in {}", if install { "Installed" } else { "Removed" }, settings.display()));
    Ok(said.join("\n"))
}

/// Handles `--install-hook` / `--uninstall-hook` (shared by both binaries). `args` excludes the program name.
/// The hook flag must be the only argument: with anything else (say `--dev`) it errors with exit code 2
/// and touches nothing, so a dev build can never rewrite the real `~/.claude/settings.json`.
/// Returns the process exit code and what there is to say when a hook flag was given, else `None`. Each program says it
/// in its own way: the app has no console on Windows.
pub fn cli(args: &[String]) -> Option<(i32, String)> {
    let rest = args;
    if !rest.iter().any(|a| a == "--install-hook" || a == "--uninstall-hook") {
        return None;
    }
    let install = match rest {
        [a] if a == "--install-hook" => true,
        [a] if a == "--uninstall-hook" => false,
        _ => {
            return Some((2, "error: --install-hook / --uninstall-hook must be the only argument".into()));
        }
    };
    Some(match hook_cli(install) {
        Ok(said) => (0, said),
        Err(e) => (1, format!("error: {e}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_shell_finds_the_program_whatever_its_folder_is_called() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(r#"HUD "QA" $HOME `x` \$ it's"#).join("hud-hook");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "#!/bin/sh\necho \"$1 $2\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let place = Place { agent: Some("qwen".into()), ..Place::claude(Path::new("settings.json")) };
        let hook = place.hook(&exe, OS);
        let out = std::process::Command::new("/bin/sh").args(["-c", hook["command"].as_str().unwrap()]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "--agent qwen\n");
        // and it goes with the program
        let place = Place { file: dir.path().join("settings.json"), ..place };
        place.install(&exe).unwrap();
        assert_eq!(place.look(&exe), Hook::On);
        place.uninstall_exe(&exe).unwrap();
        assert_eq!(place.look(&exe), Hook::Off);
    }

    #[test]
    fn a_hook_that_only_names_ours_is_not_ours() {
        let of = |command: &str| mark(&json!({"command": command}));
        for ours in ["hud-hook", "/a b/hud-hook --agent codex", r"C:\HUD\hud-hook.exe", r#"cmd /c "C:/HUD/hud-hook.exe" --agent codex"#, "python3 /x/permission_hook.py"] {
            assert!(of(ours).is_some(), "{ours}");
        }
        for other in ["audit --about hud-hook", "/x/audit hud-hook", "/x/my-hud-hook", "/x/hud-hook/audit", "/x/hud-hook.log"] {
            assert_eq!(of(other), None, "{other}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn settings_are_never_open_to_others_while_they_are_written() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        write_atomic(&settings, "{}").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&settings), 0o600);
        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_atomic(&settings, "{}").unwrap();
        assert_eq!(mode(&settings), 0o644, "one that was open stays so");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn windows_starts_the_program_itself_the_others_use_their_shell() {
        let exe = Path::new("/Claude HUD/claude-hud-hook");
        let claude = Place::claude(Path::new("settings.json"));
        assert_eq!(claude.hook(exe, Os::Windows), json!({"type": "command", "command": "/Claude HUD/claude-hud-hook", "args": [], "timeout": 120}));
        for os in [Os::Mac, Os::Other] {
            assert_eq!(claude.hook(exe, os), json!({"type": "command", "command": "\"/Claude HUD/claude-hud-hook\"", "timeout": 120}));
        }
        // tried with Codex 0.180 on Windows, which starts PowerShell
        let codex = Place { agent: Some("codex".into()), ..claude };
        assert_eq!(codex.hook(exe, Os::Windows)["command"], "cmd /c \"/Claude HUD/claude-hud-hook\" --agent codex");
        assert_eq!(codex.hook(exe, Os::Mac)["command"], "\"/Claude HUD/claude-hud-hook\" --agent codex");
    }

    #[test]
    fn what_claude_code_saves_meanwhile_is_not_lost() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = tmp.path().join("settings.json");
        std::fs::write(&settings, r#"{"model": "opus"}"#).unwrap();
        let mut once = Some(r#"{"model": "sonnet"}"#);
        let change = edit(&Place::claude(&settings), Some(&in_shell("claude-hud-hook")), &huds, || {
            if let Some(t) = once.take() {
                std::fs::write(&settings, t).unwrap();
            }
        });
        let now: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!((&now["model"], now["hooks"]["PermissionRequest"].as_array().unwrap().len()), (&json!("sonnet"), 1));
        assert!(std::fs::read_to_string(change.unwrap().backup.unwrap()).unwrap().contains("sonnet"));
        // it never stops changing: nothing is written over it
        let mut n = 0;
        let r = edit(&Place::claude(&settings), Some(&in_shell("claude-hud-hook")), &huds, || {
            n += 1;
            std::fs::write(&settings, format!("{{\"n\": {n}}}")).unwrap();
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), format!("{{\"n\": {n}}}"));
    }
}
