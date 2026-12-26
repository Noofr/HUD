//! The transcripts of the agents besides Claude Code. `agents/codex*.jsonl` were written by Codex 0.180 itself, for a
//! made-up model.
use hud_core::agents::Reader;
use hud_core::tracker::{OpenDir, Phase, Session, Touch, TouchKind, Tracker};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ID: &str = "01a2a720-c613-7c61-8657-251984eab800";

fn written(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/agents").join(name)).unwrap()
}

fn read(reader: Reader, path: &str, lines: &str) -> Session {
    let mut s = Session::of(reader, path.into());
    lines.lines().for_each(|l| s.feed_line(l));
    s
}

fn codex(lines: &str) -> Session {
    read(Reader::Codex, &format!("/h/.codex/sessions/2026/12/24/rollout-2026-12-24T19-17-52-{ID}.jsonl"), lines)
}

fn event(payload: Value) -> String {
    json!({"timestamp": "2026-12-24T08:20:00.000Z", "type": "event_msg", "payload": payload}).to_string()
}

fn touched(s: &Session, kind: TouchKind) -> Vec<&str> {
    s.touches.iter().filter(|t| t.kind == kind).map(|t: &Touch| t.path.as_str()).collect()
}

#[test]
fn reads_a_session_of_codex() {
    let s = codex(&written("codex.jsonl"));
    assert_eq!(s.id, ID, "the time in the file's name is not part of the id");
    assert_eq!(s.cwd.as_deref(), Some("/work/projects/demo"));
    assert_eq!(s.model.as_deref(), Some("gpt-5.6-terra"));
    assert_eq!(s.phase, Phase::Waiting);
    assert!(!s.sub && !s.runs_tool());
    assert_eq!(touched(&s, TouchKind::Read), ["/work/projects/demo/notes.md"]);
    assert_eq!(touched(&s, TouchKind::Write), ["/work/projects/demo/notes.md"], "the patch that failed changed nothing");
    let tasks: Vec<_> = s.tasks.iter().map(|t| (t.content.as_str(), t.status.as_str())).collect();
    assert_eq!(tasks, [("Read the notes", "completed"), ("Change the notes", "completed")]);
    let snap = s.snapshot(s.last_ts);
    assert_eq!((snap.agent.as_str(), snap.agent_name.as_str()), ("codex", "Codex"));
    assert_eq!((snap.project.as_str(), snap.title.as_str()), ("demo", "Change the notes, please"));
}

#[test]
fn counts_each_answer_of_codex_once_and_its_cache_apart() {
    let s = codex(&written("codex.jsonl"));
    assert_eq!(s.usage.len(), 6, "one for each answer, although the running total was written six times too");
    let sum = |f: fn(&hud_core::tracker::UsageRow) -> u64| s.usage.values().map(f).sum::<u64>();
    assert_eq!((sum(|u| u.input), sum(|u| u.cache_read), sum(|u| u.output)), (6015 - 1200, 1200, 195));
    // a version that did not name the answers
    let old: String = written("codex.jsonl").lines().filter(|l| !l.contains("token_usage_record")).map(|l| format!("{l}\n")).collect();
    let old = codex(&old);
    assert_eq!(old.usage.values().map(|u| u.output).sum::<u64>(), 195);
}

#[test]
fn reads_codex_when_the_model_writes_programs_for_its_tools() {
    let s = codex(&written("codex-code-mode.jsonl"));
    assert_eq!((s.phase, s.model.as_deref()), (Phase::Waiting, Some("gpt-6.2-sol")));
    let mut changed = touched(&s, TouchKind::Write);
    changed.sort();
    assert_eq!(changed, ["/work/projects/demo/notes.md", "/work/projects/demo/sub/fresh.md"]);
}

#[test]
fn codex_works_until_its_turn_ends_or_is_stopped() {
    let all = written("codex.jsonl");
    let begun: String = all.lines().take_while(|l| !l.contains("function_call_output")).map(|l| format!("{l}\n")).collect();
    let mut s = codex(&begun);
    assert_eq!(s.phase, Phase::Working);
    assert!(s.runs_tool());
    s.feed_line(&event(json!({"type": "turn_aborted", "reason": "interrupted"})));
    assert_eq!(s.phase, Phase::Waiting);
    assert!(!s.runs_tool());
}

