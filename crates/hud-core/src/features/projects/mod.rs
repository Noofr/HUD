//! The projects' status files.

pub mod status;

use super::brain::graph::{list_projects, status_dir};
use super::Keep::{self, Only, Whole};
use super::{whole, Ask, Feature, Form, Reply, Topic};
use crate::api::{blocking, str_of, AppState};
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Projects;

const STATUS_FOR_WEB: Keep = Only(&[
    ("stage", Whole),
    ("milestones", Only(&[("due", Whole), ("done", Whole)])),
    ("done", Whole),
    ("total", Whole),
]);
const FOR_WEB: Keep = Only(&[("projects", Only(&[("name", Whole), ("mtime", Whole), ("status", STATUS_FOR_WEB)]))]);

#[async_trait]
impl Feature for Projects {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic {
            for_modules: whole("your projects with their folders, next steps and milestones"),
            for_web: Some(Form { about: "project names, stages and dates", reduce: |v| FOR_WEB.of(&v) }),
            live: Some(Duration::from_secs(10)),
            ..Topic::new("projects", "projects", Duration::from_secs(30))
        }] }
    }

    async fn read(&self, _topic: &str, _ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let c = core.clone();
        Reply::found(blocking(move || projects_json(&c)).await)
    }

    fn actions(&self) -> &'static [&'static str] {
        &["projects/status"]
    }

    async fn act(&self, _action: &str, body: &Map<String, Value>, core: &Arc<AppState>) -> Reply {
        let (c, body) = (core.clone(), body.clone());
        match blocking(move || edit_status(&c, &body)).await {
            None => Reply::not_found(),
            Some(Ok(status)) => Reply::json(200, json!({"ok": true, "status": status})),
            Some(Err(msg)) => Reply::json(400, json!({"ok": false, "error": msg})),
        }
    }
}

/// The listed project roots and the status folder, from `brain.folders`.
pub fn roots(core: &AppState) -> (Vec<PathBuf>, Option<PathBuf>) {
    let folders: Vec<PathBuf> = core.cfg().brain.folders.iter().map(PathBuf::from).collect();
    let home = crate::machine::real_home();
    (
        list_projects(&folders, &home),
        status_dir(&folders, &home),
    )
}

fn projects_json(core: &AppState) -> Value {
    let (roots, dir) = roots(core);
    let list: Vec<Value> = roots
        .iter()
        .map(|r| {
            let name = r
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let file = dir.as_ref().map(|d| d.join(format!("{name}.md")));
            let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
            let mtime = file
                .as_ref()
                .and_then(|f| std::fs::metadata(f).ok())
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64());
            json!({
                "name": name,
                "root": r.to_string_lossy(),
                "status": text.map(|t| status::parse(&t).to_json()),
                "mtime": mtime,
            })
        })
        .collect();
    json!({ "projects": list })
}

/// Apply one dashboard edit to a project's status file. `Err` carries the message shown to the user.
fn edit_status(core: &AppState, body: &Map<String, Value>) -> Result<Value, &'static str> {
    let name = str_of(body.get("name"));
    let (roots, dir) = roots(core);
    let known = !name.is_empty()
        && !name.contains(['/', '\\'])
        && !name.contains("..")
        && roots
            .iter()
            .any(|r| r.file_name().is_some_and(|n| n.to_string_lossy() == name));
    let dir = dir.filter(|_| known).ok_or("Unknown project")?;
    let file = dir.join(format!("{name}.md"));
    // one at a time: each reads the file and writes all of it
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if std::fs::metadata(&file).is_ok_and(|m| !m.is_file()) {
        return Err("Could not save"); // a pipe would keep all edits waiting
    }
    let mut text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => status::TEMPLATE.to_string(),
        Err(e) => {
            crate::logs::append_capped(&core.paths.ui_log, &format!("status: read failed: {e}"));
            return Err("Could not save");
        }
    };
    if let Some(stage) = body.get("stage").and_then(Value::as_str) {
        let st = status::Stage::parse(stage).ok_or("Unknown stage")?;
        text = status::set_field(&text, "stage", st.as_str());
    }
    if let Some(next) = body.get("next").and_then(Value::as_str) {
        text = status::set_field(&text, "next", next.trim());
    }
    if let Some(t) = body.get("toggle") {
        let index = t
            .get("index")
            .and_then(Value::as_u64)
            .ok_or("File changed, refresh")?;
        let expect = t.get("text").and_then(Value::as_str).unwrap_or("");
        let was_done = t.get("done").and_then(Value::as_bool).ok_or("File changed, refresh")?;
        text = status::toggle(&text, index as usize, expect, was_done)?;
    }
    let tmp = dir.join(format!(".{name}.md.tmp"));
    let saved = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&tmp, &text))
        .and_then(|_| crate::platform::replace(&tmp, &file));
    if let Err(e) = saved {
        crate::logs::append_capped(&core.paths.ui_log, &format!("status: write failed: {e}"));
        return Err("Could not save");
    }
    Ok(status::parse(&text).to_json())
}
