//! The list of features: every address has one owner, and only the HUD's own pages may act.
use hud_core::api::{new_token, router, AppState};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths};
use hud_core::features::{all, sessions::for_modules, Parts};
use hud_core::tracker::Tracker;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, RwLock};

#[test]
fn every_address_has_exactly_one_owner() {
    let list = all(Parts::default());
    let paths: Vec<&str> = list.iter().flat_map(|f| f.topics()).map(|t| t.path).collect();
    let names: Vec<&str> = list.iter().flat_map(|f| f.topics()).map(|t| t.name).collect();
    let actions: Vec<&str> = list.iter().flat_map(|f| f.actions()).copied().collect();
    let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    assert_eq!((set(&paths).len(), set(&names).len(), set(&actions).len()), (paths.len(), names.len(), actions.len()), "one twice");
    let known = set(&[
        "state", "history", "system", "projects", "usage/series", "activity", "git", "feed", "graph", "media", "media/art",
        "launch",
    ]);
    assert!(set(&paths).is_superset(&known), "scripts and older pages use these");
    // Exact: what the HUD can be asked to do grows only on purpose.
    let known = ["resume", "launch", "open", "projects/status", "media/toggle", "media/next", "media/prev"];
    let addons = ["look", "update", "allow", "install", "cancel", "undo", "remove", "restore", "check", "fetch"].map(|a| format!("addons/{a}"));
    let setup = ["hook", "login", "save", "code", "pair", "restart", "quit", "window"].map(|a| format!("setup/{a}"));
    assert_eq!(set(&actions), known.map(String::from).into_iter().chain(addons).chain(setup).collect());
    let private = list.iter().flat_map(|f| f.topics()).find(|t| t.name == "setup").unwrap();
    assert!(private.for_modules.is_none() && private.for_web.is_none());
}

/// Every feature on a machine that has nothing.
fn core(tmp: &tempfile::TempDir) -> AppState {
    AppState {
        tracker: Mutex::new(Tracker::new(tmp.path().join("t"), None)),
        broker: Arc::new(Broker::new()),
        agents: Default::default(),
        config: Arc::new(RwLock::new(Config::defaults())),
        peers: None,
        features: all(Parts::default()),
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: new_token(),
        paths: Paths::dev(tmp.path()),
        ui_dir: tmp.path().join("ui"),
        clock: Arc::new(|| 1000.0),
    }
}

/// Its address and token.
async fn serve(tmp: &tempfile::TempDir) -> (String, String) {
    let state = Arc::new(core(tmp));
    let token = state.token.clone();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, router(state)).await.unwrap() });
    (base, token)
}

#[tokio::test]
async fn a_page_from_elsewhere_cannot_act() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, token) = serve(&tmp).await;
    // one for all: Windows runs out of buffers with a new connection for each of these
    let client = reqwest::Client::new();
    let post = |path: &str, origin: Option<&str>| {
        let r = client.post(format!("{base}/api/{path}")).header("x-hud-token", &token).body("{}");
        origin.map_or_else(|| r.try_clone().unwrap(), |o| r.try_clone().unwrap().header("Origin", o)).send()
    };
    let list = all(Parts::default());
    let mut paths: Vec<&str> = list.iter().flat_map(|f| f.actions()).copied().collect();
    paths.extend(["permission", "permission/x/decide", "permission/x/cancel", "log", "layout", "layout/data", "media/nope", "nope"]);
    for path in paths {
        for origin in ["http://evil.example", "null", "http://127.0.0.1.evil.example", "http://127.0.0.1:1", "http://127.0.0.1", ""] {
            assert_eq!(post(path, Some(origin)).await.unwrap().status(), 403, "{path} from {origin:?}");
        }
        for own in [Some(base.as_str()), None] {
            assert_ne!(post(path, own).await.unwrap().status(), 403, "{path} from {own:?}");
        }
    }
    // a name that somebody else points at this computer
    let r = reqwest::Client::new().post(format!("{base}/api/log")).header("x-hud-token", &token);
    let r = r.header("Host", "evil.example:80").header("Origin", "http://evil.example:80").body("{}");
    assert_eq!(r.send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn launch_settings_save_where_nothing_can_be_launched() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, token) = serve(&tmp).await;
    let r = reqwest::Client::new().post(format!("{base}/api/launch")).header("x-hud-token", &token);
    let r = r.json(&json!({"launch": {"mode": "editor", "editor": "zed"}})).send().await.unwrap();
    assert_eq!((r.status().as_u16(), r.json::<Value>().await.unwrap()), (200, json!({"ok": true, "error": ""})));
}

