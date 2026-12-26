mod support;
use hud_core::agents::Reader;
use hud_core::procs::is_claude_code;
use hud_core::tracker::{OpenDir, OpenDirs, OpenSession, Phase, Tracker, Usage};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Claude Code open in these folders since long ago.
fn dirs_of(v: Vec<&str>) -> OpenDirs {
    open_since(v, 0.0)
}

fn open_since(v: Vec<&str>, since: f64) -> OpenDirs {
    let v: Vec<OpenDir> = v.into_iter().map(|d| OpenDir { agent: Reader::Claude, dir: d.into(), since, session: None }).collect();
    Arc::new(move || Some(v.clone()))
}

fn trackers_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/trackers")
}

fn waiting_line(cwd: &str, ts: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","cwd":{cwd:?},"message":{{"id":"m","stop_reason":"end_turn","content":[{{"type":"text","text":"done"}}]}}}}"#
    )
}

fn write(dir: &Path, name: &str, cwd: &str, ts: &str) -> PathBuf {
    std::fs::create_dir_all(dir.join("proj")).unwrap();
    let p = dir.join("proj").join(format!("{name}.jsonl"));
    std::fs::write(&p, waiting_line(cwd, ts) + "\n").unwrap();
    p
}

/// A clock at which every file the tests write is far too old to follow.
const LONG_AFTER: f64 = 4e9;

/// One transcript row: `kind` is `assistant` or `user`; `ago` is seconds before `NOW`.
fn row(kind: &str, id: &str, ago: u64, sidechain: bool, message: Value) -> String {
    let ts = format!("2026-12-02T{:02}:{:02}:{:02}Z", (86400 - ago) / 3600, (86400 - ago) % 3600 / 60, (86400 - ago) % 60);
    let mut m = json!({"id": id});
    m.as_object_mut().unwrap().extend(message.as_object().unwrap().clone());
    json!({"type": kind, "timestamp": ts, "cwd": "/work/proj", "isSidechain": sidechain, "message": m}).to_string()
}

fn save(path: &Path, rows: &[String]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, rows.join("\n") + "\n").unwrap();
}

