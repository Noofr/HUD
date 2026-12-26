//! Opening things on this computer for the dashboard: continuing a session with its agent, opening a
//! project folder or file. Only sessions and folders the HUD already knows about are opened.

use super::{projects, Ask, Feature, Reply, Topic};
use crate::agents::{Cli, CLAUDE};
use crate::api::{blocking, str_of, AppState};
use async_trait::async_trait;
use crate::config::{Config, Editor, Launch, Mode, Term};
use crate::platform;
pub use crate::platform::Os;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub trait Launcher: Send + Sync {
    fn which(&self, name: &str) -> Option<PathBuf>;
    fn spawn(&self, cmd: &[String], cwd: &Path) -> io::Result<()>;
    fn open(&self, path: &Path) -> io::Result<()>;
    /// Run to completion and return stdout; a non-zero exit is an error.
    fn run(&self, cmd: &[String]) -> io::Result<String>;
    /// Whether the macOS app `<name>.app` is installed.
    fn app(&self, _name: &str) -> bool {
        false
    }
    fn save(&self, path: &Path, text: &str) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, text)
    }
}

pub struct SystemLauncher;

/// Search `dirs` for `name`. With `exts` (Windows mode, like `shutil.which`) the bare name counts
/// only if it already ends with one of the extensions; otherwise each `name + ext` is tried in order.
pub fn search(name: &str, dirs: &[PathBuf], exts: Option<&[String]>) -> Option<PathBuf> {
    let mut names = Vec::new();
    match exts {
        None => names.push(name.to_string()),
        Some(exts) => {
            let lower = name.to_lowercase();
            if exts.iter().any(|e| !e.is_empty() && lower.ends_with(&e.to_lowercase())) {
                names.push(name.to_string());
            } else {
                names.extend(exts.iter().filter(|e| !e.is_empty()).map(|e| format!("{name}{e}")));
            }
        }
    }
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|c| platform::is_executable(c))
}

fn search_path(name: &str) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH")?).collect();
    search(name, &dirs, platform::program_endings().as_deref())
}

/// Collects the program's exit in the background: Unix keeps a dead child until its parent asks.
fn reap(mut child: std::process::Child) {
    std::thread::spawn(move || child.wait());
}

impl Launcher for SystemLauncher {
    fn which(&self, name: &str) -> Option<PathBuf> {
        search_path(name)
    }

    fn app(&self, name: &str) -> bool {
        let app = format!("{name}.app");
        [PathBuf::from("/Applications"), crate::machine::real_home().join("Applications")].iter().any(|d| d.join(&app).is_dir())
    }

    fn spawn(&self, cmd: &[String], cwd: &Path) -> io::Result<()> {
        let (prog, args) = cmd.split_first().ok_or_else(|| io::Error::other("empty command"))?;
        let mut c = Command::new(prog);
        c.args(args).current_dir(cwd);
        platform::own_console(&mut c);
        c.spawn().map(reap)
    }

    fn open(&self, path: &Path) -> io::Result<()> {
        Command::new(platform::OPENER).arg(path).spawn().map(reap)
    }

