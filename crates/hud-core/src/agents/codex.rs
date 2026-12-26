//! Codex's transcripts, `~/.codex/sessions/<year>/<month>/<day>/rollout-<time>-<id>.jsonl`. Their format is not documented:
//! what is read here was seen in files of versions 0.179 and 0.180, and anything unknown is passed over.
use serde_json::{json, Map, Value};

use super::{parse_ts, str_or, str_or_none, whole_path};
use crate::tracker::{Helper, Phase, Session, TouchKind, UsageRow};

/// The id at the end of `rollout-<time>-<id>`.
pub(super) fn session_id(stem: &str) -> String {
    let from = stem.len().saturating_sub(36);
    match stem.get(from..) {
        Some(id) if id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') => id.to_owned(),
        _ => stem.to_owned(),
    }
}

fn number(m: &Map<String, Value>, k: &str) -> u64 {
    m.get(k).and_then(Value::as_u64).unwrap_or(0)
}

/// Codex counts what came from the cache as input too; Claude Code and the HUD do not.
fn tokens(u: &Map<String, Value>, ts: f64) -> UsageRow {
    let (read, write) = (number(u, "cached_input_tokens"), number(u, "cache_write_input_tokens"));
    let input = number(u, "input_tokens").saturating_sub(read + write);
    UsageRow { ts, input, output: number(u, "output_tokens"), cache_write: write, cache_read: read }
}

/// The plan's windows, shortest first; `None` when there are none, as with a model of one's own.
fn windows(limits: &Map<String, Value>) -> Option<Value> {
    if limits.get("limit_id").and_then(Value::as_str).is_some_and(|id| id != "codex") {
        return None; // the limit of one single model
    }
    let window = |k: &str| {
        let w = limits.get(k)?.as_object()?;
        let resets = w.get("resets_at").and_then(Value::as_i64).and_then(|t| chrono::DateTime::from_timestamp(t, 0));
        Some(json!({
            "minutes": w.get("window_minutes")?.as_u64()?,
            "pct": w.get("used_percent")?.as_f64()?,
            "resets_at": resets.map(|t| t.to_rfc3339()),
        }))
    };
    let mut all: Vec<Value> = ["primary", "secondary"].into_iter().filter_map(window).collect();
    all.sort_by_key(|w| w["minutes"].as_u64());
    (!all.is_empty()).then_some(Value::Array(all))
}

fn text_of(content: Option<&Value>) -> String {
    let parts = content.and_then(Value::as_array).into_iter().flatten();
    parts.filter_map(|c| c.get("text")?.as_str()).collect::<Vec<_>>().join("\n").trim().to_owned()
}

/// What a helper's first line says about it.
fn about(p: &Map<String, Value>) -> Helper {
    let empty = Map::new();
    let spawn = p.get("source").and_then(|s| s.get("subagent")?.get("thread_spawn")?.as_object()).unwrap_or(&empty);
    let said = |k: &str| str_or_none(spawn, k).or_else(|| str_or_none(p, k));
    let task = said("agent_path").and_then(|path| Some(path.rsplit('/').next()?.replace('_', " "))).filter(|t| !t.is_empty());
    let name = said("agent_role").or_else(|| said("agent_nickname"));
    Helper {
        boss: said("parent_thread_id"),
        desc: task.or_else(|| name.clone()).unwrap_or_default(),
        kind: name.unwrap_or_default(),
        depth: 1,
        ..Helper::default()
    }
}

