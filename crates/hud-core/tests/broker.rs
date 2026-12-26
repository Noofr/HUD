use hud_core::broker::{summarize, Broker, DENY_MESSAGE, HOOK_GONE_S, MAX_WAITING, REQUEST_TTL_S};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn clocked() -> (Broker, Arc<Mutex<f64>>) {
    let t = Arc::new(Mutex::new(1000.0));
    let t2 = t.clone();
    (Broker::with_clock(Arc::new(move || *t2.lock().unwrap())), t)
}

#[tokio::test]
async fn allow_wakes_waiter() {
    let b = Arc::new(Broker::new());
    let rid = b.add(json!({"tool_name": "Bash"}));
    let (b2, r2) = (b.clone(), rid.clone());
    let h = tokio::spawn(async move { b2.wait(&r2, Duration::from_secs(5)).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(b.decide(&rid, "allow"));
    assert_eq!(h.await.unwrap(), Some("allow".to_string()));
}

#[tokio::test]
async fn decide_before_wait_is_seen() {
    let b = Broker::new();
    let rid = b.add(json!({}));
    assert!(b.decide(&rid, "deny"));
    assert_eq!(b.wait(&rid, Duration::from_secs(5)).await, Some("deny".into()));
}

#[tokio::test]
async fn wait_times_out_with_none() {
    let b = Broker::new();
    let rid = b.add(json!({}));
    assert_eq!(b.wait(&rid, Duration::from_millis(50)).await, None);
    assert_eq!(b.pending().len(), 1);
}

#[test]
fn only_allow_or_deny() {
    let b = Broker::new();
    let rid = b.add(json!({}));
    assert!(!b.decide(&rid, "yes"));
    assert!(!b.decide(&rid, ""));
    assert_eq!(b.pending().len(), 1);
}

#[test]
fn second_decision_rejected() {
    let b = Broker::new();
    let rid = b.add(json!({}));
    assert!(b.decide(&rid, "allow"));
    assert!(!b.decide(&rid, "deny"));
}

#[test]
fn unknown_id() {
    assert!(!Broker::new().decide("nope", "allow"));
}

#[test]
fn id_is_12_hex() {
    let rid = Broker::new().add(json!({}));
    assert_eq!(rid.len(), 12);
    assert!(rid.chars().all(|c| c.is_ascii_hexdigit()));
}

#[tokio::test]
async fn decided_request_removed_after_wait() {
    let b = Broker::new();
    let rid = b.add(json!({}));
    b.decide(&rid, "allow");
    assert!(b.pending().is_empty());
    assert_eq!(b.wait(&rid, Duration::from_millis(50)).await, Some("allow".into()));
    assert_eq!(b.wait(&rid, Duration::from_millis(50)).await, None);
}

#[test]
fn cancel_removes() {
    let b = Broker::new();
    let rid = b.add(json!({}));
    b.cancel(&rid);
    assert!(b.pending().is_empty());
}

#[tokio::test]
async fn cancel_lets_the_hook_go_at_once() {
    let b = Arc::new(Broker::new());
    let rid = b.add(json!({"tool_name": "Bash"}));
    let (b2, r2) = (b.clone(), rid.clone());
    let h = tokio::spawn(async move { b2.wait(&r2, Duration::from_secs(20)).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(b.cancel(&rid));
    assert_eq!(tokio::time::timeout(Duration::from_secs(2), h).await.expect("the terminal's own question waits for the hook").unwrap(), None);
    assert!(!b.cancel(&rid), "already gone");
}

#[tokio::test]
async fn cancel_never_takes_back_an_answer() {
    let b = Broker::new();
    let rid = b.add(json!({"tool_name": "Bash"}));
    assert!(b.decide(&rid, "allow"));
    assert!(!b.cancel(&rid), "another page was told that the answer counts");
    assert_eq!(b.wait(&rid, Duration::from_secs(5)).await, Some("allow".into()));
}

#[test]
fn pending_drops_expired_and_abandoned() {
    let (b, t) = clocked();
    let old = b.add(json!({}));
    *t.lock().unwrap() = 1116.0;
    assert!(b.pending().is_empty(), "created 116s ago must be gone: {old}");

    *t.lock().unwrap() = 2000.0;
    let _ = b.add(json!({}));
    *t.lock().unwrap() = 2026.0; // last_poll 26 s ago
    assert!(b.pending().is_empty());

    *t.lock().unwrap() = 3000.0;
    let _ = b.add(json!({}));
    *t.lock().unwrap() = 3024.0;
    let p = b.pending();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0]["created"], json!(3000.0));
}

#[test]
fn summarize_shape() {
    let s = summarize(&json!({"tool_name":"Bash","tool_input":{"command":"ls","description":"list"},"cwd":"C:\\p","session_id":"abc"}));
    assert_eq!(s, json!({"tool":"Bash","detail":"ls","description":"list","cwd":"C:\\p","session_id":"abc"}));
}

/// `n` characters, and a sign that there is more.
fn cut_at(n: usize, v: &serde_json::Value) -> bool {
    v.as_str().and_then(|s| s.strip_suffix('…')).is_some_and(|s| s.chars().count() == n)
}

#[test]
fn summarize_falls_back_to_json_and_caps() {
    let s = summarize(&json!({"tool_input":{"x": "a".repeat(1000)}}));
    assert_eq!(s["tool"], "?");
    assert!(cut_at(300, &s["detail"]));
    assert!(s["detail"].as_str().unwrap().starts_with("{\"x\": \"aaa"));
    assert_eq!(s["description"], json!(null));
    let s = summarize(&json!({"tool_input":{"command":"é".repeat(1000)}}));
    assert!(cut_at(600, &s["detail"]));
}

#[test]
fn summarize_truthiness_and_python_formatting() {
    let s = summarize(&json!({"tool_input":{"command":"","file_path":null,"url":"u"}}));
    assert_eq!(s["detail"], "u");
    let s = summarize(&json!({"tool_input":{"a":1,"b":[1,2],"c":"é"}}));
    assert_eq!(s["detail"], "{\"a\": 1, \"b\": [1, 2], \"c\": \"\\u00e9\"}");
    let s = summarize(&json!({"tool_input":{"command":42}}));
    assert_eq!(s["detail"], "42");
    assert_eq!(summarize(&json!({}))["detail"], "{}");
}

// ---- the hook going away, and answers that fit the request ----

fn ask_payload() -> serde_json::Value {
    json!({"tool_name": "AskUserQuestion", "cwd": "/p", "session_id": "s", "tool_input": {"questions": [
        {"question": "Which framework?", "header": "Framework", "multiSelect": false,
         "options": [{"label": "React", "description": "Component library"}, {"label": "Vue", "description": "Progressive"}]},
        {"question": "Which extras?", "header": "Extras", "multiSelect": true,
         "options": [{"label": "A"}, {"label": "B"}, {"label": "C"}]}
    ]}})
}

#[tokio::test]
async fn dropped_wait_cancels_request_at_once() {
    let b = Arc::new(Broker::new());
    let rid = b.add(json!({"tool_name": "Bash"}));
    let (b2, r2) = (b.clone(), rid.clone());
    let h = tokio::spawn(async move { b2.wait(&r2, Duration::from_secs(5)).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.abort();
    let _ = h.await;
    assert!(b.pending().is_empty(), "a hook that went away must take its card with it");
}

#[test]
fn hook_gone_backstop_is_25s() {
    let (b, t) = clocked();
    let _ = b.add(json!({}));
    *t.lock().unwrap() = 1024.0;
    assert_eq!(b.pending().len(), 1);
    *t.lock().unwrap() = 1026.0;
    assert!(b.pending().is_empty());
}

#[test]
fn questions_that_read_the_same_are_left_to_the_terminal() {
    // the answers go back by the question's text, so the second would replace the first
    let q = |a: &str, b: &str| json!({"question": "Which one?", "header": a, "options": [{"label": a}, {"label": b}]});
    let b = Broker::new();
    let rid = b.add(json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [q("Red", "Blue"), q("Oak", "Ash")]}}));
    assert!(!b.decide_with(&rid, "allow", Some(&json!([[0], [1]]))));
    assert_eq!(b.pending().len(), 1);
}

#[tokio::test]
async fn ask_answers_become_updated_input() {
    let b = Broker::new();
    let rid = b.add(ask_payload());
    assert!(b.decide_with(&rid, "allow", Some(&json!([[1], [2, 0]]))));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.decision, "allow");
    let mut want = ask_payload()["tool_input"].clone();
    want["answers"] = json!({"Which framework?": "Vue", "Which extras?": "A, C"});
    assert_eq!(o.updated_input, Some(want));
    assert_eq!(o.message, None);
}