    // shortcut: no timeout, add one if a terminal CLI is ever seen to hang.
    fn run(&self, cmd: &[String]) -> io::Result<String> {
        let (prog, args) = cmd.split_first().ok_or_else(|| io::Error::other("empty command"))?;
        let mut c = Command::new(prog);
        c.args(args);
        platform::no_window(&mut c);
        let out = c.output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let line: String = err.lines().next().unwrap_or("").chars().take(200).collect();
            return Err(io::Error::other(format!("{} {line}", out.status)));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// The command that opens a terminal in `cwd` and continues a session there, as separate arguments.
pub fn resume_command(cli: &Cli, cwd: &str, l: &dyn Launcher) -> Vec<String> {
    let mut cmd = Vec::new();
    if let Some(wt) = l.which("wt") {
        cmd.extend([wt.to_string_lossy().into_owned(), "-d".into(), cwd.replace(';', "\\;")]);
    }
    cmd.push(whole(cli, l));
    cmd.extend(cli.args.iter().cloned());
    cmd
}

/// Where the agent's program is.
fn whole(cli: &Cli, l: &dyn Launcher) -> String {
    l.which(&cli.command).map_or_else(|| cli.command.clone(), |p| p.to_string_lossy().into_owned())
}

/// Continue a session of this machine in the terminal `cfg` names. `cwd`: the folder it ran in. On Windows `auto` stays
/// Windows Terminal (or a new console).
pub fn resume_local(cli: &Cli, cwd: Option<&str>, cfg: &Launch, os: Os, l: &dyn Launcher) -> Result<(), String> {
    let cwd = cwd.filter(|c| !c.is_empty()).ok_or("Its project folder is not known")?;
    if !Path::new(cwd).is_dir() {
        return Err("Its project folder is no longer there".into());
    }
    let cmd = resume_command(cli, cwd, l);
    let term = match cfg.terminal {
        Term::Auto if os == Os::Windows => {
            return l.spawn(&cmd, Path::new(cwd)).map_err(|e| format!("Could not start `{}` ({e})", cli.command));
        }
        Term::Auto => auto_terminal(os, l),
        t => t,
    };
    if term == Term::Auto {
        return Err("No terminal was found; choose one in settings".into());
    }
    // a control character would submit a typed line early
    if cwd.chars().any(char::is_control) {
        return Err("Its project folder cannot be opened in a terminal".into());
    }
    let program = whole(cli, l);
    let line = format!("cd {} && {}", sh_quote(cwd), cli.line(&sh_quote(&program)));
    let power = format!("Set-Location -ErrorAction Stop -LiteralPath {}; & {}", ps_quote(cwd), cli.line(&ps_quote(&program)));
    // terminals that run arguments directly get the user's login shell, for its PATH
    let argv = if os == Os::Windows {
        argv(&["powershell", "-NoExit", "-Command", &power])
    } else {
        argv(&["/bin/sh", "-c", &format!("exec \"${{SHELL:-/bin/sh}}\" -lc {}", sh_quote(&line))])
    };
    let s = Shell {
        project: project(cwd).into(),
        wt: ["-d".to_string(), cwd.replace(';', "\\;"), program].into_iter().chain(cli.args.iter().cloned()).collect(),
        cwd: cwd.to_owned(),
        argv,
        line,
        power,
    };
    open_terminal(&s, term, &cfg.custom, os, l, Path::new(cwd))
}

pub fn inside(path: &str, roots: &HashSet<String>) -> bool {
    let Ok(p) = dunce::canonicalize(path) else { return false };
    roots.iter().filter(|r| !r.is_empty()).any(|r| dunce::canonicalize(r).is_ok_and(|r| p.starts_with(r)))
}

/// Open a file or folder in its usual app, but only inside a known project folder.
pub fn open_path(path: &str, roots: &HashSet<String>, l: &dyn Launcher) -> bool {
    if path.is_empty() || !inside(path, roots) {
        return false;
    }
    let Ok(p) = dunce::canonicalize(path) else { return false };
    l.open(&p).is_ok()
}

// ---- continuing another machine's session over SSH ----

/// A leading `-` is refused too: ssh would read the alias as an option (`-J…`, `-E…`).
fn alias_ok(alias: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9._@][A-Za-z0-9._@-]{0,63}$").unwrap()).is_match(alias)
}

/// A session on another machine, validated: nothing is built from unchecked input.
#[derive(Debug, Clone)]
pub struct Remote {
    alias: String,
    cli: Cli,
    cwd: String,
    windows: bool,
}

impl Remote {
    pub fn new(alias: &str, cli: &Cli, cwd: &str) -> Result<Remote, String> {
        if !alias_ok(alias) {
            return Err("That machine's SSH alias is not usable; set one in settings".into());
        }
        let b = cwd.as_bytes();
        let windows = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
        // cmd cannot escape `"` or `%` inside quotes; control characters would submit typed lines.
        let bad = cwd.chars().any(char::is_control) || (windows && cwd.contains(['"', '%']));
        if bad || !(windows || cwd.starts_with('/')) {
            return Err("Its project folder cannot be opened remotely".into());
        }
        Ok(Remote { alias: alias.into(), cli: cli.clone(), cwd: cwd.into(), windows })
    }