/// An assistant row that runs a tool and has no result yet.
fn runs(id: &str, ago: u64, tool: &str, input: Value) -> String {
    row("assistant", id, ago, false, json!({"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]}))
}

/// A session (`proj/main.jsonl`) and one subagent of it that used 100 tokens and edited a file.
fn with_subagent(root: &Path, parent_ago: u64, sub_ago: u64) -> PathBuf {
    let usage = |n: u64| json!({"input_tokens": n});
    let mut parent = json!({"stop_reason": "tool_use", "usage": usage(10)});
    parent["content"] = json!([{"type": "tool_use", "id": "t", "name": "Agent", "input": {"description": "look"}}]);
    save(&root.join("proj/main.jsonl"), &[row("assistant", "p1", parent_ago, false, parent)]);
    let edit = json!({"stop_reason": "tool_use", "usage": usage(100),
        "content": [{"type": "tool_use", "id": "e", "name": "Edit", "input": {"file_path": "/work/proj/src/sub.rs"}}]});
    let sub = root.join("proj/main/subagents/agent-1.jsonl");
    save(&sub, &[row("assistant", "s1", sub_ago, true, edit)]);
    sub
}

#[test]
fn subagent_usage_counts() {
    let dir = tempfile::tempdir().unwrap();
    with_subagent(dir.path(), 60, 30);
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    assert_eq!(tr.usage(support::NOW).five_hour.input, 110);
}

#[test]
fn a_subagent_is_not_listed_as_a_session() {
    let dir = tempfile::tempdir().unwrap();
    with_subagent(dir.path(), 60, 30);
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions.len(), 1);
    assert_eq!(tr.history(support::NOW).len(), 1);
    assert_eq!(tr.session_folders().len(), 1);
}

#[test]
fn a_busy_subagent_keeps_its_session_working() {
    let dir = tempfile::tempdir().unwrap();
    with_subagent(dir.path(), 3000, 30); // the parent wrote nothing for 50 minutes
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    let snap = tr.snapshot(support::NOW);
    assert_eq!(snap.sessions.len(), 1);
    assert_eq!(snap.sessions[0].phase, Phase::Working);
    assert_eq!(snap.sessions[0].last_ts, support::NOW - 30.0);
    assert!(tr.history(support::NOW)[0].live);
}

/// What Claude Code says about the helper `n` of the session, beside its transcript.
fn about(root: &Path, n: &str, more: Value) -> PathBuf {
    let sub = root.join(format!("proj/main/subagents/agent-{n}.jsonl"));
    std::fs::create_dir_all(sub.parent().unwrap()).unwrap();
    let mut meta = json!({"agentType": "general-purpose", "description": format!("helper {n}"), "spawnDepth": 1});
    meta.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    std::fs::write(sub.with_extension("meta.json"), meta.to_string()).unwrap();
    sub
}

/// `(what it does, depth)` of the helpers of the one session shown.
fn helpers(root: &Path, now: f64) -> Vec<(String, u32)> {
    let mut tr = Tracker::new(root.to_path_buf(), None);
    tr.poll(now);
    let snap = tr.snapshot(now);
    assert_eq!(snap.sessions.len(), 1);
    snap.sessions[0].agents.iter().map(|a| (a.desc.clone(), a.depth)).collect()
}

#[test]
fn helpers_of_helpers_are_shown_until_they_end() {
    let dir = tempfile::tempdir().unwrap();
    let starts = |id: &str, ago: u64, what: &str| runs(id, ago, "Agent", json!({"description": what}));
    let ends = |id: &str, ago: u64| row("user", id, ago, true, json!({"content": [{"type": "tool_result", "tool_use_id": id, "content": "done"}]}));
    save(&dir.path().join("proj/main.jsonl"), &[starts("t1", 90, "first")]);
    let one = about(dir.path(), "1", json!({"toolUseId": "t1"}));
    let two = about(dir.path(), "2", json!({"toolUseId": "t2", "spawnDepth": 2}));
    save(&one, &[starts("t2", 80, "second")]);
    save(&two, &[runs("b", 70, "Bash", json!({"command": "x"}))]);
    let is = |want: &[(&str, u32)]| assert_eq!(helpers(dir.path(), support::NOW), want.iter().map(|(d, n)| (d.to_string(), *n)).collect::<Vec<_>>());
    is(&[("first", 1), ("second", 2)]);
    save(&one, &[starts("t2", 80, "second"), ends("t2", 60)]);
    is(&[("first", 1)]);
    // it has said its last word, its session has not heard it yet
    save(&one, &[starts("t2", 80, "second"), ends("t2", 60), row("assistant", "e", 50, true, json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": "x"}]}))]);
    is(&[]);
}

#[test]
fn helpers_of_a_workflow_are_shown_while_they_write() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("proj/main.jsonl"), &[runs("w", 90, "Workflow", json!({"script": "x"}))]);
    let sub = about(dir.path(), "9", json!({"inWorkflowRun": true}));
    let bash = runs("b", 70, "Bash", json!({"command": "x"}));
    save(&sub, std::slice::from_ref(&bash));
    assert_eq!(helpers(dir.path(), support::NOW), [("helper 9".to_string(), 1)]);
    save(&sub, &[bash, runs("s", 60, "StructuredOutput", json!({}))]);
    assert_eq!(helpers(dir.path(), support::NOW), [], "that is how it hands in its answer");
}

#[test]
fn a_command_running_for_long_still_works_while_claude_is_open() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("proj/a.jsonl"), &[runs("b", 3 * 3600, "Bash", json!({"command": "train"}))]);
    let phase = |open: Option<OpenDirs>| {
        let mut tr = Tracker::new(dir.path().to_path_buf(), open);
        tr.poll(support::NOW);
        tr.snapshot(support::NOW).sessions.first().map(|s| s.phase)
    };
    assert_eq!(phase(Some(dirs_of(vec!["/work/proj"]))), Some(Phase::Working));
    // that Claude Code started after the command: the one that ran it is gone
    assert_eq!(phase(Some(open_since(vec!["/work/proj"], support::NOW - 60.0))), None);
    assert_eq!(phase(Some(dirs_of(vec!["/other"]))), None);
    assert_eq!(phase(None), None, "no way to tell: the old time limits apply");
}

/// `(session, phase)` of the sessions shown, by name.
fn phases(root: &Path, open: Vec<OpenDir>) -> Vec<(String, Phase)> {
    let mut tr = Tracker::new(root.to_path_buf(), Some(Arc::new(move || Some(open.clone()))));
    tr.poll(support::NOW);
    let mut v: Vec<_> = tr.snapshot(support::NOW).sessions.into_iter().map(|s| (s.id, s.phase)).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// A Claude Code in `/work/proj` that says it has `id` open and has been busy or idle since `ago` seconds.
fn says(id: &str, busy: bool, ago: f64) -> OpenDir {
    OpenDir { agent: Reader::Claude, dir: "/work/proj".into(), since: 0.0, session: Some(OpenSession { id: id.into(), busy: Some(busy), changed: support::NOW - ago }) }
}

#[test]
fn claude_codes_own_word_decides_which_session_is_open() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("proj/build.jsonl"), &[runs("b", 3 * 3600, "Bash", json!({"command": "train"}))]);
    save(&dir.path().join("proj/closed.jsonl"), &[runs("c", 20, "Bash", json!({"command": "ls"}))]);
    // by folder alone the newest one would be taken for the open one
    assert_eq!(phases(dir.path(), vec![says("build", true, 3.0 * 3600.0)]), [("build".into(), Phase::Working), ("closed".into(), Phase::Idle)]);
}