#[tokio::test]
async fn modules_get_the_listed_topics_and_no_others() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, token) = serve(&tmp).await;
    let get = |path: String| reqwest::Client::new().get(format!("{base}{path}")).header("x-hud-token", &token).send();
    let v: Value = get("/api/modules".into()).await.unwrap().json().await.unwrap();
    let topic = |name: &str, path: &str, every: u32| json!({"name": name, "path": path, "every": every});
    assert_eq!(
        v["topics"],
        json!([
            topic("state", "state", 2000),
            topic("history", "history", 15000),
            topic("usage_series", "usage/series", 60000),
            topic("activity", "activity", 5000),
            topic("git", "git", 30000),
            topic("system", "system", 3000),
            topic("projects", "projects", 30000),
            topic("feed", "feed", 10000),
        ])
    );
    let given: Vec<&str> = v["topics"].as_array().unwrap().iter().map(|t| t["path"].as_str().unwrap()).collect();
    for path in all(Parts::default()).iter().flat_map(|f| f.topics()).map(|t| t.path) {
        let status = get(format!("/api/{path}?for=module")).await.unwrap().status().as_u16();
        let own = get(format!("/api/{path}")).await.unwrap().status().as_u16();
        assert_eq!(status, if given.contains(&path) { own } else { 403 }, "{path}");
    }
    for path in ["layout?for=module", "modules?for=module", "permission/x/wait?timeout=0&for=module", "nope?for=module"] {
        assert_eq!(get(format!("/api/{path}")).await.unwrap().status(), 403, "{path}");
    }
    for query in ["for=x&for=module", "for=module&for=x", "for=web&for=module", "for=", "for=x", "for=Module"] {
        assert_eq!(get(format!("/api/state?{query}")).await.unwrap().status(), 403, "{query}");
    }
    let v: Value = get("/api/state?f%6fr=module".into()).await.unwrap().json().await.unwrap();
    assert!(v.get("settings_rev").is_none() && v.get("sessions").is_some());
    assert_eq!(get("/api/feed?for=web".into()).await.unwrap().status(), 403, "what a program here says stays here");
    let whole: Value = get("/api/state".into()).await.unwrap().json().await.unwrap();
    let reduced: Value = get("/api/state?for=module".into()).await.unwrap().json().await.unwrap();
    assert!(whole.get("settings_rev").is_some() && reduced.get("settings_rev").is_none() && reduced.get("sessions").is_some());
}

/// An allow list: whatever `/api/state` grows next stays out of modules until it is added on purpose.
#[test]
fn a_module_sees_no_request_id_command_or_new_field() {
    let state = json!({
        "now": 5, "machine": "mac", "sessions": [], "usage": {}, "usage_by_machine": {}, "peers": [], "budgets": {},
        "limits": {"five_hour": {"pct": 12}}, "plans": [1], "usage_by_agent": {}, "token": "SECRET", "settings_rev": 3, "wallpaper_luma": 0.5,
        "permissions": [
            {"id": "abc123", "tool": "Bash", "detail": "rm -rf /", "description": "d", "card": {"title": "rm"}, "questions": [{}],
             "suggestions": [1], "session_id": "s1", "cwd": "/a/b/proj/", "machine": "mac", "created": 3,
             "agent": "codex", "agent_name": "Codex"},
            {"tool": 7, "cwd": "C:\\w\\win\\", "created": "x"}, null],
    });
    assert_eq!(
        for_modules(state),
        json!({
            "now": 5, "machine": "mac", "sessions": [], "usage": {}, "usage_by_machine": {}, "peers": [], "budgets": {},
            "limits": {"five_hour": {"pct": 12}}, "plans": [1], "usage_by_agent": {},
            "permissions": [
                {"tool": "Bash", "project": "proj", "machine": "mac", "created": 3, "agent": "codex", "agent_name": "Codex"},
                {"tool": "", "project": "win", "machine": "", "created": 0},
                {"tool": "", "project": "", "machine": "", "created": 0}],
        })
    );
    assert_eq!(for_modules(Value::Null), json!({"permissions": []}));
}