#[test]
fn a_helper_of_codex_is_no_session_of_its_own() {
    let meta = |more: Value| {
        let mut p = json!({"id": ID, "cwd": "/w"});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({"timestamp": "2026-12-24T08:20:00Z", "type": "session_meta", "payload": p}).to_string()
    };
    assert!(codex(&meta(json!({"thread_source": "subagent"}))).sub);
    assert!(codex(&meta(json!({"source": {"subagent": {"thread_spawn": {"parent_thread_id": "x"}}}}))).sub);
    assert!(!codex(&meta(json!({"source": "cli", "thread_source": "user"}))).sub);
}

/// A session and its helpers: `(what, kind, depth)`.
type Crew = (String, Vec<(String, String, u32)>);

/// Codex sessions, each `(id, who started it, what it said last)`, with their helpers.
fn codex_helpers(all: &[(&str, Option<&str>, &str)]) -> Vec<Crew> {
    let home = tempfile::tempdir().unwrap();
    let root = Reader::Codex.root(home.path());
    std::fs::create_dir_all(root.join("2026/12/24")).unwrap();
    for (id, boss, last) in all {
        let mut meta = json!({"id": id, "cwd": "/w"});
        if let Some(boss) = boss {
            let spawn = json!({"parent_thread_id": boss, "depth": 1, "agent_path": format!("/root/look_{}", &id[..1]), "agent_nickname": "Raman", "agent_role": null});
            meta["source"] = json!({"subagent": {"thread_spawn": spawn}});
        }
        let lines = [json!({"timestamp": "2026-12-24T08:20:00Z", "type": "session_meta", "payload": meta}).to_string(), event(json!({"type": last}))];
        std::fs::write(root.join(format!("2026/12/24/rollout-2026-12-24T19-17-52-{id}.jsonl")), lines.join("\n") + "\n").unwrap();
    }
    let mut t = Tracker::new(home.path().join("none"), None).with(Reader::Codex, root);
    let now = 1798100430.0;
    t.poll(now);
    let of = |a: hud_core::tracker::AgentSnap| (a.desc, a.r#type, a.depth);
    t.snapshot(now).sessions.into_iter().map(|s| (s.id, s.agents.into_iter().map(of).collect())).collect()
}

#[test]
fn helpers_of_codex_are_shown_with_their_session() {
    let ids = ["a", "b", "c"].map(|c| c.repeat(8) + "-6d89-79c2-8596-d2bc3643a301");
    let [a, b, c] = ids.each_ref().map(String::as_str);
    let helper = |what: &str, depth: u32| (what.to_string(), "Raman".to_string(), depth);
    let all = codex_helpers(&[(a, None, "task_started"), (b, Some(a), "task_started"), (c, Some(b), "task_started")]);
    assert_eq!(all, [(a.to_string(), vec![helper("look b", 1), helper("look c", 2)])]);
    let all = codex_helpers(&[(a, None, "task_started"), (b, Some(a), "task_started"), (c, Some(b), "task_complete")]);
    assert_eq!(all, [(a.to_string(), vec![helper("look b", 1)])]);
    let all = codex_helpers(&[(a, None, "task_started"), (b, Some("gone"), "task_started")]);
    assert_eq!(all, [(a.to_string(), vec![])], "nobody knows whose helper it is");
}

#[test]
fn passes_over_what_it_does_not_know() {
    for reader in Reader::ALL {
        let s = read(reader, "/h/a/b/c/d.jsonl", "\nnot json\n[1]\n{}\n{\"type\":7,\"payload\":[]}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"item_completed\",\"item\":3}}\n{\"type\":\"PLANNER_RESPONSE\",\"tool_calls\":[1,{\"name\":2}]}");
        assert!(s.usage.is_empty() && s.touches.is_empty(), "{reader:?}");
    }
}

fn token_count(at: &str, pct: f64, more: Value) -> String {
    let mut limits = json!({"limit_id": "codex", "primary": {"used_percent": pct, "window_minutes": 300, "resets_at": 1798110000}, "secondary": {"used_percent": 7.5, "window_minutes": 10080, "resets_at": 1798700000}});
    limits.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"timestamp": at, "type": "event_msg", "payload": {"type": "token_count", "info": null, "rate_limits": limits}}).to_string()
}

