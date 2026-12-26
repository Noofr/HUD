mod support;
use hud_core::tracker::{Phase, Session, TouchKind};
use std::io::Write;

fn todo_line(content: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"2026-12-03T00:00:00Z","message":{{"id":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","name":"TodoWrite","id":"t","input":{{"todos":[{{"content":"{content}","status":"pending"}}]}}}}]}}}}"#
    )
}

#[test]
fn matches_the_golden_file() {
    let golden = support::golden("sessions.json");
    assert!(golden.len() >= 20);
    for (case, want) in golden {
        let mut s = Session::new(support::fixture(&case));
        s.poll();
        let snap = support::as_before(serde_json::to_value(s.snapshot(support::NOW)).unwrap());
        assert!(support::json_eq(&snap, &want["snapshot"]), "{case} snapshot\n got {snap}\nwant {}", want["snapshot"]);
        let sum = support::as_before(serde_json::to_value(s.summary(support::NOW)).unwrap());
        assert!(support::json_eq(&sum, &want["summary"]), "{case} summary\n got {sum}\nwant {}", want["summary"]);
    }
}

#[test]
fn partial_line_then_rest() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("s.jsonl");
    let line = todo_line("X");
    std::fs::write(&p, &line[..20]).unwrap();
    let mut s = Session::new(p.clone());
    assert!(s.poll());
    assert!(s.tasks.is_empty());
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    writeln!(f, "{}", &line[20..]).unwrap();
    assert!(s.poll());
    assert_eq!(s.tasks.len(), 1);
    assert_eq!(s.tasks[0].content, "X");
    assert!(!s.poll());
}

#[test]
fn truncated_file_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("s.jsonl");
    std::fs::write(&p, format!("{}\n{}\n", todo_line("old one"), todo_line("old two"))).unwrap();
    let mut s = Session::new(p.clone());
    s.poll();
    assert_eq!(s.tasks[0].content, "old two");
    std::fs::write(&p, format!("{}\n", todo_line("new"))).unwrap();
    assert!(s.poll());
    assert_eq!(s.tasks.len(), 1);
    assert_eq!(s.tasks[0].content, "new");
}

#[test]
fn invalid_utf8_line_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("s.jsonl");
    let mut bytes = vec![0xff, 0xfe, b'\n'];
    bytes.extend(todo_line("ok").as_bytes());
    bytes.push(b'\n');
    std::fs::write(&p, bytes).unwrap();
    let mut s = Session::new(p);
    s.poll();
    assert_eq!(s.tasks.len(), 1);
}

#[test]
fn non_object_json_is_ignored() {
    let mut s = Session::new("x.jsonl".into());
    for l in ["[]", "3", "null", "\"str\"", "   "] {
        s.feed_line(l);
    }
    assert_eq!(s.phase, Phase::Idle);
    assert!(s.tasks.is_empty());
}

#[test]
fn files_touches_and_usage() {
    let mut s = Session::new(support::fixture("files_touched"));
    s.poll();
    assert_eq!(s.touches.len(), 50);
    assert!(s.touches.iter().all(|t| t.path.starts_with("/many/")));
    assert_eq!(s.touches.last().unwrap().path, "/many/f59.txt");
    assert_eq!(s.touches[0].kind, TouchKind::Read);
    assert_eq!((s.files["/a/one.py"].reads, s.files["/a/one.py"].writes), (2, 1));
    assert_eq!(s.files["/a/two.py"].writes, 1);
    assert_eq!(s.files["/a/nb.ipynb"].writes, 1);
    assert!(!s.files.contains_key(""));
    assert_eq!(s.files.len(), 4 + 60);
    assert_eq!(s.usage.len(), 61);
}

#[test]
fn usage_dedupes_message_ids() {
    let mut s = Session::new("x.jsonl".into());
    let rec = r#"{"type":"assistant","timestamp":"2026-12-03T00:00:00Z","message":{"id":"same","content":[],"usage":{"input_tokens":100,"output_tokens":10,"cache_read_input_tokens":null}}}"#;
    s.feed_line(rec);
    s.feed_line(rec);
    assert_eq!(s.usage.len(), 1);
    let u = &s.usage["same"];
    assert_eq!((u.input, u.output, u.cache_write, u.cache_read), (100, 10, 0, 0));
}

#[test]
fn windows_cwd_project_name() {
    let mut s = Session::new("x.jsonl".into());
    s.feed_line(r#"{"type":"user","timestamp":"2026-12-03T00:00:00Z","cwd":"C:\\work\\proj\\","message":{"content":"hi"}}"#);
    assert_eq!(s.snapshot(support::NOW).project, "proj");
}