    /// What the owning machine's SSH shell runs.
    pub fn command(&self) -> String {
        let run = self.cli.line(&self.cli.command);
        if self.windows {
            format!("cd /d \"{}\" && {run}", self.cwd)
        } else {
            let script = format!("cd {} && {run}", sh_quote(&self.cwd));
            format!("exec \"$SHELL\" -lc {}", sh_quote(&script))
        }
    }

    fn ssh_argv(&self) -> Vec<String> {
        vec!["ssh".into(), "-t".into(), self.alias.clone(), self.command()]
    }

    /// The `ssh` line for a POSIX shell.
    fn sh_line(&self) -> String {
        format!("ssh -t {} {}", self.alias, sh_quote(&self.command()))
    }

    /// The `ssh` line for PowerShell. Versions disagree on how `"` reaches a native program, so
    /// legacy passing is forced (scoped to the block) and the quotes are escaped for it.
    fn powershell_line(&self) -> String {
        format!(
            "& {{ $PSNativeCommandArgumentPassing='Legacy'; ssh -t '{}' {} }}",
            self.alias,
            ps_quote(&msvc_escape(&self.command()))
        )
    }

    fn shell(&self) -> Shell {
        // wt wraps an argument in quotes without escaping it, and splits on `;`
        let remote = msvc_escape(&self.command()).replace(';', "\\;");
        Shell {
            project: project(&self.cwd).into(),
            cwd: self.cwd.clone(),
            argv: self.ssh_argv(),
            line: self.sh_line(),
            power: self.powershell_line(),
            wt: argv(&["new-tab", "ssh", "-t", &self.alias, &remote]),
        }
    }
}

fn project(cwd: &str) -> &str {
    let name = cwd.rsplit(['/', '\\']).find(|p| !p.is_empty() && !p.ends_with(':'));
    name.unwrap_or("session")
}

/// What a terminal is asked to run, in each form the recipes need.
struct Shell {
    project: String,
    cwd: String,
    /// For terminals that take the program and its arguments.
    argv: Vec<String>,
    /// Typed into a POSIX shell.
    line: String,
    /// Typed into PowerShell.
    power: String,
    /// Everything after `wt`.
    wt: Vec<String>,
}

pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// PowerShell also ends a single-quoted string at the curly quotes.
pub fn ps_quote(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Escape `"` (and the backslashes before it) the way Windows programs split their command line.
pub fn msvc_escape(s: &str) -> String {
    let (mut out, mut slashes) = (String::new(), 0);
    for c in s.chars() {
        if c == '"' {
            out.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out
}

pub fn applescript_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Whether `t` can be opened on this machine.
fn installed(t: Term, os: Os, l: &dyn Launcher) -> bool {
    let on_path = |n| l.which(n).is_some();
    let app = |n| os == Os::Mac && l.app(n);
    match t {
        Term::Cmux => on_path("cmux"),
        Term::Wmux => on_path("wmux"),
        Term::Wt => on_path("wt"),
        Term::Iterm => app("iTerm"),
        // the `ghostty` command cannot open a window on macOS
        Term::Ghostty => app("Ghostty") || (os == Os::Other && on_path("ghostty")),
        Term::Warp => app("Warp"),
        Term::Kitty => app("kitty") || (os != Os::Windows && on_path("kitty")),
        Term::Alacritty => app("Alacritty") || (os != Os::Windows && on_path("alacritty")),
        Term::Terminal => os == Os::Mac && on_path("osascript"),
        Term::Auto | Term::Custom => false,
    }
}

/// `Term::Auto` comes back when nothing is found.
fn auto_terminal(os: Os, l: &dyn Launcher) -> Term {
    let order: &[Term] = match os {
        Os::Mac => &[Term::Cmux, Term::Iterm, Term::Ghostty, Term::Warp, Term::Kitty, Term::Alacritty, Term::Terminal],
        Os::Windows => &[Term::Wmux, Term::Wt],
        Os::Other => &[Term::Ghostty, Term::Kitty, Term::Alacritty],
    };
    order.iter().copied().find(|t| installed(*t, os, l)).unwrap_or(Term::Auto)
}

/// Ghostty, kitty or Alacritty: the app bundle on macOS, else the program on PATH.
fn open_window(app: &str, flags: &[&str], s: &Shell, os: Os, l: &dyn Launcher, here: &Path) -> Result<(), String> {
    let bundle = os == Os::Mac && l.app(app);
    let mut cmd = if bundle {
        argv(&["/usr/bin/open", "-na", app, "--args"])
    } else if os == Os::Windows || (os == Os::Mac && app == "Ghostty") {
        return Err(format!("`{app}` was not found on this machine"));
    } else {
        vec![program(&app.to_lowercase(), l)?]
    };
    cmd.extend(argv(flags));
    cmd.extend(s.argv.iter().cloned());
    if bundle {
        l.run(&cmd).map(drop).map_err(failed)
    } else {
        l.spawn(&cmd, here).map_err(failed)
    }
}

fn program(name: &str, l: &dyn Launcher) -> Result<String, String> {
    l.which(name)
        .map(|p| p.to_string_lossy().into_owned())
        .ok_or_else(|| format!("`{name}` was not found on this machine"))
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn failed(e: io::Error) -> String {
    format!("Could not open it ({e})")
}

const BAD_TEMPLATE: &str = "The custom command needs `{cmd}` and matching quotes";

/// Split a template on spaces; `"…"` groups. The flag says whether the token was quoted.
fn tokens(template: &str) -> Option<Vec<(String, bool)>> {
    let (mut out, mut cur, mut quoted, mut open) = (Vec::new(), String::new(), false, false);
    for c in template.chars() {
        match c {
            '"' => (open, quoted) = (!open, true),
            c if c.is_whitespace() && !open => {
                if quoted || !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), quoted));
                }
                quoted = false;
            }
            c => cur.push(c),
        }
    }
    if quoted || !cur.is_empty() {
        out.push((cur, quoted));
    }
    (!open && !out.is_empty()).then_some(out)
}

/// The user's own template as arguments, never through a shell of ours. A bare `{cmd}` becomes the
/// `ssh` arguments; a quoted or embedded one becomes the quoted command line for the template's shell.
pub fn custom_argv(template: &str, r: &Remote, os: Os) -> Result<Vec<String>, String> {
    template_argv(template, &r.shell(), os)
}

fn template_argv(template: &str, s: &Shell, os: Os) -> Result<Vec<String>, String> {
    let toks = tokens(template).filter(|_| template.contains("{cmd}")).ok_or(BAD_TEMPLATE)?;
    // {cwd} goes in unquoted, so only names with no shell meaning are let through.
    let plain = |c: char| c.is_alphanumeric() || " _.-/\\:+".contains(c);
    if template.contains("{cwd}") && !s.cwd.chars().all(plain) {
        return Err("This folder's name cannot be used with `{cwd}`".into());
    }
    // cmd re-reads its arguments by other rules than the ones they are escaped with.
    let prog = toks[0].0.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    if os == Os::Windows && (prog == "cmd" || prog == "cmd.exe") {
        return Err("The custom command cannot go through cmd; use PowerShell".into());
    }
    let line = if os == Os::Windows { &s.power } else { &s.line };
    let mut out = Vec::new();
    for (t, quoted) in toks {
        if t == "{cmd}" && !quoted {
            out.extend(s.argv.iter().cloned());
        } else {
            // {cwd} first, so text inside the command line is never substituted
            let parts: Vec<String> = t.split("{cmd}").map(|p| p.replace("{cwd}", &s.cwd)).collect();
            out.push(parts.join(line));
        }
    }
    Ok(out)
}

fn open_terminal(s: &Shell, term: Term, custom: &str, os: Os, l: &dyn Launcher, here: &Path) -> Result<(), String> {
    match term {
        Term::Auto => l.spawn(&s.argv, here).map_err(failed),
        Term::Cmux => {
            let cmux = program("cmux", l)?;
            let cmd = argv(&[&cmux, "new-workspace", "--name", &s.project, "--command", &s.line]);
            l.run(&cmd).map(drop).map_err(failed)
        }
        Term::Wmux => {
            let wmux = program("wmux", l)?;
            // the line goes to the workspace in front: two at once would type into each other's
            static TURN: Mutex<()> = Mutex::new(());
            let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
            let out = l.run(&argv(&[&wmux, "new-workspace", "--name", &s.project])).map_err(failed)?;
            static RE: OnceLock<Regex> = OnceLock::new();
            let re = RE.get_or_init(|| Regex::new(r"\((ws-[A-Za-z0-9_-]+)\)").unwrap());
            // without the id the line would be typed into whatever pane is active
            let ws = re.captures(&out).ok_or("wmux did not report a new workspace")?;
            l.run(&argv(&[&wmux, "focus-workspace", &ws[1]])).map_err(failed)?;
            l.run(&argv(&[&wmux, "send", &s.power, "--submit", "--active"])).map(drop).map_err(failed)
        }
        Term::Wt => {
            let mut cmd = vec![program("wt", l)?];
            cmd.extend(s.wt.iter().cloned());
            l.spawn(&cmd, here).map_err(failed)
        }
        Term::Terminal => {
            let osa = program("osascript", l)?;
            let script = format!("tell application \"Terminal\" to do script {}", applescript_quote(&s.line));
            l.run(&argv(&[&osa, "-e", &script])).map(drop).map_err(failed)
        }
        Term::Iterm => {
            let osa = program("osascript", l)?;
            let script = format!(
                "tell application \"iTerm\"\nactivate\nset w to (create window with default profile)\ntell current session of w to write text {}\nend tell",
                applescript_quote(&s.line)
            );
            l.run(&argv(&[&osa, "-e", &script])).map(drop).map_err(failed)
        }
        Term::Ghostty => open_window("Ghostty", &["-e"], s, os, l, here),
        Term::Alacritty => open_window("Alacritty", &["-e"], s, os, l, here),
        Term::Kitty => open_window("kitty", &[], s, os, l, here),
        // Warp takes no command on its command line: it is given a launch configuration.
        Term::Warp => {
            if !installed(term, os, l) {
                return Err("`Warp` was not found on this machine".into());
            }
            let path = crate::machine::real_home().join(".warp/launch_configurations/hud-app.yaml");
            // a JSON string is a valid YAML double-quoted string
            let yaml = |t: &str| Value::from(t).to_string();
            let text = format!(
                "name: HUD\nwindows:\n  - tabs:\n      - title: {}\n        layout:\n          cwd: {}\n          commands:\n            - exec: {}\n",
                yaml(&s.project),
                yaml(&here.to_string_lossy()),
                yaml(&s.line)
            );
            l.save(&path, &text).map_err(failed)?;
            let url = format!("warp://launch/{}", utf8_percent_encode(&path.to_string_lossy(), URL_PATH));
            l.run(&argv(&["/usr/bin/open", &url])).map(drop).map_err(failed)
        }
        Term::Custom => {
            let mut cmd = template_argv(custom, s, os)?;
            if let Some(p) = l.which(&cmd[0]) {
                cmd[0] = p.to_string_lossy().into_owned();
            }
            l.spawn(&cmd, here).map_err(failed)
        }
    }
}

const URL_PATH: &AsciiSet =
    &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'%').add(b'?').add(b'<').add(b'>').add(b'`').add(b'{').add(b'}');