#[test]
fn an_idle_claude_code_is_not_working() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("proj/a.jsonl"), &[row("user", "u", 60, false, json!({"content": "hello"}))]);
    // stopped before the first word: nothing in the transcript says so
    assert_eq!(phases(dir.path(), vec![says("a", false, 50.0)]), [("a".into(), Phase::Waiting)]);
    // an answer from before the last row is out of date
    assert_eq!(phases(dir.path(), vec![says("a", false, 70.0)]), [("a".into(), Phase::Working)]);
}

#[test]
fn a_busy_claude_code_works_before_its_first_row() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:00Z");
    assert_eq!(phases(dir.path(), vec![says("a", true, 5.0)]), [("a".into(), Phase::Working)]);
    assert_eq!(phases(dir.path(), vec![says("a", true, 90.0)]), [("a".into(), Phase::Waiting)]);
}

#[test]
fn a_new_claude_code_in_the_folder_does_not_revive_a_closed_session() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("proj/a.jsonl"), &[runs("b", 60, "Bash", json!({"command": "ls"}))]);
    let started = |ago: f64| vec![OpenDir { agent: Reader::Claude, dir: "/work/proj".into(), since: support::NOW - ago, session: None }];
    assert_eq!(phases(dir.path(), started(30.0)), [("a".into(), Phase::Idle)]);
    assert_eq!(phases(dir.path(), started(90.0)), [("a".into(), Phase::Working)]);
}

#[test]
fn a_background_agent_keeps_its_waiting_session_in_view() {
    let dir = tempfile::tempdir().unwrap();
    with_subagent(dir.path(), 3000, 30);
    save(&dir.path().join("proj/main.jsonl"), &[row("assistant", "p", 3000, false, json!({"stop_reason": "end_turn", "content": []}))]);
    assert_eq!(phases(dir.path(), dirs_of(vec!["/work/proj"])().unwrap()), [("main".into(), Phase::Waiting)]);
}