/// Every field a prompt, title, task, path, command or commit text can be in says SECRET, and so does one nobody knows.
#[test]
fn a_module_that_names_websites_gets_no_prompts_titles_tasks_paths_or_commands() {
    let s = "SECRET";
    let session = json!({"id": s, "agent": "codex", "agent_name": "Codex", "model": s, "project": "hud", "cwd": s, "title": s, "phase": "waiting", "last_ts": 5.0, "machine": "mac",
        "tasks": [{"content": s, "active": s, "status": "in_progress"}], "agents": [{"id": s, "desc": s, "type": s, "started": 1.0}], "new": s});
    let sample = |topic: &str| match topic {
        "state" => json!({"now": 5, "machine": "mac", "sessions": [session], "usage": {"week": 1}, "usage_by_machine": {"mac": 1},
            "peers": [{"name": "pc", "online": false, "error": s, "new": s}], "budgets": {"week": 9}, "limits": {"week": 2}, "token": s, "new": s,
            "plans": [{"agent": "codex", "name": "Codex", "of": null, "at": 4, "windows": [], "new": s}],
            "permissions": [{"id": s, "tool": s, "detail": s, "description": s, "card": {"title": s}, "questions": [s], "session_id": s,
                             "cwd": "/SECRET/hud", "machine": "mac", "created": 3, "new": s}]}),
        "history" => json!({"sessions": [{"id": s, "project": "hud", "cwd": s, "title": s, "last_ts": 5.0, "phase": "idle", "live": true, "done": 1,
            "total": 2, "last_task": s, "machine": "mac", "new": s}], "new": s}),
        "activity" => json!({"items": [{"ts": 5.0, "kind": "edit", "path": s, "project": "hud", "session": s, "new": s}]}),
        "git" => json!({"projects": [{"name": "hud", "branch": s, "dirty": 1, "ahead": 2, "behind": 3, "subject": s, "ts": 4, "new": s}]}),
        "projects" => json!({"projects": [{"name": "hud", "root": s, "mtime": 5.0, "new": s, "status": {"stage": "building", "next": s,
            "milestones": [{"text": s, "due": "2026-12-24", "done": false, "new": s}], "done": 1, "total": 2, "new": s}}, {"name": "x", "status": null}]}),
        "system" => json!({"cpu": 1.0, "mem_used": 1, "mem_total": 2, "cpu_temp": null, "gpu_temp": 40, "new": s}),
        "usage_series" => json!({"bucket_secs": 3600, "points": [{"t": 1, "weighted": 2.0, "new": s}], "budgets": {"week": 9}, "new": s}),
        other => panic!("{other} needs a sample here"),
    };
    let list = all(Parts::default());
    let forms = list.iter().flat_map(|f| f.topics()).filter_map(|t| t.for_web.as_ref().map(|w| (t.name, (w.reduce)(sample(t.name)))));
    let got: std::collections::BTreeMap<&str, Value> = forms.collect();
    for (name, v) in &got {
        assert!(!v.to_string().contains(s), "{name}: {v}");
    }
    assert_eq!(
        got["state"],
        json!({"now": 5, "machine": "mac",
            "sessions": [{"agent": "codex", "agent_name": "Codex", "project": "hud", "phase": "waiting", "last_ts": 5.0, "machine": "mac"}], "usage": {"week": 1}, "usage_by_machine": {"mac": 1},
            "peers": [{"name": "pc", "online": false}], "budgets": {"week": 9}, "limits": {"week": 2},
            "plans": [{"agent": "codex", "name": "Codex", "of": null, "windows": []}],
            "permissions": [{"project": "hud", "machine": "mac", "created": 3}]})
    );
    assert_eq!(got["git"], json!({"projects": [{"name": "hud", "dirty": 1, "ahead": 2, "behind": 3, "ts": 4}]}));
    assert_eq!(
        got["projects"],
        json!({"projects": [{"name": "hud", "mtime": 5.0, "status": {"stage": "building", "milestones": [{"due": "2026-12-24", "done": false}], "done": 1, "total": 2}},
            {"name": "x", "status": null}]})
    );
    assert_eq!(got.keys().copied().collect::<Vec<_>>(), ["activity", "git", "history", "projects", "state", "system", "usage_series"]);
}