fn editor_argv(r: &Remote, editor: Editor, l: &dyn Launcher) -> Result<Vec<String>, String> {
    let code = |name| Ok(vec![program(name, l)?, "--remote".into(), format!("ssh-remote+{}", r.alias), r.cwd.clone()]);
    match editor {
        Editor::Vscode => code("code"),
        Editor::Cursor => code("cursor"),
        Editor::Zed => {
            let path = if r.windows { format!("/{}", r.cwd.replace('\\', "/")) } else { r.cwd.clone() };
            Ok(vec![program("zed", l)?, format!("ssh://{}{}", r.alias, utf8_percent_encode(&path, URL_PATH))])
        }
    }
}

/// Open `r` on this machine the way `cfg` says.
pub fn resume_remote(r: &Remote, cfg: &Launch, os: Os, l: &dyn Launcher) -> Result<(), String> {
    let here = crate::machine::real_home();
    match cfg.mode {
        Mode::Terminal => {
            let term = match cfg.terminal {
                Term::Auto => auto_terminal(os, l),
                t => t,
            };
            open_terminal(&r.shell(), term, &cfg.custom, os, l, &here)
        }
        Mode::Editor => l.spawn(&editor_argv(r, cfg.editor, l)?, &here).map_err(failed),
    }
}

/// What the settings page can offer.
pub fn found(os: Os, l: &dyn Launcher) -> Value {
    let have = |list: &[(&str, &str)]| -> Vec<String> {
        list.iter().filter(|(_, bin)| l.which(bin).is_some()).map(|(id, _)| id.to_string()).collect()
    };
    let terminals: Vec<Term> = [Term::Cmux, Term::Wmux, Term::Wt, Term::Iterm, Term::Ghostty, Term::Warp, Term::Kitty, Term::Alacritty, Term::Terminal]
        .into_iter()
        .filter(|t| installed(*t, os, l))
        .collect();
    json!({"terminals": terminals, "editors": have(&[("vscode", "code"), ("cursor", "cursor"), ("zed", "zed")])})
}