#[test]
fn verbatim_windows_folders_are_the_same_folder() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a", r"\\?\C:\work\proj", "2026-12-02T23:59:50Z");
    assert_eq!(phases(dir.path(), dirs_of(vec![r"C:\work\proj"])().unwrap()), [("a".into(), Phase::Waiting)]);
}

#[cfg(unix)]
#[test]
fn a_link_back_to_its_own_folder_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let sub = with_subagent(dir.path(), 60, 30);
    std::os::unix::fs::symlink(".", sub.with_file_name("loop")).unwrap();
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    assert_eq!(tr.scan(support::NOW).len(), 2);
}

#[test]
fn an_interrupted_turn_waits_for_the_user() {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [("a", "[Request interrupted by user]"), ("b", "[Request interrupted by user for tool use]")] {
        let rows = [runs("b", 20, "Bash", json!({"command": "ls"})), row("user", "u", 10, false, json!({"content": [{"type": "text", "text": text}]}))];
        save(&dir.path().join(format!("proj/{name}.jsonl")), &rows);
    }
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    let phases: Vec<Phase> = tr.snapshot(support::NOW).sessions.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [Phase::Waiting, Phase::Waiting]);
}

#[test]
fn an_interrupted_helper_is_not_at_work() {
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("proj/a/subagents/agent-1.jsonl");
    let stop = row("user", "u", 10, true, json!({"content": [{"type": "text", "text": "[Request interrupted by user for tool use]"}]}));
    save(&helper, &[runs("b", 20, "Bash", json!({"command": "ls"})), stop]);
    let mut s = hud_core::tracker::Session::subagent(helper);
    s.poll();
    assert_eq!((s.phase, s.runs_tool()), (Phase::Waiting, false));
}

#[test]
fn an_api_error_ends_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let mut r: Value = serde_json::from_str(&row("assistant", "m", 10, false, json!({"stop_reason": "stop_sequence", "content": []}))).unwrap();
    r["isApiErrorMessage"] = json!(true);
    save(&dir.path().join("proj/a.jsonl"), &[r.to_string()]);
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions[0].phase, Phase::Waiting);
}

#[test]
fn a_week_old_transcript_is_no_longer_followed() {
    let dir = tempfile::tempdir().unwrap();
    with_subagent(dir.path(), 60, 30);
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    assert_eq!(tr.usage_rows(Reader::Claude).count(), 2);
    tr.poll(LONG_AFTER);
    assert_eq!(tr.usage_rows(Reader::Claude).count(), 0);
    assert_eq!(tr.usage(LONG_AFTER), Usage::default());
    assert_eq!(tr.history(LONG_AFTER).len(), 1, "still in the history");
}

#[test]
fn a_deleted_transcript_leaves_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    for now in [support::NOW, LONG_AFTER] {
        write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
        tr.poll(now);
        assert_eq!(tr.history(now).len(), 1);
        std::fs::remove_file(&p).unwrap();
        tr.poll(now);
        assert_eq!(tr.history(now).len(), 0);
    }
}

#[test]
fn reading_transcripts_does_not_hold_the_tracker() {
    let dir = tempfile::tempdir().unwrap();
    with_subagent(dir.path(), 60, 30);
    write(dir.path(), "newer", "/work/proj", "2026-12-02T23:59:50Z");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let f = std::fs::File::options().write(true).open(dir.path().join("proj/main.jsonl")).unwrap();
    f.set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
    let tr = std::sync::Mutex::new(Tracker::new(dir.path().to_path_buf(), None));
    let unread = tr.lock().unwrap().scan(support::NOW);
    assert_eq!(unread.len(), 3);
    assert!(unread[2].path().ends_with("proj/main.jsonl"), "newest first");
    for u in unread {
        let done = u.read();
        tr.try_lock().expect("free while a file is read").add(done);
    }
    assert_eq!(tr.lock().unwrap().usage(support::NOW).five_hour.input, 110);
    assert!(tr.lock().unwrap().scan(support::NOW).is_empty());
}

