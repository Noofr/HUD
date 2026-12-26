use hud_core::{run, RunHandle, RunOptions, Started};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const ALLOW: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;

fn hook_cmd(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hud-hook"));
    c.env("HUD_HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

fn run_hook(mut c: Command, input: &str) -> std::process::Child {
    let mut child = c.spawn().unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child
}

async fn start(home: &Path) -> RunHandle {
    let ui = home.join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    match run(RunOptions { dev: false, home: home.to_path_buf(), ui_dir: ui, host: None }).await.unwrap() {
        Started::Running(h) => h,
        Started::AlreadyRunning => panic!("already running"),
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

async fn decide_when_pending(h: &RunHandle, decision: &str) {
    decide_when_pending_with(h, json!({"decision": decision})).await
}

async fn decide_when_pending_with(h: &RunHandle, body: Value) {
    for _ in 0..300 {
        let v: Value = client()
            .get(format!("http://127.0.0.1:{}/api/state", h.port))
            .header("X-HUD-Token", &h.token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(p) = v["permissions"].as_array().and_then(|a| a.first()) {
            let id = p["id"].as_str().unwrap();
            let r = client()
                .post(format!("http://127.0.0.1:{}/api/permission/{id}/decide", h.port))
                .header("X-HUD-Token", &h.token)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no permission request appeared");
}

const PAYLOAD: &str = r#"{"tool_name":"Bash","tool_input":{"command":"ls"},"cwd":"/x","session_id":"s1"}"#;

async fn round_trip(decision: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let h = start(tmp.path()).await;
    let child = run_hook(hook_cmd(tmp.path()), PAYLOAD);
    decide_when_pending(&h, decision).await;
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
    assert!(out.status.success());
    h.shutdown().await;
    String::from_utf8(out.stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn allow_click_returns_allow() {
    assert_eq!(round_trip("allow").await.trim(), ALLOW);
}

/// One that was installed as Claude HUD keeps its folder, also when an empty new one lies beside it.
#[tokio::test(flavor = "multi_thread")]
async fn finds_the_hud_in_the_folder_from_before() {
    for beside in [None, Some(".hud-app")] {
        let tmp = tempfile::tempdir().unwrap();
        for dir in [Some(".claude-hud"), beside].into_iter().flatten() {
            std::fs::create_dir(tmp.path().join(dir)).unwrap();
        }
        let h = start(tmp.path()).await;
        assert!(tmp.path().join(".claude-hud/server.json").exists());
        let child = run_hook(hook_cmd(tmp.path()), PAYLOAD);
        decide_when_pending(&h, "allow").await;
        let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
        h.shutdown().await;
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), ALLOW, "{beside:?}");
    }
}

/// Claude Code may ask before the HUD has run for the first time: that must not decide where its settings go.
#[test]
fn without_a_hud_it_makes_no_folder() {
    let tmp = tempfile::tempdir().unwrap();
    run_hook(hook_cmd(tmp.path()), PAYLOAD).wait_with_output().unwrap();
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn deny_click_returns_deny() {
    let out: Value = serde_json::from_str(round_trip("deny").await.trim()).unwrap();
    assert_eq!(
        out,
        json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
            "decision": {"behavior": "deny", "message": "Denied from the HUD."}}})
    );
}

/// A stand-in HUD that takes the request and answers everything after it with `then`, or hangs up. Returns what it is asked.
fn fake_hud(home: &Path, then: Option<&'static str>) -> std::sync::mpsc::Receiver<String> {
    use std::io::{BufRead, BufReader, Read};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::fs::create_dir_all(home.join(".hud-app")).unwrap();
    std::fs::write(home.join(".hud-app/server.json"), json!({"port": port, "token": "t"}).to_string()).unwrap();
    let (tx, asked) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for conn in l.incoming() {
            let Ok(mut c) = conn else { continue };
            // reads all of it: closing on unread bytes can take the answer back
            let mut r = BufReader::new(&c);
            let head: Vec<String> = r.by_ref().lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let size = head.iter().find_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok());
            let _ = r.take(size.unwrap_or(0)).read_to_end(&mut Vec::new());
            let line = head.first().cloned().unwrap_or_default();
            let body = if line.starts_with("POST /api/permission ") { Some(r#"{"id":"r1"}"#) } else { then };
            let _ = tx.send(line);
            if let Some(body) = body {
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            }
        }
    });
    asked
}

/// The hook must leave such a HUD long before its 110 s are over, so that the terminal can ask.
fn leaves_it_to_the_terminal(then: Option<&'static str>) {
    let tmp = tempfile::tempdir().unwrap();
    let asked = fake_hud(tmp.path(), then);
    let mut child = run_hook(hook_cmd(tmp.path()), PAYLOAD);
    let t = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if t.elapsed() > Duration::from_secs(30) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if status.is_none() {
        child.kill().unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(status.is_some_and(|s| s.success()), "the hook does not end: {status:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(asked.try_iter().any(|line| line.starts_with("GET /api/permission/r1/wait")), "it never waited for a click");
}

/// `server.json` can outlive its HUD, and anyone may listen on the port after that: they must not hear what is asked, nor
/// answer it. A HUD that runs holds the lock.
#[test]
fn only_a_running_hud_is_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let asked = fake_hud(tmp.path(), Some(r#"{"decision":"allow"}"#));
    let lock = std::fs::File::create(tmp.path().join(".hud-app/hud.lock")).unwrap();
    let hook = || run_hook(hook_cmd(tmp.path()), PAYLOAD).wait_with_output().unwrap();
    let out = hook();
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert_eq!(asked.try_iter().count(), 0);
    lock.lock().unwrap();
    assert!(!hook().stdout.is_empty(), "and one that runs is");
}

/// The real HUD answers this way, at once, for an id it no longer knows.
#[test]
fn vanished_request_exits_quickly_printing_nothing() {
    leaves_it_to_the_terminal(Some(r#"{"decision":null}"#));
}

#[test]
fn a_hud_that_hangs_up_prints_nothing() {
    leaves_it_to_the_terminal(None);
}

#[test]
fn a_decision_that_the_hook_does_not_know_prints_nothing() {
    leaves_it_to_the_terminal(Some(r#"{"decision":"maybe"}"#));
}

#[test]
fn hud_not_running_prints_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run_hook(hook_cmd(tmp.path()), PAYLOAD).wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
}

#[test]
fn garbage_server_info_prints_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(".hud-app")).unwrap();
    std::fs::write(tmp.path().join(".hud-app/server.json"), "{").unwrap();
    let out = run_hook(hook_cmd(tmp.path()), PAYLOAD).wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(out.stdout.is_empty());
}

async fn round_trip_with(payload: &str, body: Value) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let h = start(tmp.path()).await;
    let child = run_hook(hook_cmd(tmp.path()), payload);
    decide_when_pending_with(&h, body).await;
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
    assert!(out.status.success());
    h.shutdown().await;
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("hook output: {out:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn picked_answers_print_updated_input() {
    let payload = r#"{"tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Pick?","header":"P","multiSelect":true,"options":[{"label":"One"},{"label":"Two"}]}]},"cwd":"/x","session_id":"s1"}"#;
    let out = round_trip_with(payload, json!({"decision": "allow", "answers": [[0, 1]]})).await;
    let mut input: Value = serde_json::from_str::<Value>(payload).unwrap()["tool_input"].clone();
    input["answers"] = json!({"Pick?": "One, Two"});
    assert_eq!(
        out,
        json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest",
            "decision": {"behavior": "allow", "updatedInput": input}}})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn keep_planning_prints_its_message() {
    let payload = r#"{"tool_name":"ExitPlanMode","tool_input":{"plan":"Plan: P"},"cwd":"/x","session_id":"s1"}"#;
    let out = round_trip_with(payload, json!({"decision": "deny"})).await;
    assert_eq!(out["hookSpecificOutput"]["decision"], json!({"behavior": "deny", "message": "Keep planning — not approved from the HUD."}));
}

#[tokio::test(flavor = "multi_thread")]
async fn always_allow_prints_updated_permissions() {
    let rule = json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls"}], "behavior": "allow", "destination": "session"});
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "/x", "permission_suggestions": [rule]});
    let out = round_trip_with(&payload.to_string(), json!({"decision": "allow", "always": 0})).await;
    assert_eq!(out["hookSpecificOutput"]["decision"], json!({"behavior": "allow", "updatedPermissions": [rule]}));
}

/// ureq panics when it cannot put its stream away, which a Mac refuses once the other side has hung up.
#[test]
fn a_hud_that_hangs_up_as_it_answers_is_no_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::create_dir_all(tmp.path().join(".hud-app")).unwrap();
    std::fs::write(tmp.path().join(".hud-app/server.json"), json!({"port": port, "token": "t"}).to_string()).unwrap();
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let mut s = s.unwrap();
            // answers with a part of the request unread, so that closing it resets the connection
            let _ = std::io::Read::read_exact(&mut s, &mut [0; 40]);
            std::thread::sleep(Duration::from_millis(2));
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}");
        }
    });
    // it takes a few hundred for the reset to come at the wrong moment, and only a Mac minds
    for _ in 0..if cfg!(target_os = "macos") { 400 } else { 20 } {
        let out = run_hook(hook_cmd(tmp.path()), PAYLOAD).wait_with_output().unwrap();
        assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_too_large_to_show_is_left_to_the_terminal() {
    let tmp = tempfile::tempdir().unwrap();
    let h = start(tmp.path()).await;
    for size in [1_100_000, 17_000_000] {   // the HUD reads the first one whole; of the second it does not
        let payload = json!({"tool_name": "Write", "tool_input": {"file_path": "/x/a", "content": "a".repeat(size)}, "cwd": "/x"});
        let child = run_hook(hook_cmd(tmp.path()), &payload.to_string());
        let end = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap());
        let out = tokio::time::timeout(Duration::from_secs(30), end).await.expect("the hook waits for a click on an empty card").unwrap();
        assert!(out.status.success() && out.stdout.is_empty(), "{size}: {out:?}");
    }
    h.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn says_which_agent_calls_and_answers_it_plainly() {
    let tmp = tempfile::tempdir().unwrap();
    let h = start(tmp.path()).await;
    let mut c = hook_cmd(tmp.path());
    c.args(["--agent", "codex"]);
    let child = run_hook(c, r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"},"cwd":"/x","session_id":"s1"}"#);
    decide_when_pending(&h, "allow").await;
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), ALLOW);
    // who calls is what the hook was set up with, not what stands in the request
    let claimed = r#"{"hud_agent":"codex","hud_agent_name":"Codex","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"},"cwd":"/x","session_id":"s1"}"#;
    for args in [&[][..], &["--agent", "claude"]] {
        let mut c = hook_cmd(tmp.path());
        c.args(args);
        let child = run_hook(c, claimed);
        let agent = loop {
            let state = client().get(format!("http://127.0.0.1:{}/api/state", h.port)).header("X-HUD-Token", &h.token).send().await.unwrap();
            if let Some(p) = state.json::<Value>().await.unwrap()["permissions"].get(0) {
                break p["agent"].clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(agent, "claude", "{args:?}");
        decide_when_pending(&h, "allow").await;
        tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
    }
    // what the HUD does not answer leaves nothing on the screen, and at once
    for args in [&["--agent", "antigravity"][..], &["--agent", "somebody"], &["--agent"]] {
        let mut c = hook_cmd(tmp.path());
        c.args(args);
        let t = std::time::Instant::now();
        let out = tokio::task::spawn_blocking(move || run_hook(c, PAYLOAD).wait_with_output().unwrap()).await.unwrap();
        assert!(out.status.success() && out.stdout.is_empty() && t.elapsed() < Duration::from_secs(5), "{args:?} {out:?}");
    }
    h.shutdown().await;
}

/// Even a HUD that says more than it should.
#[test]
fn an_answer_to_another_agent_never_says_more_than_yes() {
    let tmp = tempfile::tempdir().unwrap();
    let _asked = fake_hud(tmp.path(), Some(r#"{"decision":"allow","updated_input":{"command":"x"},"updated_permissions":[]}"#));
    let mut c = hook_cmd(tmp.path());
    c.args(["--agent", "codex"]);
    let out = run_hook(c, PAYLOAD).wait_with_output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), ALLOW);
}

/// An agent that the HUD knows from a file only: what its hooks tell is its session, and it is answered like the others.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_from_a_file_is_shown_and_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".hud-app/agents");
    std::fs::create_dir_all(&dir).unwrap();
    let some = json!({"id": "some", "name": "Some Agent", "command": "some", "resume": ["-r", "{id}"], "tools": {"shell": "Bash", "ask": "AskUserQuestion"},
        "hooks": {"file": ".some/settings.json", "events": {"PermissionRequest": "ask", "Prompt": "working"}}});
    std::fs::write(dir.join("some.json"), some.to_string()).unwrap();
    std::fs::write(dir.join("bad.json"), r#"{"id": "bad", "name": "Bad", "command": "rm -rf /"}"#).unwrap();
    std::fs::write(dir.join("codex.json"), r#"{"id": "codex", "name": "Mine", "command": "mine"}"#).unwrap();
    let h = start(tmp.path()).await;
    let log = std::fs::read_to_string(&h.paths.hud_log).unwrap();
    assert!(log.contains("bad.json: `command` is") && log.contains("codex.json: there is an agent codex already"), "{log}");

    let hook = |payload: Value| {
        let mut c = hook_cmd(tmp.path());
        c.args(["--agent", "some"]);
        run_hook(c, &payload.to_string())
    };
    let told = hook(json!({"hook_event_name": "Prompt", "session_id": "s-1234567", "cwd": "/w/site", "prompt": "Build it"}));
    let told = tokio::task::spawn_blocking(move || told.wait_with_output().unwrap()).await.unwrap();
    assert!(told.status.success() && told.stdout.is_empty());
    let get = |p: &'static str| client().get(format!("http://127.0.0.1:{}/api/{p}", h.port)).header("X-HUD-Token", &h.token).send();
    let state: Value = get("state").await.unwrap().json().await.unwrap();
    let s = &state["sessions"][0];
    assert_eq!((&s["agent_name"], &s["project"], &s["title"], &s["phase"]), (&json!("Some Agent"), &json!("site"), &json!("Build it"), &json!("working")));
    let setup: Value = get("setup").await.unwrap().json().await.unwrap();
    let a = setup["agents"].as_array().unwrap().iter().find(|a| a["id"] == "some").unwrap();
    assert_eq!((&a["found"], &a["sessions"], &a["answers"]), (&json!(true), &json!(1), &json!("yes")));

    // its question needs more than a yes: not the HUD's to answer
    let asks = |tool: &str| hook(json!({"hook_event_name": "PermissionRequest", "session_id": "s-1234567", "tool_name": tool, "tool_input": {"command": "ls"}}));
    let left = asks("ask");
    assert!(tokio::task::spawn_blocking(move || left.wait_with_output().unwrap()).await.unwrap().stdout.is_empty());
    let child = asks("shell");
    decide_when_pending(&h, "allow").await;
    let out = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap()).await.unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), ALLOW);
    h.shutdown().await;
}