#[test]
fn ask_allow_needs_every_answer_valid() {
    let b = Broker::new();
    let rid = b.add(ask_payload());
    for bad in [json!(null), json!([[0]]), json!([[0], []]), json!([[0, 1], [0]]), json!([[5], [0]]), json!([[0], [0], [0]]), json!({"Which framework?": "React"}), json!([["0"], [1]])] {
        let a = if bad.is_null() { None } else { Some(&bad) };
        assert!(!b.decide_with(&rid, "allow", a), "accepted {bad}");
    }
    assert!(!b.decide(&rid, "allow"), "allow alone does not answer a question");
    assert_eq!(b.pending().len(), 1);
}

#[tokio::test]
async fn ask_deny_still_works() {
    let b = Broker::new();
    let rid = b.add(ask_payload());
    assert!(b.decide(&rid, "deny"));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!((o.decision.as_str(), o.updated_input), ("deny", None));
}

#[tokio::test]
async fn plan_approval_echoes_input_and_keep_planning_says_so() {
    let b = Broker::new();
    let p = json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": "## Plan\n1. x", "planFilePath": "/tmp/p.md"}});
    let rid = b.add(p.clone());
    assert!(b.decide(&rid, "allow"));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.updated_input, Some(p["tool_input"].clone()));
    let rid = b.add(p);
    assert!(b.decide(&rid, "deny"));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.message.as_deref(), Some("Keep planning — not approved from the HUD."));
}