/// Apply a `POST /api/launch` body to `c`. Everything is checked; on `Err` the caller drops `c`.
pub fn apply_settings(c: &mut Config, body: &Map<String, Value>) -> Result<(), &'static str> {
    if let Some(v) = body.get("launch") {
        for (key, v) in v.as_object().ok_or("`launch` must be an object")? {
            let s = v.as_str();
            match key.as_str() {
                "mode" => c.launch.mode = s.and_then(Mode::parse).ok_or("Unknown mode")?,
                "terminal" => c.launch.terminal = s.and_then(Term::parse).ok_or("Unknown terminal")?,
                "editor" => c.launch.editor = s.and_then(Editor::parse).ok_or("Unknown editor")?,
                "custom" => {
                    let ok = |s: &&str| {
                        s.len() <= 1000
                            && !s.chars().any(char::is_control)
                            && (s.is_empty() || (s.contains("{cmd}") && tokens(s).is_some()))
                    };
                    c.launch.custom = s.filter(ok).ok_or(BAD_TEMPLATE)?.into();
                }
                _ => continue,
            }
            c.launch.extra.remove(key);
        }
        if c.launch.terminal == Term::Custom && c.launch.custom.is_empty() {
            return Err(BAD_TEMPLATE);
        }
    }
    if let Some(v) = body.get("peers") {
        for p in v.as_array().ok_or("`peers` must be a list")? {
            let name = p.get("name").and_then(Value::as_str).ok_or("Unknown machine")?;
            let ssh = p.get("ssh").and_then(Value::as_str).ok_or("Bad SSH alias")?;
            if !ssh.is_empty() && !alias_ok(ssh) {
                return Err("Bad SSH alias");
            }
            let peer = c.sync.peers.iter_mut().find(|p| p.label() == Some(name)).ok_or("Unknown machine")?;
            peer.extra.remove("ssh");
            peer.ssh = (!ssh.is_empty()).then(|| ssh.to_string());
        }
    }
    Ok(())
}