/// Listing the processes takes long at times; the tracker must stay free for everyone else meanwhile.
#[tokio::test]
async fn the_tracker_is_free_while_processes_are_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let me: Arc<std::sync::OnceLock<std::sync::Weak<AppState>>> = Arc::default();
    let free: Arc<Mutex<Vec<bool>>> = Arc::default();
    let (weak, seen) = (me.clone(), free.clone());
    let list = move || {
        let core = weak.get().and_then(|w| w.upgrade()).unwrap();
        seen.lock().unwrap().push(core.tracker.try_lock().is_ok());
        None // "cannot tell" is not remembered anywhere: it must not be asked again under the lock
    };
    let mut core = core(&tmp);
    core.tracker = Mutex::new(Tracker::new(tmp.path().join("t"), Some(Arc::new(list))));
    let core = Arc::new(core);
    me.set(Arc::downgrade(&core)).unwrap();
    core.snapshot(1000.0);
    core.history(1000.0);
    assert_eq!(*free.lock().unwrap(), [true, true]);
}

/// Off means that nobody asks Anthropic, and that an answer from before is gone.
#[tokio::test(start_paused = true)]
async fn plan_limits_are_asked_for_only_while_the_meter_is_on() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let list = all(Parts {
        limits: Some(Arc::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Ok(json!({"week": {"pct": 5.0}})) })
        })),
        ..Default::default()
    });
    let core = Arc::new(core(&tmp));
    let set = |on: bool| core.config.write().unwrap().set_plan_limits(on);
    let (count, limits) = (|| asked.load(Ordering::SeqCst), || core.limits.read().unwrap().clone());
    let minutes = |n: u64| tokio::time::sleep(std::time::Duration::from_secs(60 * n));
    set(false);
    let (_tx, stop) = tokio::sync::watch::channel(false);
    let usage = list.iter().find(|f| f.topics().iter().any(|t| t.name == "usage_series")).unwrap();
    let _tasks = usage.start(&core, &stop);
    minutes(10).await;
    assert_eq!((count(), limits()), (0, None));
    set(true);
    minutes(1).await;
    assert_eq!((count(), limits().is_some()), (1, true));
    minutes(6).await;
    assert!((3..=4).contains(&count()), "every two minutes: {}", count());
    set(false);
    let before = count();
    minutes(1).await;
    assert_eq!((count(), limits()), (before, None));
}

/// Switched off while Anthropic is being asked: the question is dropped, and so is its answer.
#[tokio::test(start_paused = true)]
async fn switching_the_meter_off_drops_a_question_under_way() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let answered = Arc::new(AtomicBool::new(false));
    let a = answered.clone();
    let list = all(Parts {
        limits: Some(Arc::new(move || {
            let a = a.clone();
            Box::pin(async move {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                a.store(true, Ordering::SeqCst);
                Ok(json!({"week": {"pct": 5.0}}))
            })
        })),
        ..Default::default()
    });
    let core = Arc::new(core(&tmp));
    core.config.write().unwrap().set_plan_limits(true);
    let (_tx, stop) = tokio::sync::watch::channel(false);
    let _tasks: Vec<_> = list.iter().flat_map(|f| f.start(&core, &stop)).collect();
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    core.config.write().unwrap().set_plan_limits(false);
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    assert_eq!((answered.load(Ordering::SeqCst), core.limits.read().unwrap().clone()), (false, None));
}