#[tokio::test]
async fn other_tools_ignore_answers() {
    let b = Broker::new();
    let rid = b.add(json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}));
    assert!(b.decide_with(&rid, "allow", Some(&json!([[0]]))));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.updated_input, None);
    let rid = b.add(json!({"tool_name": "Bash"}));
    assert!(b.decide(&rid, "deny"));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.message.as_deref(), Some("Denied from the HUD."));
}

#[test]
fn summarize_ask_gives_structured_questions() {
    let s = summarize(&ask_payload());
    assert_eq!(s["tool"], "AskUserQuestion");
    assert_eq!(s["detail"], "Which framework?");
    assert_eq!(
        s["questions"][0],
        json!({"question": "Which framework?", "header": "Framework", "multiSelect": false,
               "options": [{"label": "React", "description": "Component library"}, {"label": "Vue", "description": "Progressive"}]})
    );
    assert_eq!(s["questions"][1]["multiSelect"], true);
    assert_eq!(s["questions"][1]["options"][0], json!({"label": "A", "description": ""}));
}

#[test]
fn summarize_ask_caps() {
    let opt = |i: usize| json!({"label": format!("L{i}{}", "x".repeat(200)), "description": "d".repeat(500)});
    let q = |i: usize| json!({"question": format!("Q{i}{}", "q".repeat(500)), "header": "h".repeat(100), "options": (0..9).map(opt).collect::<Vec<_>>()});
    let s = summarize(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": (0..7).map(q).collect::<Vec<_>>()}}));
    let qs = s["questions"].as_array().unwrap();
    assert_eq!(qs.len(), 4);
    assert_eq!(qs[0]["options"].as_array().unwrap().len(), 6);
    assert!(cut_at(300, &qs[0]["question"]) && cut_at(40, &qs[0]["header"]));
    assert!(cut_at(80, &qs[0]["options"][0]["label"]) && cut_at(160, &qs[0]["options"][0]["description"]));
    assert_eq!(qs[0]["multiSelect"], false);
}

#[test]
fn summarize_plan_and_search_show_the_meaningful_field() {
    let plan = (1..=30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let s = summarize(&json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": plan, "planFilePath": "/p.md"}}));
    assert_eq!(s["detail"], (1..=12).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"));
    let s = summarize(&json!({"tool_name": "WebSearch", "tool_input": {"query": "rust axum"}}));
    assert_eq!(s["detail"], "rust axum");
    let s = summarize(&json!({"tool_name": "NotebookEdit", "tool_input": {"notebook_path": "/n.ipynb", "new_source": "x"}}));
    assert_eq!(s["detail"], "/n.ipynb");
    assert!(summarize(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).get("questions").is_none());
}

#[test]
fn summarize_ask_flags_over_cap_requests() {
    let q = |n: usize| json!({"question": format!("Q{n}"), "header": "h", "options": (0..n).map(|i| json!({"label": format!("L{i}")})).collect::<Vec<_>>()});
    let s = summarize(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [q(2), q(3)]}}));
    assert_eq!(s["truncated"], false);
    let s = summarize(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [q(2), q(7)]}}));
    assert_eq!(s["truncated"], true, "an option past 6 can't be picked");
    let s = summarize(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": (1..6).map(q).collect::<Vec<_>>()}}));
    assert_eq!(s["truncated"], true, "a question past 4 can't be answered");
    assert_eq!(s["questions"].as_array().unwrap().len(), 4);
}