#[test]
fn matches_the_golden_file() {
    let golden = support::golden("tracker.json");
    assert!(golden.len() >= 8);
    for (case, want) in golden {
        let open: Option<OpenDirs> = match &want["open_dirs"] {
            Value::Null => None,
            Value::Array(a) => Some(dirs_of(a.iter().map(|x| x.as_str().unwrap()).collect())),
            _ => panic!("bad open_dirs"),
        };
        let mut tr = Tracker::new(trackers_dir().join(&case), open);
        tr.poll(support::NOW);
        let snap = support::as_before(serde_json::to_value(tr.snapshot(support::NOW)).unwrap());
        assert!(support::json_eq(&snap, &want["snapshot"]), "{case} snapshot\n got {snap}\nwant {}", want["snapshot"]);
        let hist = support::as_before(serde_json::to_value(tr.history(support::NOW)).unwrap());
        assert!(support::json_eq(&hist, &want["history"]), "{case} history\n got {hist}\nwant {}", want["history"]);
        let usage = serde_json::to_value(tr.usage(support::NOW)).unwrap();
        assert!(support::json_eq(&usage, &want["usage"]), "{case} usage\n got {usage}\nwant {}", want["usage"]);
    }
}

#[test]
fn windows_style_paths() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a", "C:\\work\\proj", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), Some(dirs_of(vec!["c:\\WORK\\proj\\"])));
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions[0].phase, Phase::Waiting);
    let mut tr = Tracker::new(dir.path().to_path_buf(), Some(dirs_of(vec!["C:\\work"])));
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions[0].phase, Phase::Waiting);
    let mut tr = Tracker::new(dir.path().to_path_buf(), Some(dirs_of(vec!["C:\\work\\pro"])));
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions[0].phase, Phase::Idle);
}

#[test]
fn old_files_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let eight_days = std::time::UNIX_EPOCH + std::time::Duration::from_secs(support::NOW as u64 - 8 * 86400);
    let f = std::fs::File::options().write(true).open(&p).unwrap();
    f.set_times(std::fs::FileTimes::new().set_modified(eight_days)).unwrap();
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    assert!(tr.snapshot(support::NOW).sessions.is_empty());
    assert_eq!(tr.all_sessions().len(), 1);
}

#[test]
fn all_sessions_reparses_only_on_change() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(LONG_AFTER);
    let first = tr.all_sessions()[0].last_ts;
    assert!(tr.scan(LONG_AFTER).is_empty(), "an unchanged transcript is read once");
    let mut text = std::fs::read_to_string(&p).unwrap();
    text.push_str(&(waiting_line("/work/proj", "2026-12-02T23:59:59Z") + "\n"));
    std::fs::write(&p, text).unwrap();
    tr.poll(LONG_AFTER);
    let after = tr.all_sessions()[0].last_ts;
    assert!(after > first);
}

#[test]
fn open_dirs_none_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let none: OpenDirs = Arc::new(|| None);
    let mut tr = Tracker::new(dir.path().to_path_buf(), Some(none));
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions[0].phase, Phase::Waiting);
    let panics: OpenDirs = Arc::new(|| panic!("boom"));
    let mut tr = Tracker::new(dir.path().to_path_buf(), Some(panics));
    tr.poll(support::NOW);
    assert_eq!(tr.snapshot(support::NOW).sessions[0].phase, Phase::Waiting);
}

#[test]
fn session_folders_maps_id_to_cwd() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    assert_eq!(tr.session_folders().get("a").map(String::as_str), Some("/work/proj"));
}

#[test]
fn claude_code_detection() {
    assert!(is_claude_code("claude.exe", &["claude".into()]));
    assert!(!is_claude_code("claude", &["claude".into(), "--type=renderer".into()]));
    assert!(is_claude_code("node", &["node".into(), "/x/@anthropic-ai/claude-code/cli.js".into()]));
    assert!(!is_claude_code("node", &["node".into(), "server.js".into()]));
}