#[test]
fn the_newest_word_about_the_plan_of_codex_counts() {
    let home = tempfile::tempdir().unwrap();
    let day = Reader::Codex.root(home.path()).join("2026/12/24");
    std::fs::create_dir_all(&day).unwrap();
    let write = |id: &str, lines: &[String]| std::fs::write(day.join(format!("rollout-2026-12-24T10-00-00-{id}.jsonl")), lines.join("\n") + "\n").unwrap();
    write(ID, &[token_count("2026-12-24T08:00:00Z", 10.0, json!({})), token_count("2026-12-24T09:00:00Z", 42.0, json!({}))]);
    write(&ID.replace("01a2", "02a2"), &[token_count("2026-12-24T08:30:00Z", 11.0, json!({})), token_count("2026-12-24T09:30:00Z", 99.0, json!({"limit_id": "one-model"}))]);
    let mut t = Tracker::new(home.path().join("none"), None).with(Reader::Codex, Reader::Codex.root(home.path()));
    t.poll(1798102800.0);
    let (_, plan) = t.plan(Reader::Codex).unwrap();
    assert_eq!(plan[0]["pct"], 42.0);
    assert_eq!((&plan[0]["minutes"], &plan[1]["minutes"]), (&json!(300), &json!(10080)));
    assert_eq!(plan[0]["resets_at"], "2026-12-24T11:00:00+00:00");
    assert!(t.plan(Reader::Claude).is_none());
}

fn step(n: u32, kind: &str, more: Value) -> String {
    let mut r = json!({"step_index": n, "source": "MODEL", "type": kind, "status": "DONE", "created_at": format!("2026-12-24T08:15:{n:02}Z")});
    r.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    r.to_string()
}