const NOT_CONTINUED: &str = "This agent cannot continue a session";

/// Continue a session, open a folder, and the settings of both.
pub struct Programs(pub Option<Arc<dyn Launcher>>);

#[async_trait]
impl Feature for Programs {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic::new("launch", "launch", Duration::from_secs(30))] }
    }

    async fn read(&self, _topic: &str, _ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let Some(launcher) = self.0.clone() else { return Reply::not_found() };
        let Some(found) = blocking(move || found(platform::OS, launcher.as_ref())).await else { return Reply::not_found() };
        let cfg = core.cfg();
        let peers = cfg.sync.peers.iter().filter_map(|p| Some(json!({"name": p.label()?, "ssh": p.ssh.as_deref().unwrap_or("")})));
        let peers: Vec<Value> = peers.collect();
        Reply::json(200, json!({"launch": cfg.launch, "peers": peers, "found": found}))
    }

    fn actions(&self) -> &'static [&'static str] {
        &["resume", "launch", "open"]
    }

    async fn act(&self, action: &str, body: &Map<String, Value>, core: &Arc<AppState>) -> Reply {
        let c = core.clone();
        if action == "launch" {
            let body = body.clone();
            return answer(blocking(move || save_launch(&c, &body).map_err(String::from)).await);
        }
        let Some(launcher) = self.0.clone() else { return Reply::not_found() };
        let id = str_of(body.get("session_id"));
        let agent = body.get("agent").and_then(Value::as_str).map(String::from);
        answer(match action {
            "open" => {
                let path = str_of(body.get("path"));
                let opened = blocking(move || {
                    let mut roots: HashSet<String> = c.lock_tracker().session_folders().into_values().collect();
                    // any project the Brain shows, so a quiet project's folder still opens
                    roots.extend(projects::roots(&c).0.iter().map(|r| r.to_string_lossy().into_owned()));
                    open_path(&path, &roots, launcher.as_ref())
                });
                return opened.await.map_or_else(Reply::not_found, |ok| Reply::json(if ok { 200 } else { 400 }, json!({"ok": ok})));
            }
            _ => {
                if let Some(machine) = core.elsewhere(body.get("machine").and_then(Value::as_str)) {
                    return continue_remote(launcher, core, &machine, agent, id).await;
                }
                blocking(move || {
                    let (agent, cwd) = c.session(agent.as_deref(), &id).ok_or("Unknown session")?;
                    let cli = c.agents.find(&agent).and_then(|a| a.cli(&id)).ok_or(NOT_CONTINUED)?;
                    let cfg = c.cfg().launch.clone();
                    resume_local(&cli, cwd.as_deref(), &cfg, platform::OS, launcher.as_ref())
                })
                .await
            }
        })
    }
}

