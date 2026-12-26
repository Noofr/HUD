//! One transcript of an agent, read incrementally. What its lines mean is in `crate::agents`, a file for each agent.
//! For Claude Code the JSON it produces must match `tests/golden/`.
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;

use indexmap::IndexMap;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::agents::Reader;

pub const ACTIVE_WINDOW_S: f64 = 1800.0;
pub const TOUCHES_KEPT: usize = 50;
pub const STALE_WORKING_S: f64 = 300.0;
/// How long a tool may run without a word while its agent stays open.
pub(super) const LONG_TOOL_S: f64 = 86400.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Working,
    Waiting,
    Idle,
}

/// A task-list entry. `active` is only serialised for tasks that came from
/// `TodoWrite`/`TaskCreate` (Python gives `update_plan` tasks no such key).
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: String,
    pub content: String,
    pub status: String,
    pub active: Option<String>,
    pub(crate) has_active: bool,
    pub(crate) uid: u64,
}

impl Serialize for Task {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Task", if self.has_active { 4 } else { 3 })?;
        st.serialize_field("id", &self.id)?;
        st.serialize_field("content", &self.content)?;
        st.serialize_field("status", &self.status)?;
        if self.has_active {
            st.serialize_field("active", &self.active)?;
        }
        st.end()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Agent {
    pub desc: String,
    pub r#type: String,
    pub started: f64,
}

impl Agent {
    pub(super) fn snapshot(&self, id: &str, depth: u32) -> AgentSnap {
        AgentSnap { id: id.into(), desc: self.desc.clone(), r#type: self.r#type.clone(), started: self.started, depth }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UsageRow {
    pub ts: f64,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileStat {
    pub reads: u64,
    pub writes: u64,
    pub last: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TouchKind {
    Read,
    Write,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Touch {
    pub path: String,
    pub kind: TouchKind,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSnap {
    pub id: String,
    pub desc: String,
    pub r#type: String,
    pub started: f64,
    /// 1 for a helper of the session, 2 for a helper of that one, and so on.
    pub depth: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionSnap {
    pub id: String,
    /// Which agent's session it is, and its name to show.
    pub agent: String,
    pub agent_name: String,
    /// The model that answered last, as the agent calls it.
    pub model: Option<String>,
    pub project: String,
    pub cwd: Option<String>,
    pub title: String,
    pub phase: Phase,
    pub last_ts: f64,
    pub tasks: Vec<Task>,
    pub agents: Vec<AgentSnap>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryRow {
    pub id: String,
    pub agent: String,
    pub agent_name: String,
    pub model: Option<String>,
    pub project: String,
    pub cwd: Option<String>,
    pub title: String,
    pub last_ts: f64,
    pub phase: Phase,
    pub live: bool,
    pub done: usize,
    pub total: usize,
    pub last_task: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub path: PathBuf,
    pub reader: Reader,
    pub id: String,
    pub model: Option<String>,
    /// How much of the plan is used, when the transcript says so: when it was said, and what.
    pub plan: Option<(f64, Value)>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub last_prompt: Option<String>,
    pub last_ts: f64,
    pub phase: Phase,
    pub tasks: Vec<Task>,
    pub agents: IndexMap<String, Agent>,
    pub usage: HashMap<String, UsageRow>,
    pub files: HashMap<String, FileStat>,
    pub touches: Vec<Touch>,
    /// A helper's transcript: another session started it.
    pub sub: bool,
    pub(crate) helper: Helper,
    /// Tools that were started and have no result yet.
    pub(crate) running: HashSet<String>,
    /// What else its reader has to keep in mind.
    pub(crate) mind: Mind,
    offset: u64,
    /// Which file was read: another one can take its place under the same name.
    file: u64,
    partial: Vec<u8>,
}

/// What is known of a helper besides what it did.
#[derive(Debug, Clone, Default)]
pub(crate) struct Helper {
    /// The id of the session that started it. Those of Claude Code lie in that session's folder instead.
    pub boss: Option<String>,
    /// The call that started it, in Claude Code. The helpers of a workflow have none.
    pub call: Option<String>,
    /// Whether what follows was found, and in Claude Code also its place: 1 for a helper of the session itself.
    pub depth: u32,
    pub desc: String,
    pub kind: String,
    /// The time of its first line.
    pub started: f64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Mind {
    pub task_seq: u64,
    pub uid_seq: u64,
    /// tool_use id -> uid of the task it created (Python holds the dict itself)
    pub pending_creates: HashMap<String, u64>,
    pub agent_by_async_id: HashMap<String, String>,
    /// The transcript names the tokens of each answer, so its running totals do not count.
    pub names_tokens: bool,
}

impl Session {
    pub fn new(path: PathBuf) -> Session {
        Session::of(Reader::Claude, path)
    }

    pub fn of(reader: Reader, path: PathBuf) -> Session {
        let id = reader.session_id(&path);
        Session {
            path,
            reader,
            id,
            model: None,
            plan: None,
            cwd: None,
            title: None,
            last_prompt: None,
            last_ts: 0.0,
            phase: Phase::Idle,
            tasks: Vec::new(),
            agents: IndexMap::new(),
            usage: HashMap::new(),
            files: HashMap::new(),
            touches: Vec::new(),
            sub: false,
            helper: Helper::default(),
            running: HashSet::new(),
            mind: Mind::default(),
            offset: 0,
            file: 0,
            partial: Vec::new(),
        }
    }

    pub fn subagent(path: PathBuf) -> Session {
        Session { sub: true, ..Session::new(path) }
    }

    pub fn feed_line(&mut self, line: &str) {
        self.reader.feed(self, line);
        if self.helper.started == 0.0 {
            self.helper.started = self.last_ts;
        }
    }

    /// A file was read or changed at `ts`.
    pub(crate) fn touch(&mut self, path: String, kind: TouchKind, ts: f64) {
        let f = self.files.entry(path.clone()).or_insert(FileStat { reads: 0, writes: 0, last: 0.0 });
        if kind == TouchKind::Read {
            f.reads += 1;
        } else {
            f.writes += 1;
        }
        f.last = f.last.max(ts);
        self.touches.push(Touch { path, kind, ts });
        if self.touches.len() > TOUCHES_KEPT {
            self.touches.drain(..self.touches.len() - TOUCHES_KEPT);
        }
    }

    pub(crate) fn new_task(&mut self, id: String, content: String, status: String, active: Option<Option<String>>) -> Task {
        self.mind.uid_seq += 1;
        Task { id, content, status, has_active: active.is_some(), active: active.flatten(), uid: self.mind.uid_seq }
    }

    /// Whether a tool it started has not answered yet.
    pub fn runs_tool(&self) -> bool {
        !self.running.is_empty()
    }

    // ---- incremental reading ------------------------------------------------
    /// The same transcript with nothing read yet.
    pub(super) fn afresh(&self) -> Session {
        Session { sub: self.sub, ..Session::of(self.reader, self.path.clone()) }
    }

    /// The file was cut short, or another one took its place.
    fn replaced(&self, meta: &std::fs::Metadata) -> bool {
        self.offset > 0 && (meta.len() < self.offset || crate::platform::file_id(meta) != self.file)
    }

    /// How much `poll` has to read; `None` when the file is as it was.
    pub(super) fn unread(&self, meta: &std::fs::Metadata) -> Option<u64> {
        if self.replaced(meta) {
            return Some(meta.len());
        }
        (meta.len() - self.offset > 0).then(|| meta.len() - self.offset)
    }

    /// Reads what was appended since the last call. True when the file changed.
    pub fn poll(&mut self) -> bool {
        let Ok(meta) = std::fs::metadata(&self.path) else { return false };
        let size = meta.len();
        if self.replaced(&meta) {
            *self = self.afresh();
        }
        self.file = crate::platform::file_id(&meta);
        if size == self.offset {
            return false;
        }
        let Ok(mut f) = std::fs::File::open(&self.path) else { return false };
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return false;
        }
        // Line by line: a first read of a transcript can be over 100 MB, and must not sit in memory whole.
        let mut r = BufReader::new(f.take(size - self.offset));
        let mut line = std::mem::take(&mut self.partial);
        while let Ok(n @ 1..) = r.read_until(b'\n', &mut line) {
            self.offset += n as u64;
            if line.last() == Some(&b'\n') {
                let raw = &line[..line.len() - 1];
                if !raw.trim_ascii().is_empty() {
                    self.feed_line(&String::from_utf8_lossy(raw));
                }
                line.clear();
            }
        }
        line.shrink_to_fit(); // empty, or a line that is still being written: not the room that the longest one took
        self.partial = line;
        if self.sub && self.helper.depth == 0 {
            self.reader.ask_about(self);
        }
        true
    }

    // ---- output -------------------------------------------------------------
    fn project(&self) -> String {
        let cwd = self.cwd.as_deref().unwrap_or("").trim_end_matches(['\\', '/']);
        let base = cwd.rsplit(['\\', '/']).next().unwrap_or("");
        if !base.is_empty() || self.reader != Reader::Claude {
            return base.to_owned(); // only Claude Code's folders are named after the project
        }
        self.path
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn title_text(&self) -> String {
        if let Some(t) = self.title.as_deref().filter(|t| !t.is_empty()) {
            return t.to_owned();
        }
        let p: String = self.last_prompt.as_deref().unwrap_or("").chars().take(80).collect();
        if p.is_empty() {
            "Untitled session".into()
        } else {
            p
        }
    }

    fn phase_at(&self, now: f64) -> Phase {
        if self.phase == Phase::Working && now - self.last_ts > STALE_WORKING_S {
            Phase::Idle // no output for 5 min: probably interrupted/closed
        } else {
            self.phase
        }
    }

    pub fn snapshot(&self, now: f64) -> SessionSnap {
        SessionSnap {
            id: self.id.clone(),
            agent: self.reader.id().into(),
            agent_name: self.reader.name().into(),
            model: self.model.clone(),
            project: self.project(),
            cwd: self.cwd.clone(),
            title: self.title_text(),
            phase: self.phase_at(now),
            last_ts: self.last_ts,
            tasks: self.tasks.clone(),
            agents: self
                .agents
                .iter()
                .map(|(id, a)| a.snapshot(id, 1))
                .collect(),
        }
    }

    /// It has work to do and was heard of lately. A tool may be silent for long where its end is always written down.
    pub(super) fn runs(&self, now: f64, lists_processes: bool) -> bool {
        let long = lists_processes && self.reader == Reader::Codex && self.runs_tool();
        self.phase == Phase::Working && now - self.last_ts <= if long { LONG_TOOL_S } else { STALE_WORKING_S }
    }

    /// This helper as the session that it works for shows it.
    pub(super) fn as_helper(&self, depth: u32) -> AgentSnap {
        let h = &self.helper;
        let desc = if h.desc.is_empty() { "agent" } else { &h.desc };
        AgentSnap { id: self.id.clone(), desc: desc.into(), r#type: h.kind.clone(), started: h.started, depth }
    }

    /// One line of history: what this session was about and how far it got.
    pub fn summary(&self, now: f64) -> HistoryRow {
        let snap = self.snapshot(now);
        let tasks = &self.tasks;
        let done = tasks.iter().filter(|t| t.status == "completed").count();
        let cur = tasks
            .iter()
            .find(|t| t.status == "in_progress")
            .or_else(|| tasks.iter().rev().find(|t| t.status == "completed"))
            .or_else(|| tasks.first());
        let last_task = cur.map(|c| {
            c.active
                .as_deref()
                .filter(|a| c.status == "in_progress" && !a.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| c.content.clone())
        });
        HistoryRow {
            id: snap.id,
            agent: snap.agent,
            agent_name: snap.agent_name,
            model: snap.model,
            project: snap.project,
            cwd: self.cwd.clone(),
            title: snap.title,
            last_ts: self.last_ts,
            phase: snap.phase,
            live: now - self.last_ts <= ACTIVE_WINDOW_S && snap.phase != Phase::Idle,
            done,
            total: tasks.len(),
            last_task,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn keeps_no_room_for_lines_that_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{"content":"{}"}}}}"#, "a".repeat(300_000)).unwrap();
        let mut s = Session::new(path);
        assert!(s.poll());
        assert_eq!(s.partial.capacity(), 0, "one for each of a thousand transcripts");
        f.write_all(br#"{"type":"#).unwrap();
        assert!(s.poll());
        assert_eq!(s.partial, br#"{"type":"#);
    }
}
