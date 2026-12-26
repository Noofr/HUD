//! Antigravity's transcripts, `~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`. Their format is
//! not documented: what is read here was seen in files of version 1.6, and anything unknown is passed over.
use std::path::Path;

use serde_json::{Map, Value};

use super::{str_or, str_or_none, truthy};
use crate::tracker::{Phase, Session, TouchKind, UsageRow};

/// A record of the transcript carries its time under this name.
fn time_of(rec: &Map<String, Value>) -> Option<f64> {
    let t = chrono::DateTime::parse_from_rfc3339(rec.get("created_at")?.as_str()?).ok()?;
    Some(t.timestamp_micros() as f64 / 1e6)
}

/// What the user wrote, without what Antigravity adds around it.
fn request(content: &str) -> &str {
    let text = content.split_once("<USER_REQUEST>").map_or(content, |(_, t)| t);
    text.split_once("</USER_REQUEST>").map_or(text, |(t, _)| t).trim()
}

/// A tool's argument: each is JSON of its own, inside a string.
fn argument(args: &Map<String, Value>, key: &str) -> Option<String> {
    let raw = args.get(key)?.as_str()?;
    let text = serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_owned());
    (!text.is_empty()).then_some(text)
}

fn tool_kind(name: &str) -> Option<TouchKind> {
    match name {
        "read_file" | "view_file" => Some(TouchKind::Read),
        "edit_file" | "write_file" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" => Some(TouchKind::Write),
        _ => None,
    }
}

/// The folder of the repository `file` is in.
fn repository(file: &Path) -> Option<String> {
    let dir = file.ancestors().skip(1).find(|d| d.join(".git").exists())?;
    Some(dir.to_string_lossy().into_owned())
}

/// The folder that a request was typed in. Antigravity keeps the ones typed in its window in `history.jsonl`.
fn typed_in(transcript: &Path, request: &str) -> Option<String> {
    let text = std::fs::read_to_string(transcript.ancestors().nth(5)?.join("history.jsonl")).ok()?;
    let rows = text.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok());
    let row = rows.into_iter().find(|r| r["display"].as_str().is_some_and(|d| d.trim() == request))?;
    str_or_none(row.as_object()?, "workspace")
}

/// The conversation that sent a message, as the text says it: `[Message] ... sender=<id> ...`.
fn sender(content: &str) -> Option<String> {
    let id = content.split_once("[Message] ")?.1.lines().next()?.split_once(" sender=")?.1.split_whitespace().next()?;
    Some(id.to_owned())
}

/// `brain/<who started it>/.system_generated/subagents/<helper>.json` says what a helper is for.
pub(super) fn ask_about(s: &mut Session) {
    let Some(brain) = s.path.ancestors().nth(4) else { return };
    let (own, name) = (Path::new(".system_generated").join("subagents"), format!("{}.json", s.id));
    let said = |boss: &str| std::fs::read_to_string(brain.join(boss).join(&own).join(&name)).ok();
    // the helpers of a swarm hear first from "system"
    let found = s.helper.boss.as_deref().and_then(|b| Some((b.to_owned(), said(b)?))).or_else(|| {
        let all = std::fs::read_dir(brain).ok()?.filter_map(|d| d.ok()?.file_name().into_string().ok());
        all.into_iter().find_map(|b| said(&b).map(|text| (b, text)))
    });
    let Some((boss, text)) = found else { return };
    let Ok(Value::Object(about)) = serde_json::from_str::<Value>(&text) else { return };
    let empty = Map::new();
    let is = about.get("subagentDescriptor").and_then(Value::as_object).unwrap_or(&empty);
    s.helper.depth = 1;
    s.helper.boss = Some(boss);
    s.helper.desc = str_or(is, "role", "");
    s.helper.kind = str_or(is, "typeName", "");
}

impl Session {
    pub(super) fn feed_antigravity(&mut self, line: &str) {
        let Ok(Value::Object(rec)) = serde_json::from_str::<Value>(line) else { return };
        // a conversation begins with what the user wrote, and a helper's with a message from who started it
        if self.last_ts == 0.0 && rec.get("type").and_then(Value::as_str) == Some("SYSTEM_MESSAGE") {
            self.sub = true;
            self.helper.boss = rec.get("content").and_then(Value::as_str).and_then(sender);
        }
        let ts = time_of(&rec).unwrap_or(self.last_ts);
        self.last_ts = self.last_ts.max(ts);
        match rec.get("type").and_then(Value::as_str) {
            Some("USER_INPUT") => {
                let text = request(rec.get("content").and_then(Value::as_str).unwrap_or(""));
                if !text.is_empty() {
                    self.cwd = self.cwd.take().or_else(|| typed_in(&self.path, text));
                    self.last_prompt = Some(text.to_owned());
                }
                self.phase = Phase::Working;
            }
            Some("PLANNER_RESPONSE") => self.on_antigravity_answer(&rec, ts),
            Some(_) => self.phase = Phase::Working, // what a tool gave back
            None => return,
        }
        if matches!(rec.get("status").and_then(Value::as_str), Some("CANCELED")) {
            self.phase = Phase::Waiting;
        }
    }

    fn on_antigravity_answer(&mut self, rec: &Map<String, Value>, ts: f64) {
        self.model = str_or_none(rec, "model").or(self.model.take());
        let n = |k: &str| rec.get(k).and_then(Value::as_u64);
        if let Some(output) = n("output_tokens") {
            let step = n("step_index").unwrap_or(0);
            let row = UsageRow { ts, input: n("input_tokens").unwrap_or(0), output, cache_write: 0, cache_read: n("cache_read_tokens").unwrap_or(0) };
            self.usage.insert(format!("{} {step}", self.id), row);
        }
        for call in rec.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let Some(kind) = call["name"].as_str().and_then(tool_kind) else { continue };
            let Some(args) = call["args"].as_object() else { continue };
            let path = ["Path", "AbsolutePath", "TargetFile"].iter().find_map(|k| argument(args, k));
            if let Some(path) = path {
                self.cwd = self.cwd.take().or_else(|| repository(Path::new(&path)));
                self.touch(path, kind, ts);
            }
        }
        self.phase = if truthy(rec.get("tool_calls")) { Phase::Working } else { Phase::Waiting };
    }
}
