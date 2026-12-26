//! The newest file touches across all sessions.

use super::Keep::{self, Only, Whole};
use super::{whole, Ask, Feature, Form, Reply, Topic};
use crate::api::{blocking, AppState};
use crate::tracker::Tracker;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const ACTIVITY_MAX: usize = 60;

/// `path` relative to `cwd` when inside it, else only the file name: never an absolute path.
fn short_path<'a>(path: &'a str, cwd: Option<&str>) -> &'a str {
    let sep = ['/', '\\'];
    let cwd = cwd.unwrap_or("").trim_end_matches(sep);
    let inside = Some(cwd)
        .filter(|c| !c.is_empty())
        .and_then(|c| path.strip_prefix(c))
        .filter(|rest| rest.starts_with(sep))
        .map(|rest| rest.trim_start_matches(sep))
        .filter(|rest| !rest.is_empty() && !rest.split(sep).any(|part| part == ".."));
    inside.unwrap_or_else(|| path.rsplit(sep).next().unwrap_or(""))
}

/// The newest file touches across all sessions; a subagent's belong to its session.
pub fn activity(tracker: &Tracker, limit: usize) -> Value {
    let mut all: Vec<_> = tracker.transcripts().flat_map(|s| s.touches.iter().map(move |t| (s, t))).collect();
    all.sort_by(|a, b| b.1.ts.total_cmp(&a.1.ts));
    let items: Vec<Value> = all
        .into_iter()
        .take(limit.min(ACTIVITY_MAX))
        .map(|(s, t)| {
            let snap = tracker.owner(s).snapshot(t.ts);
            json!({"ts": t.ts, "kind": t.kind, "path": short_path(&t.path, s.cwd.as_deref()),
                   "project": snap.project, "session": snap.title})
        })
        .collect();
    json!({"items": items})
}

pub struct Activity;

const FOR_WEB: Keep = Only(&[("items", Only(&[("ts", Whole), ("kind", Whole), ("project", Whole)]))]);

#[async_trait]
impl Feature for Activity {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic {
            for_modules: whole("the files and commands of your sessions"),
            for_web: Some(Form { about: "what kind of change was made in which project, and when", reduce: |v| FOR_WEB.of(&v) }),
            live: Some(Duration::from_secs(5)),
            ..Topic::new("activity", "activity", Duration::from_secs(5))
        }] }
    }

    async fn read(&self, _topic: &str, _ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let c = core.clone();
        Reply::found(blocking(move || activity(&c.lock_tracker(), ACTIVITY_MAX)).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_returns_an_absolute_path() {
        assert_eq!(short_path("/w/p/src/a.rs", Some("/w/p/")), "src/a.rs");
        assert_eq!(short_path("C:\\w\\p\\src\\a.rs", Some("C:\\w\\p")), "src\\a.rs");
        assert_eq!(short_path("/w/pp/a.rs", Some("/w/p")), "a.rs");
        assert_eq!(short_path("/w/p/../secret/a.rs", Some("/w/p")), "a.rs");
        assert_eq!(short_path("/etc/hosts", Some("/")), "hosts");
        assert_eq!(short_path("/w/p/a.rs", None), "a.rs");
    }
}