impl Session {
    pub(super) fn feed_codex(&mut self, line: &str) {
        let Ok(Value::Object(rec)) = serde_json::from_str::<Value>(line) else { return };
        let Some(p) = rec.get("payload").and_then(Value::as_object) else { return };
        let ts = parse_ts(&rec).unwrap_or(self.last_ts);
        self.last_ts = self.last_ts.max(ts);
        let kind = p.get("type").and_then(Value::as_str).unwrap_or("");
        match rec.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                self.cwd = str_or_none(p, "cwd").or(self.cwd.take());
                let helper = p.get("source").and_then(|s| s.get("subagent")).is_some();
                self.sub = helper || p.get("thread_source").and_then(Value::as_str) == Some("subagent");
                self.helper = if self.sub { about(p) } else { Default::default() };
            }
            Some("turn_context") => {
                self.cwd = str_or_none(p, "cwd").or(self.cwd.take());
                self.model = str_or_none(p, "model").or(self.model.take());
            }
            Some("token_usage_record") => {
                self.mind.names_tokens = true;
                if let (Some(id), Some(u)) = (str_or_none(p, "response_id"), p.get("usage").and_then(Value::as_object)) {
                    self.usage.insert(id, tokens(u, ts));
                }
            }
            Some("event_msg") => self.on_codex_event(kind, p, ts),
            Some("response_item") => self.on_codex_item(kind, p),
            _ => {}
        }
    }

    fn on_codex_event(&mut self, kind: &str, p: &Map<String, Value>, ts: f64) {
        match kind {
            "task_started" => self.phase = Phase::Working,
            "task_complete" | "turn_aborted" => {
                self.running.clear();
                self.phase = Phase::Waiting;
            }
            "thread_name_updated" => self.title = str_or_none(p, "thread_name").or(self.title.take()),
            // from before there were items
            "user_message" => self.last_prompt = str_or_none(p, "message").or(self.last_prompt.take()),
            "token_count" => {
                if let Some(plan) = p.get("rate_limits").and_then(Value::as_object).and_then(windows) {
                    self.plan = Some((ts, plan));
                }
                let last = p.get("info").and_then(|i| i.get("last_token_usage")).and_then(Value::as_object);
                if let (false, Some(u)) = (self.mind.names_tokens, last) {
                    self.usage.insert(format!("{} {ts}", self.id), tokens(u, ts));
                }
            }
            "item_completed" => {
                if let Some(item) = p.get("item").and_then(Value::as_object) {
                    self.on_codex_done(item, ts);
                }
            }
            _ => {}
        }
    }

    fn on_codex_done(&mut self, item: &Map<String, Value>, ts: f64) {
        match item.get("type").and_then(Value::as_str) {
            Some("UserMessage") => {
                let text = text_of(item.get("content"));
                if !text.is_empty() {
                    self.last_prompt = Some(text);
                }
            }
            Some("FileChange") => {
                for path in item.get("changes").and_then(Value::as_object).into_iter().flat_map(Map::keys) {
                    self.touch(whole_path(self.cwd.as_deref(), path), TouchKind::Write, ts);
                }
            }
            Some("CommandExecution") => {
                let parts = item.get("parsed_cmd").and_then(Value::as_array).into_iter().flatten();
                for part in parts.filter_map(Value::as_object).filter(|c| str_or(c, "type", "") == "read") {
                    if let Some(path) = str_or_none(part, "path") {
                        self.touch(whole_path(self.cwd.as_deref(), &path), TouchKind::Read, ts);
                    }
                }
            }
            _ => {}
        }
    }

    fn on_codex_item(&mut self, kind: &str, p: &Map<String, Value>) {
        let Some(call) = str_or_none(p, "call_id") else { return };
        if kind.ends_with("_output") {
            self.running.remove(&call);
        } else if kind.ends_with("_call") {
            self.running.insert(call);
            if str_or(p, "name", "") == "update_plan" {
                self.on_codex_plan(&str_or(p, "arguments", ""));
            }
        }
    }

    /// The task list, which comes whole each time.
    fn on_codex_plan(&mut self, arguments: &str) {
        let Ok(args) = serde_json::from_str::<Value>(arguments) else { return };
        let Some(plan) = args.get("plan").and_then(Value::as_array) else { return };
        let steps: Vec<(String, String)> = plan
            .iter()
            .filter_map(Value::as_object)
            .map(|s| (str_or(s, "step", ""), str_or(s, "status", "pending")))
            .collect();
        self.tasks = steps.into_iter().enumerate().map(|(i, (step, status))| self.new_task((i + 1).to_string(), step, status, None)).collect();
    }
}
