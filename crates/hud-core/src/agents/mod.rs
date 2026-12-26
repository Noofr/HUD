//! The agents whose sessions the HUD shows. Each has a file here that says where its transcripts lie and what they mean.
//! The HUD never talks to a model: which one an agent uses is that agent's matter.

mod antigravity;
mod claude;
mod codex;
mod described;
mod known;
pub mod plan;

pub use known::{Agent, Agents, Cli, Hooks, Means, NAME_OF, SENT_BY};

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::tracker::Session;

/// An agent whose transcripts the HUD reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reader {
    Claude,
    Codex,
    Antigravity,
}

impl Reader {
    pub const ALL: [Reader; 3] = [Reader::Claude, Reader::Codex, Reader::Antigravity];

    /// Its name in settings and in what the pages get.
    pub const fn id(self) -> &'static str {
        match self {
            Reader::Claude => CLAUDE,
            Reader::Codex => "codex",
            Reader::Antigravity => "antigravity",
        }
    }

    /// Its name to show.
    pub const fn name(self) -> &'static str {
        match self {
            Reader::Claude => "Claude",
            Reader::Codex => "Codex",
            Reader::Antigravity => "Antigravity",
        }
    }

    /// The folder its transcripts are in.
    pub fn root(self, home: &Path) -> PathBuf {
        match self {
            Reader::Claude => home.join(".claude").join("projects"),
            Reader::Codex => home.join(".codex").join("sessions"),
            Reader::Antigravity => home.join(".gemini").join("antigravity-cli").join("brain"),
        }
    }

    /// The session's id, from where its transcript lies.
    pub fn session_id(self, path: &Path) -> String {
        let text = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match self {
            Reader::Claude => text(path.file_stem()),
            Reader::Codex => codex::session_id(&text(path.file_stem())),
            Reader::Antigravity => text(path.ancestors().nth(3).and_then(Path::file_name)),
        }
    }

    pub(crate) fn feed(self, s: &mut Session, line: &str) {
        match self {
            Reader::Claude => s.feed_claude(line),
            Reader::Codex => s.feed_codex(line),
            Reader::Antigravity => s.feed_antigravity(line),
        }
    }

    /// Looks for what is kept beside a helper's transcript, and not in it.
    pub(crate) fn ask_about(self, s: &mut Session) {
        match self {
            Reader::Claude => claude::ask_about(s),
            Reader::Codex => {}
            Reader::Antigravity => antigravity::ask_about(s),
        }
    }
}

/// The agent of everything that does not name one: what older HUDs and hooks send is Claude Code's.
pub const CLAUDE: &str = "claude";

pub(crate) fn parse_ts(rec: &Map<String, Value>) -> Option<f64> {
    let t = rec.get("timestamp")?.as_str().filter(|t| !t.is_empty())?;
    let dt = chrono::DateTime::parse_from_rfc3339(t).ok()?;
    Some(dt.timestamp_micros() as f64 / 1e6)
}

pub(crate) fn now_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Python truthiness of a JSON value.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Non-empty string value (Python `d.get(k) or ...` for strings).
pub(crate) fn str_or_none(m: &Map<String, Value>, k: &str) -> Option<String> {
    m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

pub(crate) fn str_or(m: &Map<String, Value>, k: &str, default: &str) -> String {
    m.get(k).and_then(Value::as_str).unwrap_or(default).to_owned()
}

/// `path` as the agent wrote it, seen from `cwd` unless it is a whole path.
fn whole_path(cwd: Option<&str>, path: &str) -> String {
    let b = path.as_bytes();
    let whole = path.starts_with(['/', '\\', '~']) || (b.len() > 2 && b[1] == b':');
    match cwd.filter(|c| !whole && !c.is_empty()) {
        Some(cwd) => {
            let sep = if cwd.contains('\\') { '\\' } else { '/' };
            format!("{}{sep}{}", cwd.trim_end_matches(['/', '\\']), path.trim_start_matches("./"))
        }
        None => path.to_owned(),
    }
}
