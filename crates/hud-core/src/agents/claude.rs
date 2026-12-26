//! Claude Code's transcripts (`~/.claude/projects/*/*.jsonl`, and those of its subagents below them).
//! The JSON that comes of it must match `tests/golden/`.
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::{now_s, parse_ts, str_or, str_or_none, truthy};
use crate::tracker::{Agent, Phase, Session, Task, TouchKind, UsageRow};

const INTERRUPTED: &str = "[Request interrupted by user";


fn task_id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"#(\d+)").unwrap())
}
fn agent_id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"agentId:\s*([A-Za-z0-9_-]+)").unwrap())
}
fn notif_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?s)<task-id>([^<]+)</task-id>.*?<status>([^<]+)</status>").unwrap())
}

/// Python `int(x)` for the plan numbers.
fn to_int(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}

fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_object)
            .map(|c| c.get("text").and_then(Value::as_str).unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn file_tool_kind(name: &str) -> Option<TouchKind> {
    match name {
        "Read" => Some(TouchKind::Read),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Some(TouchKind::Write),
        _ => None,
    }
}

/// `agent-<id>.meta.json` lies beside the transcript of each helper.
pub(super) fn ask_about(s: &mut Session) {
    let Ok(text) = std::fs::read_to_string(s.path.with_extension("meta.json")) else { return };
    let Ok(Value::Object(meta)) = serde_json::from_str::<Value>(&text) else { return };
    s.helper.depth = meta.get("spawnDepth").and_then(to_int).and_then(|d| u32::try_from(d).ok()).unwrap_or(1).max(1);
    s.helper.call = str_or_none(&meta, "toolUseId");
    s.helper.desc = str_or(&meta, "description", "");
    s.helper.kind = str_or(&meta, "agentType", "");
}

impl Session {
    /// Whether the line names a helper that is still at work.
    fn names_helper(&self, line: &str) -> bool {
        self.agents.keys().chain(self.mind.agent_by_async_id.keys()).any(|id| line.contains(id.as_str()))
    }

    pub(super) fn feed_claude(&mut self, line: &str) {
        if self.sub && !line.contains("\"assistant\"") && !line.contains(INTERRUPTED) && !self.names_helper(line) {
            return; // mostly tool output, by far the largest part of the file
        }
        let Ok(Value::Object(rec)) = serde_json::from_str::<Value>(line) else { return };
        self.check_notifications(line);
        let typ = rec.get("type").and_then(Value::as_str);
        match typ {
            Some("custom-title") => {
                if let Some(t) = str_or_none(&rec, "customTitle") {
                    self.title = Some(t);
                }
                return;
            }
            Some("agent-name") if self.title.as_deref().is_none_or(str::is_empty) => {
                self.title = rec.get("agentName").and_then(Value::as_str).map(str::to_owned);
                return;
            }
            Some("last-prompt") => {
                self.last_prompt = rec.get("lastPrompt").and_then(Value::as_str).map(str::to_owned);
                return;
            }
            Some("user") | Some("assistant") => {}
            _ => return,
        }
        if !self.sub && truthy(rec.get("isSidechain")) {
            return;
        }
        let ts = parse_ts(&rec);
        if let Some(t) = ts.filter(|t| *t != 0.0) {
            self.last_ts = self.last_ts.max(t);
        }
        if let Some(c) = str_or_none(&rec, "cwd") {
            self.cwd = Some(c);
        }
        let empty = Map::new();
        let msg = rec.get("message").and_then(Value::as_object).unwrap_or(&empty);
        if typ == Some("assistant") {
            self.on_assistant(msg, ts);
            let retries = msg.get("stop_reason").and_then(Value::as_str) == Some("tool_use");
            if truthy(rec.get("isApiErrorMessage")) && !retries {
                self.phase = Phase::Waiting; // the turn ended with an error
            }
        } else {
            self.on_user(msg.get("content"));
        }
    }

    fn on_assistant(&mut self, msg: &Map<String, Value>, ts: Option<f64>) {
        if let Some(m) = str_or_none(msg, "model").filter(|m| !m.starts_with('<')) {
            self.model = Some(m); // `<synthetic>` is Claude Code itself
        }
        let mid = msg.get("id").and_then(Value::as_str).filter(|s| !s.is_empty());
        if let (Some(Value::Object(u)), Some(mid), Some(ts)) = (msg.get("usage"), mid, ts.filter(|t| *t != 0.0)) {
            if !u.is_empty() {
                let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                self.usage.insert(
                    mid.to_owned(),
                    UsageRow {
                        ts,
                        input: n("input_tokens"),
                        output: n("output_tokens"),
                        cache_write: n("cache_creation_input_tokens"),
                        cache_read: n("cache_read_input_tokens"),
                    },
                );
            }
        }
        let (mut has_tool, mut hands_in) = (false, false);
        if let Some(Value::Array(blocks)) = msg.get("content") {
            for block in blocks.iter().filter_map(Value::as_object) {
                if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                    has_tool = true;
                    self.running.insert(str_or(block, "id", ""));
                    let name = str_or(block, "name", "");
                    hands_in |= self.sub && name == "StructuredOutput"; // the last thing a workflow's helper does
                    let empty = Map::new();
                    let inp = block.get("input").and_then(Value::as_object).unwrap_or(&empty);
                    self.on_tool_use(&name, inp, &str_or(block, "id", ""), ts);
                }
            }
        }
        let stop = msg.get("stop_reason");
        if hands_in {
            self.phase = Phase::Waiting;
        } else if has_tool || stop.and_then(Value::as_str) == Some("tool_use") {
            self.phase = Phase::Working;
        } else if stop.and_then(Value::as_str) == Some("end_turn") {
            self.running.clear();
            self.phase = Phase::Waiting;
        } else if truthy(stop) {
            self.phase = Phase::Working;
        }
    }

    fn on_user(&mut self, content: Option<&Value>) {
        self.phase = Phase::Working;
        let Some(Value::Array(blocks)) = content else { return };
        for block in blocks.iter().filter_map(Value::as_object) {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                if str_or(block, "text", "").starts_with(INTERRUPTED) {
                    self.running.clear();
                    self.phase = Phase::Waiting;
                }
                continue;
            }
            let tid = str_or(block, "tool_use_id", "");
            self.running.remove(&tid);
            let text = text_of(block.get("content"));
            if let Some(uid) = self.mind.pending_creates.remove(&tid) {
                if let Some(m) = task_id_re().captures(&text) {
                    if let Some(t) = self.tasks.iter_mut().find(|t| t.uid == uid) {
                        t.id = m[1].to_owned();
                    }
                }
            }
            if self.agents.contains_key(&tid) {
                match agent_id_re().captures(&text) {
                    Some(m) if text.to_lowercase().contains("launched") => {
                        self.mind.agent_by_async_id.insert(m[1].to_owned(), tid); // keeps running in background
                    }
                    _ => {
                        self.agents.shift_remove(&tid);
                    }
                }
            }
        }
    }

    fn check_notifications(&mut self, line: &str) {
        if !line.contains("<task-id>") {
            return;
        }
        let text = line.replace("\\n", "\n");
        for m in notif_re().captures_iter(&text) {
            let status = m[2].trim();
            if ["completed", "failed", "killed", "stopped", "error"].contains(&status) {
                if let Some(tid) = self.mind.agent_by_async_id.remove(m[1].trim()) {
                    self.agents.shift_remove(&tid);
                }
            }
        }
    }

    // ---- task list tools ----------------------------------------------------
    fn on_tool_use(&mut self, name: &str, inp: &Map<String, Value>, tool_id: &str, ts: Option<f64>) {
        if let Some(kind) = file_tool_kind(name) {
            let path = str_or_none(inp, "file_path").or_else(|| str_or_none(inp, "notebook_path"));
            if let Some(path) = path {
                self.touch(path, kind, ts.unwrap_or(0.0));
            }
            return;
        }
        if name == "Agent" || name == "Task" {
            self.agents.insert(
                tool_id.to_owned(),
                Agent {
                    desc: str_or_none(inp, "description").unwrap_or_else(|| "agent".into()),
                    r#type: str_or_none(inp, "subagent_type").unwrap_or_else(|| "general".into()),
                    started: ts.filter(|t| *t != 0.0).unwrap_or_else(now_s),
                },
            );
        } else if name == "TodoWrite" {
            let todos = match inp.get("todos") {
                Some(Value::Array(a)) => a.as_slice(),
                _ => &[],
            };
            let empty = Map::new();
            let tasks: Vec<Task> = todos
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let t = t.as_object().unwrap_or(&empty);
                    let active = t.get("activeForm").and_then(Value::as_str).map(str::to_owned);
                    self.new_task((i + 1).to_string(), str_or(t, "content", ""), str_or(t, "status", "pending"), Some(active))
                })
                .collect();
            self.tasks = tasks;
        } else if name.ends_with("update_plan") {
            self.apply_plan(inp);
        } else if name == "TaskCreate" {
            self.mind.task_seq += 1;
            let content = str_or_none(inp, "subject").unwrap_or_else(|| str_or(inp, "description", ""));
            let active = inp.get("activeForm").and_then(Value::as_str).map(str::to_owned);
            let task = self.new_task(self.mind.task_seq.to_string(), content, "pending".into(), Some(active));
            self.mind.pending_creates.insert(tool_id.to_owned(), task.uid);
            self.tasks.push(task);
        } else if name == "TaskUpdate" {
            let tid = match inp.get("taskId") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            };
            let Some(pos) = self.tasks.iter().position(|t| t.id == tid) else { return };
            if inp.get("status").and_then(Value::as_str) == Some("deleted") {
                self.tasks.remove(pos);
                return;
            }
            let t = &mut self.tasks[pos];
            if let Some(s) = str_or_none(inp, "status") {
                t.status = s;
            }
            if let Some(s) = str_or_none(inp, "subject") {
                t.content = s;
            }
            if let Some(s) = str_or_none(inp, "activeForm") {
                t.active = Some(s);
                t.has_active = true;
            }
        }
    }

    fn apply_plan(&mut self, inp: &Map<String, Value>) {
        if let Some(Value::Array(items)) = inp.get("items") {
            let empty = Map::new();
            let tasks: Vec<Task> = items
                .iter()
                .enumerate()
                .map(|(i, it)| {
                    let it = it.as_object().unwrap_or(&empty);
                    self.new_task((i + 1).to_string(), str_or(it, "content", ""), str_or(it, "status", "pending"), None)
                })
                .collect();
            self.tasks = tasks;
            return;
        }
        if truthy(inp.get("advance")) {
            if let Some(cur) = self.tasks.iter_mut().find(|t| t.status == "in_progress") {
                cur.status = "completed".into();
            }
            if let Some(nxt) = self.tasks.iter_mut().find(|t| t.status == "pending") {
                nxt.status = "in_progress".into();
            }
        }
        if let Some(Value::Array(done)) = inp.get("done") {
            for n in done.iter().filter_map(to_int) {
                if n >= 1 && (n as usize) <= self.tasks.len() {
                    self.tasks[n as usize - 1].status = "completed".into();
                }
            }
        }
        let start = inp.get("start");
        if truthy(start) {
            if let Some(n) = start.and_then(to_int).filter(|n| *n >= 1 && (*n as usize) <= self.tasks.len()) {
                for t in self.tasks.iter_mut().filter(|t| t.status == "in_progress") {
                    t.status = "pending".into();
                }
                self.tasks[n as usize - 1].status = "in_progress".into();
            }
        }
    }
}