fn answer(done: Option<Result<(), String>>) -> Reply {
    match done {
        None => Reply::not_found(),
        Some(Ok(())) => Reply::json(200, json!({"ok": true, "error": ""})),
        Some(Err(msg)) => Reply::json(400, json!({"ok": false, "error": msg})),
    }
}

/// Validate, save, then make the new launch settings live; nothing changes on an error.
fn save_launch(core: &AppState, body: &Map<String, Value>) -> Result<(), &'static str> {
    let mut cfg = core.config.write().unwrap_or_else(|e| e.into_inner());
    let mut next = cfg.clone();
    apply_settings(&mut next, body)?;
    if let Err(e) = next.save(&core.paths.config) {
        crate::logs::append_capped(&core.paths.ui_log, &format!("launch: save failed: {e}"));
        return Err("Could not save");
    }
    *cfg = next;
    Ok(())
}

/// Continue a session that lives on `machine` here, over SSH.
async fn continue_remote(launcher: Arc<dyn Launcher>, core: &Arc<AppState>, machine: &str, agent: Option<String>, id: String) -> Reply {
    let (launch, alias) = {
        let cfg = core.cfg();
        let peer = cfg.sync.peers.iter().find(|p| p.label() == Some(machine));
        let alias = peer.and_then(|p| p.ssh.clone().filter(|s| !s.is_empty()).or_else(|| p.host.clone()));
        (cfg.launch.clone(), alias)
    };
    let mode = launch.mode;
    let mut line = String::new();
    let reply = |code: u16, error: &str, line: &str| {
        let copy = match mode {
            Mode::Editor if error.is_empty() => line.to_owned(),
            _ => String::new(),
        };
        Reply::json(code, json!({"ok": error.is_empty(), "error": error, "mode": mode, "copy": copy}))
    };
    let (Some(peers), Some(alias)) = (&core.peers, alias) else {
        return reply(400, "Unknown machine", &line);
    };
    let Some((agent, cwd)) = peers.session(machine, agent.as_deref(), &id).await else {
        return reply(400, "Unknown session", &line);
    };
    // the other machine says which agent it is; the command is the one known here
    let Some(cli) = core.agents.find(agent.as_deref().unwrap_or(CLAUDE)).and_then(|a| a.cli(&id)) else {
        return reply(400, NOT_CONTINUED, &line);
    };
    line = cli.line(&cli.command);
    let session = match Remote::new(&alias, &cli, &cwd) {
        Ok(s) => s,
        Err(e) => return reply(400, &e, &line),
    };
    match blocking(move || resume_remote(&session, &launch, platform::OS, launcher.as_ref())).await {
        None => Reply::not_found(),
        Some(Ok(())) => reply(200, "", &line),
        Some(Err(e)) => reply(400, &e, &line),
    }
}