/// Antigravity's folder with one conversation, and a repository.
fn antigravity(home: &Path, steps: &[String]) -> (Tracker, PathBuf) {
    let root = Reader::Antigravity.root(home);
    let logs = root.join("0248cf75-bf55-4339-86c3-e708e1eeffdc/.system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("transcript.jsonl"), steps.join("\n") + "\n").unwrap();
    std::fs::write(logs.join("transcript_full.jsonl"), steps.join("\n") + "\n").unwrap();
    (Tracker::new(home.join("none"), None).with(Reader::Antigravity, root), logs)
}

#[test]
fn reads_a_conversation_of_antigravity() {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("code/site");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let file = repo.join("src/a.css").to_string_lossy().into_owned();
    let quoted = |s: &str| serde_json::to_string(s).unwrap();
    let mut steps = vec![
        step(1, "USER_INPUT", json!({"source": "USER_EXPLICIT", "content": "<USER_REQUEST>\nMake it blue\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>"})),
        step(2, "PLANNER_RESPONSE", json!({"model": "gemini-4-hydrogen-medium", "input_tokens": 100, "cache_read_tokens": 50, "output_tokens": 7, "tool_calls": [
            {"name": "read_file", "args": {"Path": quoted(&file)}}, {"name": "edit_file", "args": {"Path": quoted(&file), "Target": "\"a\""}}, {"name": "search_web", "args": {"query": "\"x\""}}]})),
        step(3, "GENERIC", json!({"content": "ok"})),
    ];
    let (mut t, _) = antigravity(home.path(), &steps);
    let now = 1798100130.0;
    t.poll(now);
    let snap = t.snapshot(now);
    assert_eq!(snap.sessions.len(), 1, "the second file has the same conversation");
    let s = &snap.sessions[0];
    assert_eq!((s.id.as_str(), s.agent.as_str(), s.phase), ("0248cf75-bf55-4339-86c3-e708e1eeffdc", "antigravity", Phase::Working));
    assert_eq!((s.title.as_str(), s.project.as_str(), s.model.as_deref()), ("Make it blue", "site", Some("gemini-4-hydrogen-medium")));
    let u = &snap.usage_by_agent["antigravity"].week;
    assert_eq!((u.input, u.cache_read, u.output), (100, 50, 7));
    assert_eq!(snap.usage.week.input, 0, "Claude's budget is Claude's");
    let all = t.all_sessions();
    assert_eq!((all[0].files[&file].reads, all[0].files[&file].writes), (1, 1));

    steps.push(step(4, "PLANNER_RESPONSE", json!({"output_tokens": 3, "tool_calls": []})));
    let (mut t, _) = antigravity(home.path(), &steps);
    t.poll(now);
    assert_eq!(t.snapshot(now).sessions[0].phase, Phase::Waiting);
}

#[test]
fn helpers_of_antigravity_are_shown_with_their_conversation() {
    let home = tempfile::tempdir().unwrap();
    let boss = "0248cf75-bf55-4339-86c3-e708e1eeffdc";
    let (mut t, logs) = antigravity(home.path(), &[step(1, "USER_INPUT", json!({"content": "<USER_REQUEST>\nlook\n</USER_REQUEST>"}))]);
    let started = logs.parent().unwrap().join("subagents");
    std::fs::create_dir_all(&started).unwrap();
    let from = |who: &str| json!({"source": "SYSTEM", "content": format!("<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-24T08:15:02Z sender={who} priority=X content=Read it")});
    let helper = |id: &str, role: &str, steps: &[String]| {
        let logs = logs.ancestors().nth(3).unwrap().join(id).join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("transcript.jsonl"), steps.join("\n") + "\n").unwrap();
        let about = json!({"conversationId": id, "subagentDescriptor": {"typeName": "research", "role": role}, "state": "SUBAGENT_STATE_ALIVE"});
        std::fs::write(started.join(format!("{id}.json")), about.to_string()).unwrap();
    };
    let ids = ["1", "2", "3"].map(|c| c.repeat(8) + "-bf55-4339-86c3-e708e1eeffdc");
    helper(&ids[0], "Reader", &[step(2, "SYSTEM_MESSAGE", from(boss))]);
    helper(&ids[1], "Bee", &[step(3, "SYSTEM_MESSAGE", from("system"))]); // of a swarm
    helper(&ids[2], "Done", &[step(3, "SYSTEM_MESSAGE", from(boss)), step(4, "PLANNER_RESPONSE", json!({"tool_calls": []}))]);
    let now = 1798100130.0;
    t.poll(now);
    let snap = t.snapshot(now);
    assert_eq!(snap.sessions.len(), 1, "a helper is no session of its own");
    let mut all: Vec<_> = snap.sessions[0].agents.iter().map(|a| (a.desc.as_str(), a.r#type.as_str(), a.depth, a.started)).collect();
    all.sort_by_key(|a| a.0);
    assert_eq!(all, [("Bee", "research", 1, 1798100103.0), ("Reader", "research", 1, 1798100102.0)]);
    assert_eq!(t.history(now).len(), 1);
}

#[test]
fn antigravity_says_where_a_typed_request_was_typed() {
    let home = tempfile::tempdir().unwrap();
    let (mut t, _) = antigravity(home.path(), &[step(1, "USER_INPUT", json!({"content": "<USER_REQUEST>\nhello there\n</USER_REQUEST>"}))]);
    let row = |d: &str, w: &str| json!({"display": d, "timestamp": 1, "workspace": w}).to_string();
    let rows = [row("hello there", "/code/old"), row("hello there", "/code/shop"), row("other", "/code/x")].join("\n");
    std::fs::write(home.path().join(".gemini/antigravity-cli/history.jsonl"), rows).unwrap();
    t.poll(1798100130.0);
    assert_eq!(t.all_sessions()[0].cwd.as_deref(), Some("/code/shop"), "the last time it was typed");
}

#[test]
fn a_session_ends_with_its_own_agent_and_not_with_another() {
    let home = tempfile::tempdir().unwrap();
    let day = Reader::Codex.root(home.path()).join("2026/12/24");
    std::fs::create_dir_all(&day).unwrap();
    let file = day.join(format!("rollout-2026-12-24T19-17-52-{ID}.jsonl"));
    std::fs::write(file, written("codex.jsonl")).unwrap();
    let phase = |open: Vec<(Reader, &str)>| {
        let open: Vec<OpenDir> = open.into_iter().map(|(agent, dir)| OpenDir { agent, dir: dir.into(), since: 0.0, session: None }).collect();
        let mut t = Tracker::new(home.path().join("none"), Some(Arc::new(move || Some(open.clone())))).with(Reader::Codex, Reader::Codex.root(home.path()));
        let now = 1798100280.0;
        t.poll(now);
        t.snapshot(now).sessions[0].phase
    };
    assert_eq!(phase(vec![(Reader::Codex, "/work/projects/demo")]), Phase::Waiting);
    assert_eq!(phase(vec![(Reader::Claude, "/work/projects/demo")]), Phase::Idle);
    assert_eq!(phase(vec![]), Phase::Idle);
    assert_eq!(phase(vec![(Reader::Codex, "")]), Phase::Waiting, "an app holds it, in whatever folder");
}

#[test]
fn an_agent_that_is_switched_off_is_not_read() {
    let home = tempfile::tempdir().unwrap();
    let (mut t, _) = antigravity(home.path(), &[step(1, "USER_INPUT", json!({"content": "one"}))]);
    let now = 1798100130.0;
    let begun = t.scan(now);
    assert_eq!(begun.len(), 1);
    t.set_on(Reader::Antigravity, false);
    begun.into_iter().for_each(|u| t.add(u.read()));
    assert!(t.all_sessions().is_empty(), "nor what was being read at that moment");
    t.poll(now);
    assert!(t.all_sessions().is_empty());
    t.set_on(Reader::Antigravity, true);
    t.poll(now);
    assert_eq!(t.all_sessions().len(), 1);
}