#[test]
fn a_transcript_swapped_for_another_file_is_read_afresh() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "a", "/work/first", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    // Windows tells the two by when they were made, and files made at once can get the same time.
    std::thread::sleep(std::time::Duration::from_millis(50));
    // as long as the one before, so its size does not give it away
    let new = dir.path().join("new");
    std::fs::write(&new, waiting_line("/work/other", "2026-12-02T23:59:50Z") + "\n").unwrap();
    std::fs::rename(&new, &p).unwrap();
    tr.poll(support::NOW);
    assert_eq!(tr.history(support::NOW)[0].cwd.as_deref(), Some("/work/other"));
    tr.poll(support::NOW);
    assert_eq!(tr.history(support::NOW).len(), 1);
}

#[test]
fn a_large_addition_is_read_without_the_tracker() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    let mut text = std::fs::read_to_string(&p).unwrap();
    text.push_str(&row("user", "u", 5, false, json!({"content": "x".repeat(3 << 20)})));
    text.push('\n');
    text.push_str(&(waiting_line("/work/proj", "2026-12-02T23:59:59Z") + "\n"));
    std::fs::write(&p, text).unwrap();
    let mut unread = tr.scan(support::NOW);
    assert_eq!(unread.len(), 1);
    assert_eq!(tr.history(support::NOW).len(), 1, "it stays in view meanwhile");
    let before = tr.history(support::NOW)[0].last_ts;
    tr.add(unread.remove(0).read());
    assert_eq!(tr.history(support::NOW)[0].last_ts, before + 9.0);
    assert!(tr.scan(support::NOW).is_empty());
}

#[test]
fn transcripts_are_found_wherever_and_whenever_they_appear() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("projects");
    std::fs::create_dir_all(&root).unwrap();
    let mut tr = Tracker::new(root.clone(), None);
    let mut count = |name: &str| {
        save(&root.join(name), &[row("assistant", name, 5, false, json!({"usage": {"input_tokens": 1}}))]);
        tr.poll(support::NOW);
        tr.usage(support::NOW).week.input
    };
    let names = ["p/a.jsonl", "p/b.jsonl", "q/c.jsonl", "p/a/subagents/d.jsonl", "p/a/subagents/deep/er/e.jsonl", "p/a/subagents/deep/f.jsonl", "p/g.jsonl"];
    for (i, name) in names.into_iter().enumerate() {
        assert_eq!(count(name), i as u64 + 1, "{name}");
    }
    std::fs::remove_dir_all(root.join("p/a")).unwrap();
    tr.poll(support::NOW);
    assert_eq!(tr.usage(support::NOW).week.input, 4);
}

#[cfg(unix)]
#[test]
fn a_linked_project_folder_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let (root, away) = (dir.path().join("projects"), dir.path().join("away"));
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&away, root.join("linked")).unwrap();
    let mut tr = Tracker::new(root, None);
    tr.poll(support::NOW);
    assert!(tr.all_sessions().is_empty(), "the link leads nowhere yet");
    write(&away, "a", "/work/proj", "2026-12-02T23:59:50Z");
    std::fs::rename(away.join("proj/a.jsonl"), away.join("a.jsonl")).unwrap();
    tr.poll(support::NOW);
    assert_eq!(tr.all_sessions().len(), 1);
}

#[test]
fn an_emptied_transcript_starts_over() {
    let dir = tempfile::tempdir().unwrap();
    let p = write(dir.path(), "a", "/work/proj", "2026-12-02T23:59:50Z");
    let mut tr = Tracker::new(dir.path().to_path_buf(), None);
    tr.poll(support::NOW);
    std::fs::write(&p, "").unwrap();
    tr.poll(support::NOW);
    assert!(tr.history(support::NOW).is_empty());
    std::fs::write(&p, waiting_line("/work/b", "2026-12-02T23:59:55Z") + "\n").unwrap();
    tr.poll(support::NOW);
    assert_eq!(tr.history(support::NOW)[0].cwd.as_deref(), Some("/work/b"));
}
