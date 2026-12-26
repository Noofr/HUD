//! Which folders the agents are running in right now, from the running processes.
//! For Claude Code that covers its executable (terminal and the desktop app's Code tab) and the npm version run by node.
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use crate::agents::Reader;
use crate::tracker::{OpenDir, OpenSession};
use serde_json::Value;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const CACHE_S: u64 = 5;
static CACHE: Mutex<Option<(Instant, Vec<OpenDir>)>> = Mutex::new(None);

pub fn is_claude_code(name: &str, cmd: &[String]) -> bool {
    let name = name.to_lowercase();
    let line = cmd.join(" ").to_lowercase();
    match name.as_str() {
        "claude" | "claude.exe" => !line.contains("--type="), // the desktop app's helper processes are not sessions
        "node" | "node.exe" => line.contains("claude-code"),
        _ => false,
    }
}

/// Which agent a process is, and whether it serves sessions in any folder rather than one in its own.
pub fn agent_of(name: &str, cmd: &[String]) -> Option<(Reader, bool)> {
    if is_claude_code(name, cmd) {
        return Some((Reader::Claude, false));
    }
    let has = |word: &str| cmd.iter().skip(1).any(|a| a == word);
    let name = name.to_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "codex" if has("mcp-server") => None, // a tool of another agent
        "codex" => Some((Reader::Codex, has("app-server"))),
        "agy" => Some((Reader::Antigravity, false)),
        _ => None,
    }
}

/// The running agents; `None` when that cannot be told. Cached for 5 s. `sessions` is the folder
/// where Claude Code writes down which session each process has open (`~/.claude/sessions`).
pub fn agent_dirs(sessions: &Path) -> Option<Vec<OpenDir>> {
    let mut cache = CACHE.lock().ok()?;
    if let Some((at, dirs)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(CACHE_S) {
            return Some(dirs.clone());
        }
    }
    let dirs = scan(sessions)?;
    *cache = Some((Instant::now(), dirs.clone()));
    Some(dirs)
}

fn scan(sessions: &Path) -> Option<Vec<OpenDir>> {
    let mut sys = System::new().ok()?;
    // First pass: names and command lines only; cwd is read just for the processes that matter.
    let light = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, light);
    let agents: Vec<(Pid, (Reader, bool))> = sys
        .processes()
        .iter()
        .filter_map(|(pid, p)| {
            let cmd: Vec<String> = p.cmd().iter().map(|s| s.to_string_lossy().into_owned()).collect();
            Some((*pid, agent_of(&p.name().to_string_lossy(), &cmd)?))
        })
        .collect();
    let pids: Vec<Pid> = agents.iter().map(|(pid, _)| *pid).collect();
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), true, light.with_cwd(UpdateKind::Always));
    let open = |(pid, (agent, anywhere)): &(Pid, (Reader, bool))| {
        let p = sys.process(*pid)?;
        let since = p.start_time() as f64;
        if *anywhere {
            return Some(OpenDir { agent: *agent, dir: String::new(), since, session: None });
        }
        let file = (*agent == Reader::Claude).then(|| std::fs::read_to_string(sessions.join(format!("{pid}.json"))).ok()).flatten();
        let session = file.and_then(|text| session_of(&text, since));
        Some(OpenDir { agent: *agent, dir: p.cwd()?.to_string_lossy().into_owned(), since, session })
    };
    Some(agents.iter().filter_map(open).collect())
}

/// What `~/.claude/sessions/<pid>.json` says, if the process that started at `since` wrote it. The file is not a
/// documented format: anything unexpected counts as nothing said.
fn session_of(text: &str, since: f64) -> Option<OpenSession> {
    let v: Value = serde_json::from_str(text).ok()?;
    let secs = |k: &str| v.get(k).and_then(Value::as_f64).map(|ms| ms / 1000.0);
    if secs("startedAt")? < since - 1.0 {
        return None; // left behind by an earlier process with the same id
    }
    let busy = match v.get("status").and_then(Value::as_str) {
        Some("busy") => Some(true),
        Some("idle") => Some(false),
        _ => None,
    };
    Some(OpenSession { id: v.get("sessionId")?.as_str()?.to_owned(), busy, changed: secs("statusUpdatedAt").unwrap_or(0.0) })
}

/// What a program prints; `None` when it fails or takes longer than `limit`, which ends it.
pub(crate) fn output_within(mut cmd: Command, limit: Duration) -> Option<String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    crate::platform::no_window(&mut cmd);
    let deadline = Instant::now() + limit;
    let mut child = cmd.spawn().ok()?;
    let mut pipe = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    // read while waiting, or a long answer fills the pipe and the program never exits
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if pipe.read_to_end(&mut buf).is_ok() {
            let _ = tx.send(buf);
        }
    });
    let out = rx.recv_timeout(limit).ok();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return out.filter(|_| status.success()).map(|b| String::from_utf8_lossy(&b).into_owned()),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::session_of;

    #[test]
    fn reads_which_session_a_process_has_open() {
        let file = r#"{"pid":7,"sessionId":"abc","startedAt":1797922229423,"status":"busy","statusUpdatedAt":1797923081480,"kind":"interactive"}"#;
        let s = session_of(file, 1797922228.0).unwrap();
        assert_eq!((s.id.as_str(), s.busy, s.changed), ("abc", Some(true), 1797923081.48));
        assert_eq!(session_of(&file.replace("busy", "idle"), 1797922228.0).unwrap().busy, Some(false));
        assert_eq!(session_of(&file.replace("busy", "new word"), 1797922228.0).unwrap().busy, None);
        assert!(session_of(file, 1797999999.0).is_none(), "left behind by an earlier process with this id");
        assert!(session_of("{", 0.0).is_none());
        assert!(session_of(r#"{"pid":7}"#, 0.0).is_none());
    }

    #[test]
    fn tells_the_agents_apart() {
        use super::{agent_of, Reader};
        let of = |line: &str| {
            let cmd: Vec<String> = line.split(' ').map(String::from).collect();
            agent_of(cmd[0].rsplit('/').next().unwrap(), &cmd)
        };
        assert_eq!(of("claude --resume x"), Some((Reader::Claude, false)));
        assert_eq!(of("/opt/x/codex"), Some((Reader::Codex, false)));
        assert_eq!(of("codex.exe exec hello"), Some((Reader::Codex, false)));
        assert_eq!(of("codex app-server --listen stdio"), Some((Reader::Codex, true)), "it holds the sessions of an editor or an app");
        assert_eq!(of("codex mcp-server"), None);
        assert_eq!(of("codex-code-mode-host --listen x"), None);
        assert_eq!(of("agy -p hello"), Some((Reader::Antigravity, false)));
        assert_eq!(of("node server.js"), None);
    }

    #[test]
    fn agent_dirs_answers_on_this_machine() {
        assert!(super::agent_dirs(std::path::Path::new("")).is_some());
    }
}