fn suggested() -> serde_json::Value {
    let rule = json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls"}], "behavior": "allow", "destination": "session"});
    let dirs = json!({"type": "addDirectories", "directories": ["/a", "/b"], "destination": "userSettings"});
    let mode = json!({"type": "setMode", "mode": "bypassPermissions", "destination": "session"});
    let deny = json!({"type": "addRules", "rules": [{"toolName": "Bash"}], "behavior": "deny", "destination": "session"});
    json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "permission_suggestions": [mode, rule, deny, dirs]})
}

#[tokio::test]
async fn always_returns_the_stored_suggestion_and_never_a_mode_change() {
    let b = Broker::new();
    let rid = b.add(suggested());
    let card = b.pending()[0]["card"].clone();
    assert_eq!(card["always"].as_array().unwrap().len(), 2);
    assert_eq!(card["always"][1]["label"], "Always allow access to /a, /b");
    assert!(b.decide_body(&rid, &json!({"decision": "allow", "always": 1})));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.updated_permissions, Some(json!([suggested()["permission_suggestions"][3]])));
}

#[test]
fn bad_always_and_reason_are_rejected() {
    let b = Broker::new();
    let rid = b.add(suggested());
    for body in [
        json!({"decision": "allow", "always": 2}),
        json!({"decision": "allow", "always": -1}),
        json!({"decision": "allow", "always": "0"}),
        json!({"decision": "deny", "always": 0}),
        json!({"decision": "allow", "reason": "no"}),
        json!({"decision": "allow", "reason": ""}),
        json!({"decision": "deny", "reason": 3}),
    ] {
        assert!(!b.decide_body(&rid, &body), "accepted {body}");
    }
    assert!(b.decide_body(&rid, &json!({"decision": "allow", "always": null})));
}

#[tokio::test]
async fn deny_reason_is_trimmed_cut_and_blank_means_default() {
    let b = Broker::new();
    let long = format!("  {}  ", "é".repeat(600));
    for (reason, want) in [(long.as_str(), "é".repeat(500)), ("   ", DENY_MESSAGE.to_string())] {
        let rid = b.add(json!({"tool_name": "Bash"}));
        assert!(b.decide_full(&rid, "deny", None, None, Some(reason)));
        let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
        assert_eq!(o.message, Some(want));
    }
}

#[tokio::test]
async fn other_agents_get_a_plain_yes_and_no_rules() {
    let b = Broker::new();
    let mut asked = suggested();
    asked["hud_agent"] = json!("codex");
    asked["hud_agent_name"] = json!("Codex");
    let rid = b.add(asked);
    let p = b.pending()[0].clone();
    assert_eq!((&p["agent"], &p["agent_name"], &p["card"]["always"]), (&json!("codex"), &json!("Codex"), &json!([])));
    assert!(!b.decide_body(&rid, &json!({"decision": "allow", "always": 0})), "a rule that it would refuse");
    assert!(b.decide_body(&rid, &json!({"decision": "allow"})));
    let o = b.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!((o.updated_input, o.updated_permissions), (None, None));
}

#[tokio::test]
async fn an_agent_that_is_switched_off_gets_its_requests_back() {
    let b = Broker::new();
    let off = |ids: &[&str]| b.switch_off(ids.iter().map(|id| id.to_string()).collect());
    let shown = || b.pending().iter().map(|p| p["agent"].clone()).collect::<Vec<_>>();
    b.add(json!({"tool_name": "Bash"}));
    let codex = || b.add(json!({"tool_name": "Bash", "hud_agent": "codex"}));
    let rid = codex();
    off(&["codex"]);
    assert_eq!(shown(), ["claude"]);
    assert!(!b.decide(&rid, "allow"));
    // one that was on its way in when the user switched the agent off
    let late = codex();
    assert_eq!((shown(), b.decide(&late, "allow")), (vec![json!("claude")], false));
    let t = std::time::Instant::now();
    assert!(b.wait_outcome(&late, Duration::from_secs(5)).await.is_none() && t.elapsed() < Duration::from_secs(1), "its hook goes at once");
    off(&["claude"]);
    assert!(shown().is_empty());
    codex();
    assert_eq!(shown(), ["codex"], "and on again");
}