/// The meter falls back to an estimate without a word, so `hud.log` says why: once, not every two minutes.
#[tokio::test(start_paused = true)]
async fn the_log_says_once_why_there_are_no_plan_limits() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let n = AtomicUsize::new(0);
    let list = all(Parts {
        limits: Some(Arc::new(move || {
            let nth = n.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { if nth == 3 { Ok(json!({"week": {"pct": 5.0}})) } else { Err("Anthropic answered 429".into()) } })
        })),
        ..Default::default()
    });
    let core = Arc::new(core(&tmp));
    core.config.write().unwrap().set_plan_limits(true);
    let (_tx, stop) = tokio::sync::watch::channel(false);
    let _tasks: Vec<_> = list.iter().flat_map(|f| f.start(&core, &stop)).collect();
    let said = || std::fs::read_to_string(&core.paths.hud_log).unwrap_or_default().matches("plan limits: Anthropic answered 429").count();
    tokio::time::sleep(std::time::Duration::from_secs(5 * 60)).await;
    assert_eq!(said(), 1, "three times the same answer");
    tokio::time::sleep(std::time::Duration::from_secs(10 * 60)).await;
    assert_eq!(said(), 2, "again after it had worked");
}

/// Asking on every two minutes would only prolong it, and the numbers from before still stand.
#[tokio::test(start_paused = true)]
async fn nobody_asks_again_before_the_pause_that_was_asked_for() {
    use hud_core::features::usage::limits::Refused;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let minutes = |n: u64| std::time::Duration::from_secs(60 * n);
    let list = all(Parts {
        limits: Some(Arc::new(move || {
            let nth = n.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { if nth == 1 { Err(Refused { why: "too many".into(), wait: Some(minutes(10)) }) } else { Ok(json!({"week": {"pct": 5.0}})) } })
        })),
        ..Default::default()
    });
    let core = Arc::new(core(&tmp));
    core.config.write().unwrap().set_plan_limits(true);
    let (_tx, stop) = tokio::sync::watch::channel(false);
    let _tasks: Vec<_> = list.iter().flat_map(|f| f.start(&core, &stop)).collect();
    tokio::time::sleep(minutes(11)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 2, "the refusal came after two minutes");
    assert!(core.limits.read().unwrap().is_some());
    tokio::time::sleep(minutes(2)).await;
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

/// Its own program answers, so it is asked seldom, and not at all by those who do not use it.
#[tokio::test(start_paused = true)]
async fn antigravity_is_asked_for_its_plan_only_while_it_is_used() {
    use hud_core::agents::Reader;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let list = all(Parts {
        antigravity: Some(Arc::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
            let bucket = json!({"window": "5h", "remaining_fraction": 0.75, "reset_time": "2030-01-01T00:00:00Z"});
            Box::pin(async move { Ok(json!({"command": {"data": {"groups": [{"name": "Gemini Models", "buckets": [bucket]}]}}})) })
        })),
        ..Default::default()
    });
    let brain = tmp.path().join("brain");
    let mut core = core(&tmp);
    core.tracker = Mutex::new(Tracker::new(tmp.path().join("t"), None).with(Reader::Antigravity, brain.clone()));
    let core = Arc::new(core);
    let minutes = |n: u64| tokio::time::sleep(std::time::Duration::from_secs(60 * n));
    let (_tx, stop) = tokio::sync::watch::channel(false);
    let _tasks: Vec<_> = list.iter().flat_map(|f| f.start(&core, &stop)).collect();
    let count = || asked.load(Ordering::SeqCst);
    minutes(30).await;
    assert_eq!(count(), 0, "nobody works with it");

    let now = (core.clock)();
    let line = json!({"type": "USER_INPUT", "created_at": chrono::DateTime::from_timestamp(now as i64 - 60, 0).unwrap().to_rfc3339(), "content": "hi"});
    let file = brain.join("0248cf75-bf55-4000-8000-000000000001/.system_generated/logs/transcript.jsonl");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, format!("{line}\n")).unwrap();
    core.lock_tracker().poll(now);
    assert_eq!(core.lock_tracker().transcripts().count(), 1);
    minutes(1).await;
    assert_eq!(count(), 1);
    let plans = core.plans(now);
    assert_eq!((plans[0].name.as_str(), &plans[0].windows[0]["pct"]), ("Antigravity", &json!(25.0)));
    minutes(30).await;
    assert!((3..=4).contains(&count()), "every ten minutes: {}", count());
    core.config.write().unwrap().set_agent("antigravity", false);
    let before = count();
    minutes(30).await;
    assert_eq!((count(), core.plans(now).len()), (before, 0));
}