/// Whoever clicks on a card that a page still shows must hear that nobody waits for it any more.
#[test]
fn an_expired_request_takes_no_answer() {
    for late in [REQUEST_TTL_S + 1.0, HOOK_GONE_S + 1.0] {
        let (b, t) = clocked();
        let rid = b.add(json!({"tool_name": "Bash"}));
        *t.lock().unwrap() += late;
        assert!(!b.decide(&rid, "allow"), "after {late} s");
    }
}

#[tokio::test]
async fn requests_beyond_what_anyone_can_answer_are_left_to_their_agent() {
    let b = Broker::new();
    let ids: Vec<String> = (0..MAX_WAITING + 1).map(|_| b.add(json!({"tool_name": "Bash"}))).collect();
    assert_eq!(b.pending().len(), MAX_WAITING);
    let t = std::time::Instant::now();
    assert_eq!(b.wait(&ids[MAX_WAITING], Duration::from_secs(5)).await, None);
    assert!(t.elapsed() < Duration::from_secs(1), "its hook goes at once");
    assert!(b.cancel(&ids[0]));
    b.add(json!({"tool_name": "Bash"}));
    assert_eq!(b.pending().len(), MAX_WAITING, "there is room again");
    assert!(b.decide(&ids[1], "allow"));
    b.add(json!({"tool_name": "Bash"}));
    assert_eq!(b.pending().len(), MAX_WAITING, "one that has its answer takes no room, fetched or not");
}

#[test]
fn questions_that_cannot_be_told_apart_go_to_the_terminal() {
    let ask = |qs: Value| summarize(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": qs}}))["truncated"].clone();
    let q = |text: &str, labels: [&str; 2]| json!({"question": text, "options": labels.map(|l| json!({"label": l}))});
    assert_eq!(ask(json!([q("a?", ["x", "y"]), q("b?", ["x", "y"])])), false);
    assert_eq!(ask(json!([q("a?", ["x", "y"]), q("a?", ["x", "y"])])), true, "the answers go back by the question's text");
    let long = "l".repeat(80);
    assert_eq!(ask(json!([q("a?", [&format!("{long}1"), &format!("{long}2")])])), true, "both read the same on the card");
}

#[test]
fn questions_that_differ_only_beyond_what_is_shown_go_to_the_terminal() {
    let same = "q".repeat(300);
    let q = |end: &str| json!({"question": format!("{same}{end}"), "options": [{"label": "x"}, {"label": "y"}]});
    let v = summarize(&json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [q("A"), q("B")]}}));
    assert_eq!(v["truncated"], true);
}

/// Every page and every paired computer is sent the whole list, again and again.
#[test]
fn a_description_is_cut_like_the_rest() {
    for (tool, input) in [("Bash", json!({"command": "ls"})), ("apply_patch", json!({"command": "*** Begin Patch\n*** Update File: a.rs\n"}))] {
        let mut input = input;
        input["description"] = json!("d".repeat(990_000));
        let v = summarize(&json!({"tool_name": tool, "tool_input": input}));
        assert!(v.to_string().len() < 5_000, "{tool}: {}", v.to_string().len());
        input["description"] = json!({"no": "text"});
        assert_eq!(summarize(&json!({"tool_name": tool, "tool_input": input}))["description"], Value::Null);
    }
}

/// A laptop that slept: the request is gone from the page, so its agent asks in its own window now, not in 20 seconds.
#[tokio::test]
async fn a_hook_whose_request_expired_goes_at_once() {
    let (b, t) = clocked();
    let b = Arc::new(b);
    let rid = b.add(json!({"tool_name": "Bash"}));
    let hook = tokio::spawn({
        let b = b.clone();
        async move { b.wait(&rid, Duration::from_secs(20)).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    *t.lock().unwrap() += 3600.0;
    assert!(b.pending().is_empty());
    assert_eq!(tokio::time::timeout(Duration::from_secs(1), hook).await.expect("still waits").unwrap(), None);
}
