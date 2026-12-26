use async_trait::async_trait;
use hud_core::api::{new_token, router, AppState, PeerView, Peers};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths};
use hud_core::features::brain::{graph::Graph, Brain};
use hud_core::features::launch::Launcher;
use hud_core::features::media::{Media, Player};
use hud_core::features::sessions::{merged_state, Sessions};
use hud_core::features::{all, Feature, Parts};
use hud_core::server_info;
use hud_core::tracker::{Tracker, TrackerSnap, Usage};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Fixture {
    base: String,
    port: u16,
    token: String,
    tmp: TempDir,
    wallpaper: hud_core::features::wallpaper::Luma,
    limits: hud_core::features::usage::limits::Limits,
    agents: Arc<hud_core::agents::Agents>,
    stop: tokio::sync::watch::Sender<bool>,
}

struct OneSong;
impl Player for OneSong {
    fn state(&self) -> Value {
        json!({"ok": true, "title": "T"})
    }
    fn art(&self) -> Option<(String, Vec<u8>)> {
        None
    }
    fn press(&self, what: &str) -> Value {
        json!({"ok": what != "prev"})
    }
}

type Features = Vec<Arc<dyn Feature>>;

/// Every feature, on a machine with nothing to offer but what `parts` adds.
fn bare() -> Features {
    all(Parts::default())
}

fn with_player() -> Features {
    let player = Media::with_timing(Arc::new(OneSong), Duration::ZERO, Duration::ZERO);
    all(Parts { player: Some(Arc::new(player)), ..Default::default() })
}

struct FakePeers;
#[async_trait]
impl Peers for FakePeers {
    fn machine(&self) -> String {
        "me".into()
    }
    fn views(&self) -> Vec<PeerView> {
        vec![]
    }
    async fn histories(&self) -> BTreeMap<String, Vec<Value>> {
        BTreeMap::from([(
            "box".to_string(),
            vec![json!({"id": "p1", "last_ts": 500.0, "live": 1}), json!("junk"), json!({"id": "p2", "last_ts": 5.0})],
        )])
    }
    async fn remote_decide(&self, machine: &str, rid: &str, decision: &str, answers: Option<&Value>, _always: Option<&Value>, _reason: Option<&Value>) -> bool {
        machine == "box" && rid == "r" && (decision == "allow" || (decision == "answer" && answers == Some(&json!([[1]]))))
    }
    async fn remote_cancel(&self, machine: &str, rid: &str) -> bool {
        machine == "box" && rid == "r"
    }
}

async fn start(features: Features, peers: Option<Arc<dyn Peers>>) -> Fixture {
    start_cfg(features, peers, |_| Config::defaults()).await
}

/// Like `start`, with a config built from the fixture's temp folder.
async fn start_cfg(features: Features, peers: Option<Arc<dyn Peers>>, cfg: impl FnOnce(&std::path::Path) -> Config) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = cfg(tmp.path());
    let ui = tmp.path().join("ui");
    std::fs::create_dir_all(ui.join("vendor")).unwrap();
    std::fs::write(ui.join("index.html"), "<html>idx</html>").unwrap();
    std::fs::write(ui.join("dashboard.html"), "<html>dash</html>").unwrap();
    std::fs::write(ui.join("vendor/x.mjs"), "export {}").unwrap();
    std::fs::write(ui.join("notes.txt"), "no").unwrap();
    std::fs::write(tmp.path().join("secret.txt"), "secret").unwrap();
    let root = tmp.path().join("transcripts");
    std::fs::create_dir_all(&root).unwrap();
    let token = new_token();
    let wallpaper: hud_core::features::wallpaper::Luma = Default::default();
    let limits: hud_core::features::usage::limits::Limits = Default::default();
    let agents: Arc<hud_core::agents::Agents> = Default::default();
    let stop = tokio::sync::watch::Sender::default();
    let state = Arc::new(AppState {
        tracker: std::sync::Mutex::new(Tracker::new(root, None)),
        broker: Arc::new(Broker::new()),
        agents: agents.clone(),
        config: Arc::new(RwLock::new(cfg)),
        peers,
        features,
        wallpaper: wallpaper.clone(),
        limits: limits.clone(),
        stop: stop.clone(),
        token: token.clone(),
        paths: Paths::dev(tmp.path()),
        ui_dir: ui,
        clock: Arc::new(|| 1000.0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    Fixture { base: format!("http://127.0.0.1:{port}"), port, token, tmp, wallpaper, limits, agents, stop }
}

impl Fixture {
    fn get(&self, p: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().get(format!("{}{p}", self.base)).header("X-HUD-Token", &self.token)
    }
    fn post(&self, p: &str) -> reqwest::RequestBuilder {
        reqwest::Client::new().post(format!("{}{p}", self.base)).header("X-HUD-Token", &self.token)
    }
    async fn raw_status(&self, path: &str) -> u16 {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        let mut buf = String::new();
        s.read_to_string(&mut buf).await.unwrap();
        buf.split(' ').nth(1).unwrap().parse().unwrap()
    }
}

async fn plain() -> Fixture {
    start(bare(), None).await
}

#[tokio::test]
async fn static_serves_ui_file() {
    let f = plain().await;
    let r = f.get("/").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(r.text().await.unwrap(), "<html>idx</html>");
    let r = f.get("/vendor/x.mjs").send().await.unwrap();
    assert_eq!(r.headers()["content-type"], "text/javascript; charset=utf-8");
    assert_eq!(r.headers()["cache-control"], "max-age=86400");
    let r = f.get("/dashboard.html").send().await.unwrap();
    assert_eq!(r.headers()["cache-control"], "no-store");
}

#[tokio::test]
async fn static_refuses_traversal() {
    let f = plain().await;
    assert_eq!(f.raw_status("/../secret.txt").await, 404);
    assert_eq!(f.raw_status("/%2e%2e/secret.txt").await, 404);
    assert_eq!(f.raw_status("/vendor/..%2f..%2fsecret.txt").await, 404);
    assert_eq!(f.raw_status("/index.html").await, 200);
}

#[tokio::test]
async fn static_unknown_type_is_404() {
    let f = plain().await;
    assert_eq!(f.get("/notes.txt").send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn api_needs_token() {
    let f = plain().await;
    let c = reqwest::Client::new();
    let gets = ["/api/state", "/api/history", "/api/system", "/api/media", "/api/media/art", "/api/graph", "/api/permission/x/wait", "/api/projects", "/api/nope"];
    let posts = ["/api/permission", "/api/permission/x/decide", "/api/permission/x/cancel", "/api/log", "/api/resume", "/api/open", "/api/media/toggle", "/api/nope"];
    for bad in [None, Some("wrong")] {
        for p in gets {
            let mut r = c.get(format!("{}{p}", f.base));
            if let Some(t) = bad {
                r = r.header("X-HUD-Token", t);
            }
            let r = r.send().await.unwrap();
            assert_eq!(r.status(), 403, "GET {p}");
            assert_eq!(r.json::<Value>().await.unwrap(), json!({"error": "forbidden"}));
        }
        for p in posts {
            let mut r = c.post(format!("{}{p}", f.base));
            if let Some(t) = bad {
                r = r.header("X-HUD-Token", t);
            }
            assert_eq!(r.send().await.unwrap().status(), 403, "POST {p}");
        }
    }
    assert_eq!(f.get("/api/nope").send().await.unwrap().status(), 404);
    assert_eq!(f.post("/api/nope").send().await.unwrap().status(), 404);
}


#[tokio::test]
async fn art_accepts_query_token_only_there() {
    let f = start(bare(), None).await;
    let c = reqwest::Client::new();
    let art = c.get(format!("{}/api/media/art?t={}", f.base, f.token)).send().await.unwrap();
    assert_eq!(art.status(), 404);
    let state = c.get(format!("{}/api/state?t={}", f.base, f.token)).send().await.unwrap();
    assert_eq!(state.status(), 403);
}

#[tokio::test]
async fn state_shape() {
    let f = plain().await;
    let v: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    for k in ["now", "machine", "sessions", "permissions", "usage", "usage_by_machine", "peers", "budgets"] {
        assert!(v.get(k).is_some(), "missing {k}");
    }
    assert_eq!(v["machine"], "local");
    assert!(v["usage_by_machine"].get("local").is_some());
    assert!(v["budgets"]["five_hour"].is_number());
}

#[tokio::test]
async fn permission_round_trip() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).send().await.unwrap().json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(st["permissions"][0]["id"], id.as_str());
    assert_eq!(st["permissions"][0]["machine"], "local");
    assert_eq!(st["permissions"][0]["detail"], "ls");
    let r = f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "allow"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": true}));
    let w: Value = f.get(&format!("/api/permission/{id}/wait?timeout=2")).send().await.unwrap().json().await.unwrap();
    assert_eq!(w, json!({"decision": "allow"}));
    let r = f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "allow"})).send().await.unwrap();
    assert_eq!(r.status(), 409);
}

#[tokio::test]
async fn wait_wakes_on_decide() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "Bash"})).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let w = f.get(&format!("/api/permission/{id}/wait?timeout=10")).send();
    let d = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "deny"})).send().await.unwrap();
    };
    let (w, _) = tokio::join!(w, d);
    assert_eq!(w.unwrap().json::<Value>().await.unwrap(), json!({"decision": "deny", "message": "Denied from the HUD."}));
}

#[tokio::test(start_paused = true)]
async fn wait_timeout_capped_at_20() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "Bash"})).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let t0 = tokio::time::Instant::now();
    let w: Value = f.get(&format!("/api/permission/{id}/wait?timeout=999")).send().await.unwrap().json().await.unwrap();
    let took = t0.elapsed();
    assert_eq!(w, json!({"decision": null}));
    // the paused clock runs ahead of what is on its way, further on a busy computer: far from 999 is enough
    assert!(took >= Duration::from_secs(20) && took < Duration::from_secs(60), "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn wait_default_20_and_negative_0() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "Bash"})).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let t0 = tokio::time::Instant::now();
    f.get(&format!("/api/permission/{id}/wait?timeout=abc")).send().await.unwrap();
    let took = t0.elapsed();
    assert!(took >= Duration::from_secs(20) && took < Duration::from_secs(60), "{took:?}");
    let t0 = tokio::time::Instant::now();
    f.get(&format!("/api/permission/{id}/wait?timeout=-5")).send().await.unwrap();
    assert!(t0.elapsed() < Duration::from_secs(15), "{:?}", t0.elapsed()); // not the 20 s of no number
}

#[tokio::test]
async fn cancel_removes() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "Bash"})).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(f.post(&format!("/api/permission/{id}/cancel")).send().await.unwrap().status(), 200);
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(st["permissions"], json!([]));
}

/// Its card would have an Allow button and nothing to read.
#[tokio::test]
async fn what_asks_for_nothing_gets_no_card() {
    let f = plain().await;
    for body in [json!({}), json!({"tool_name": ""}), json!({"tool_name": 5}), json!({"tool_name": "Bash", "hook_event_name": "PreToolUse"})] {
        assert_eq!(f.post("/api/permission").json(&body).send().await.unwrap().status(), 409, "{body}");
    }
    let odd = json!({"tool_name": "Bash", "hook_event_name": "PermissionRequest", "cwd": [1], "session_id": {"a": 1}});
    assert_eq!(f.post("/api/permission").json(&odd).send().await.unwrap().status(), 200);
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!((&st["permissions"][0]["cwd"], &st["permissions"][0]["session_id"]), (&Value::Null, &Value::Null), "the pages take them for text");
}

#[tokio::test]
async fn a_body_that_cannot_be_read_does_nothing() {
    let f = plain().await;
    for path in ["/api/log", "/api/layout", "/api/setup/quit", "/api/permission/x/cancel"] {
        assert_eq!(f.post(path).body("{\"a\":").send().await.unwrap().status(), 413, "{path}");
    }
    assert_eq!(f.post("/api/log").send().await.unwrap().status(), 200, "none at all is an empty one");
}

/// Whoever waits hears at once that the HUD ends, and does not hold it up.
#[tokio::test]
async fn a_hook_that_waits_does_not_hold_up_the_end() {
    let f = plain().await;
    let r: Value = f.post("/api/permission").json(&json!({"tool_name": "Bash"})).send().await.unwrap().json().await.unwrap();
    let wait = f.get(&format!("/api/permission/{}/wait?timeout=20", r["id"].as_str().unwrap())).send();
    let stop = f.stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        stop.send_replace(true);
    });
    let t = Instant::now();
    let v: Value = wait.await.unwrap().json().await.unwrap();
    assert_eq!(v["decision"], Value::Null);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

#[tokio::test]
async fn a_request_that_cannot_be_read_gets_no_card() {
    let f = plain().await;
    let big = format!("{{\"tool_name\":\"Bash\",\"pad\":\"{}\"}}", "a".repeat(1_100_000));
    for body in [big, "{\"tool_name\":".into()] {
        assert_eq!(f.post("/api/permission").body(body).send().await.unwrap().status(), 413);
    }
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(st["permissions"], json!([]));
}

#[tokio::test]
async fn log_appends_capped() {
    let f = plain().await;
    let r = f.post("/api/log").json(&json!({"msg": "a\nb"})).send().await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": true}));
    let log = std::fs::read_to_string(f.tmp.path().join(".hud-app-dev/ui.log")).unwrap();
    assert!(log.trim_end().ends_with(" a b"), "{log:?}");
}

#[test]
fn logs_cap_and_cut() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sub/x.log");
    hud_core::logs::append_capped(&p, &"z".repeat(900));
    let l = std::fs::read_to_string(&p).unwrap();
    assert_eq!(l.len(), "YYYY-MM-DD HH:MM:SS ".len() + 500 + 1);
    std::fs::write(&p, "q".repeat(200_001)).unwrap();
    hud_core::logs::append_capped(&p, "fresh");
    let l = std::fs::read_to_string(&p).unwrap();
    assert_eq!(l.lines().count(), 1);
    assert!(l.ends_with(" fresh\n"));
}

#[tokio::test]
async fn helper_routes_404_without_helpers() {
    let f = plain().await;
    for p in ["/api/system", "/api/media", "/api/media/art", "/api/graph"] {
        assert_eq!(f.get(p).send().await.unwrap().status(), 404, "{p}");
    }
    assert_eq!(f.post("/api/media/toggle").send().await.unwrap().status(), 404);
    assert_eq!(f.post("/api/resume").json(&json!({"session_id": "x"})).send().await.unwrap().status(), 404);
    assert_eq!(f.post("/api/open").json(&json!({"path": "x"})).send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn media_press_checks_origin() {
    let f = start(with_player(), None).await;
    let r = f.post("/api/media/toggle").header("Origin", "http://evil").send().await.unwrap();
    assert_eq!(r.status(), 403);
    let r = f.post("/api/media/toggle").header("Origin", &f.base).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": true, "state": {"ok": true, "title": "T"}}));
    assert_eq!(f.post("/api/media/other").send().await.unwrap().status(), 404);
}

#[tokio::test]
async fn media_names_its_machine_and_peer_defaults_are_502() {
    let f = start(with_player(), None).await;
    let v: Value = f.get("/api/media").send().await.unwrap().json().await.unwrap();
    assert_eq!(v, json!({"ok": true, "title": "T", "machine": "local"}));

    let f = start(with_player(), Some(Arc::new(FakePeers))).await;
    let v: Value = f.get("/api/media?from=me").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["machine"], "me");
    let r = f.get("/api/media?from=box").send().await.unwrap();
    assert_eq!(r.status(), 502);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"error": "peer"}));
    let r = reqwest::Client::new().get(format!("{}/api/media/art?from=box&t={}", f.base, f.token)).send().await.unwrap();
    assert_eq!(r.status(), 404);
    let r = f.post("/api/media/next").json(&json!({"machine": "box"})).send().await.unwrap();
    assert_eq!(r.status(), 502);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": false, "error": "peer"}));
    let press = |what: &str| f.post(&format!("/api/media/{what}")).json(&json!({"machine": "me"})).send();
    assert_eq!(press("next").await.unwrap().json::<Value>().await.unwrap()["ok"], true);
    assert_eq!(press("prev").await.unwrap().json::<Value>().await.unwrap()["ok"], false, "the player got the right button");
}

#[tokio::test]
async fn history_merges_peers() {
    let f = start(bare(), Some(Arc::new(FakePeers))).await;
    let v: Value = f.get("/api/history").send().await.unwrap().json().await.unwrap();
    let rows = v["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], "p1");
    assert_eq!(rows[0]["machine"], "box");
    assert_eq!(rows[0]["live"], true);
    assert_eq!(rows[1]["live"], false);
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(st["machine"], "me");
    let r = f.post("/api/permission/r/decide").json(&json!({"decision": "allow", "machine": "box"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
}

#[test]
fn merged_state_aligns_peer_clock() {
    let local = TrackerSnap { now: 1000.0, sessions: vec![], usage: Usage::default(), usage_by_agent: Default::default() };
    let views = vec![
        PeerView {
            name: "box".into(),
            online: true,
            error: None,
            state: Some(json!({
                "now": 990.0,
                "sessions": [{"id": "s", "last_ts": 980.0, "agents": [{"started": 970.0}]}],
                "permissions": [{"id": "p", "created": 985.0}],
                "usage": {"week": 1},
            })),
        },
        PeerView { name: "off".into(), online: false, error: Some("down".into()), state: None },
    ];
    let v = merged_state(&local, vec![json!({"id": "l"})], "me", &views);
    let s = &v["sessions"][0];
    assert_eq!((s["last_ts"].as_f64(), s["agents"][0]["started"].as_f64(), s["machine"].as_str()), (Some(990.0), Some(980.0), Some("box")));
    let p = v["permissions"].as_array().unwrap().iter().find(|p| p["id"] == "p").unwrap();
    assert_eq!(p["created"].as_f64(), Some(995.0));
    assert_eq!(v["permissions"][0]["machine"], "me");
    assert_eq!(v["usage_by_machine"]["box"], json!({"week": 1}));
    assert!(v["usage_by_machine"].get("me").is_some());
    assert_eq!(v["peers"][1], json!({"name": "off", "online": false, "error": "down"}));
}

#[tokio::test]
async fn already_running_true_for_live_server() {
    let f = plain().await;
    let p = f.tmp.path().join("server.json");
    server_info::write(&p, f.port, &f.token).unwrap();
    assert!(server_info::already_running(&p).await);
    server_info::write(&p, f.port, "wrong").unwrap();
    assert!(!server_info::already_running(&p).await);
    assert!(!server_info::already_running(&f.tmp.path().join("missing.json")).await);
}

#[tokio::test]
async fn whoever_installs_can_ask_the_running_hud() {
    let f = plain().await;
    let p = f.tmp.path().join("server.json");
    server_info::write(&p, f.port, &f.token).unwrap();
    assert_eq!(server_info::act(&p, "state", json!({})).await.unwrap_err(), "not found");
    assert_eq!(server_info::act(&p, "setup/quit", json!({})).await.unwrap_err(), "Not available here", "this one has no app around it");
    assert_eq!(server_info::act(&f.tmp.path().join("missing.json"), "setup/quit", json!({})).await.unwrap_err(), "The HUD does not answer");
}

#[test]
fn remove_if_ours_keeps_others() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("server.json");
    server_info::write(&p, 1, "other").unwrap();
    server_info::remove_if_ours(&p, "mine");
    assert!(p.exists());
    server_info::remove_if_ours(&p, "other");
    assert!(!p.exists());
}

#[test]
fn token_is_32_hex() {
    let t = new_token();
    assert_eq!(t.len(), 32);
    assert!(t.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
}

#[test]
fn broker_wait_future_is_send() {
    fn assert_send<T: Send>(_: &T) {}
    let b = Broker::new();
    assert_send(&b.wait("x", Duration::from_secs(1)));
}

#[tokio::test]
async fn slow_graph_does_not_block_state() {
    let graph = Arc::new(std::sync::Mutex::new(Graph::new(vec![])));
    let f = start(vec![Arc::new(Sessions), Arc::new(Brain(Some(graph.clone())))], None).await;
    let (held, holds) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let busy = std::thread::spawn(move || {
        let _walking = graph.lock().unwrap();
        held.send(()).unwrap();
        // the end is for a HUD whose state waits for the graph, so that the test fails and does not hang
        let _ = released.recv_timeout(Duration::from_secs(30));
    });
    holds.recv().unwrap();
    let slow = tokio::spawn(f.get("/api/graph").send());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!slow.is_finished());
    assert_eq!(f.get("/api/state").send().await.unwrap().status(), 200);
    assert!(!busy.is_finished(), "state waited until the graph was free");
    assert!(!slow.is_finished());
    drop(release);
    assert_eq!(slow.await.unwrap().unwrap().status(), 200);
    busy.join().unwrap();
}

#[tokio::test]
async fn state_reports_wallpaper_luma() {
    let f = plain().await;
    let v: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["wallpaper_luma"], Value::Null);
    *f.wallpaper.write().unwrap() = Some(0.123456);
    let v: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["wallpaper_luma"], json!(0.123));
}

/// A peer whose state carries plan limits.
struct LimitPeer;
#[async_trait]
impl Peers for LimitPeer {
    fn machine(&self) -> String {
        "me".into()
    }
    fn views(&self) -> Vec<PeerView> {
        // its clock is 100 s ahead
        let plan = |agent: &str, at: f64| json!({"agent": agent, "name": agent, "of": null, "at": at, "windows": [{"minutes": 300, "pct": at, "resets_at": null}]});
        let st = json!({"now": 1100.0, "sessions": [], "usage": {}, "limits": {"week": {"pct": 18.0, "resets_at": null}},
            "plans": [plan("codex", 1050.0), plan("antigravity", 1090.0), {"agent": "codex"}, 7]});
        vec![PeerView { name: "box".into(), online: true, error: None, state: Some(st) }]
    }
    async fn histories(&self) -> BTreeMap<String, Vec<Value>> {
        BTreeMap::new()
    }
    async fn remote_decide(&self, _: &str, _: &str, _: &str, _: Option<&Value>, _: Option<&Value>, _: Option<&Value>) -> bool {
        false
    }
    async fn remote_cancel(&self, _: &str, _: &str) -> bool {
        false
    }
}

#[tokio::test]
async fn state_limits_are_own_else_a_peers() {
    let f = start(bare(), Some(Arc::new(LimitPeer))).await;
    let v: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["limits"]["week"]["pct"], json!(18.0));
    *f.limits.write().unwrap() = Some(json!({"week": {"pct": 3.0}}));
    let v: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["limits"]["week"]["pct"], json!(3.0));
}

#[tokio::test]
async fn every_agents_plan_is_shown_once_with_the_newest_word() {
    let f = start_cfg(bare(), Some(Arc::new(LimitPeer)), |_| {
        let mut c = Config::defaults();
        c.set_agent("antigravity", false);
        c
    })
    .await;
    let plans = || async { f.get("/api/state").send().await.unwrap().json::<Value>().await.unwrap()["plans"].clone() };
    let codex = |at: f64, pct: f64| json!({"agent": "codex", "name": "codex", "of": null, "at": at, "windows": [{"minutes": 300, "pct": pct, "resets_at": null}]});
    let got = plans().await;
    assert_eq!((got.as_array().unwrap().len(), &got[0]["agent"], &got[0]["windows"][0]["pct"]), (2, &json!("claude"), &json!(18.0)));
    assert_eq!(got[1], codex(950.0, 1050.0), "in our time");
    let own = |at: f64| vec![serde_json::from_value(codex(at, 1.0)).unwrap()];
    f.agents.set_plans("codex", own(949.0));
    assert_eq!(plans().await[1], codex(950.0, 1050.0));
    f.agents.set_plans("codex", own(951.0));
    assert_eq!(plans().await[1], codex(951.0, 1.0));
}

#[tokio::test]
async fn with_plan_limits_off_no_computers_figures_are_shown() {
    let off = |_: &std::path::Path| {
        let mut c = Config::defaults();
        c.set_plan_limits(false);
        c
    };
    let f = start_cfg(bare(), Some(Arc::new(LimitPeer)), off).await;
    f.agents.set_plans("antigravity", vec![serde_json::from_value(json!({"agent": "antigravity", "name": "a", "of": null, "at": 1000.0, "windows": [{"minutes": 300, "pct": 1.0, "resets_at": null}]})).unwrap()]);
    let v: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["limits"], Value::Null);
    let of: Vec<&Value> = v["plans"].as_array().unwrap().iter().map(|p| &p["agent"]).collect();
    assert_eq!(of, ["codex"], "it says so itself in its logs; the others would have to be asked");
}

#[tokio::test]
async fn closed_wait_connection_cancels_request() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "Bash"})).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
    let req = format!("GET /api/permission/{id}/wait?timeout=20 HTTP/1.1\r\nHost: x\r\nX-HUD-Token: {}\r\n\r\n", f.token);
    s.write_all(req.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await; // the HUD cannot say that it has begun to wait
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(st["permissions"].as_array().unwrap().len(), 1, "still waiting while the hook is connected");
    drop(s); // the hook was killed: its socket closes
    let mut gone = false;
    for _ in 0..200 {
        // at most 10 s: after 25 s a card that nobody waits for goes by itself
        tokio::time::sleep(Duration::from_millis(50)).await;
        let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
        if st["permissions"] == json!([]) {
            gone = true;
            break;
        }
    }
    assert!(gone, "the card must go as soon as the hook's connection closes");
}

#[tokio::test]
async fn answers_round_trip_to_the_wait() {
    let f = plain().await;
    let payload = json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [
        {"question": "Pick?", "header": "P", "multiSelect": false, "options": [{"label": "One"}, {"label": "Two"}]}]}});
    let id = f.post("/api/permission").json(&payload).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let st: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!(st["permissions"][0]["questions"][0]["options"][1]["label"], "Two");
    let r = f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "allow"})).send().await.unwrap();
    assert_eq!(r.status(), 409, "allow without answers does not answer a question");
    let r = f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "allow", "answers": [[1]]})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let w: Value = f.get(&format!("/api/permission/{id}/wait?timeout=2")).send().await.unwrap().json().await.unwrap();
    let mut want = payload["tool_input"].clone();
    want["answers"] = json!({"Pick?": "Two"});
    assert_eq!(w, json!({"decision": "allow", "updated_input": want}));
}

#[tokio::test]
async fn deny_wait_carries_message() {
    let f = plain().await;
    let id = f.post("/api/permission").json(&json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": "p"}})).send().await.unwrap().json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "deny"})).send().await.unwrap();
    let w: Value = f.get(&format!("/api/permission/{id}/wait?timeout=2")).send().await.unwrap().json().await.unwrap();
    assert_eq!(w, json!({"decision": "deny", "message": "Keep planning — not approved from the HUD."}));
}

#[tokio::test]
async fn peer_decide_and_cancel_are_forwarded() {
    let f = start(bare(), Some(Arc::new(FakePeers))).await;
    let r = f.post("/api/permission/r/decide").json(&json!({"decision": "answer", "answers": [[1]], "machine": "box"})).send().await.unwrap();
    assert_eq!(r.status(), 200, "answers travel with the forwarded decision");
    let r = f.post("/api/permission/r/cancel").json(&json!({"machine": "box"})).send().await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": true}));
    let r = f.post("/api/permission/zz/cancel").json(&json!({"machine": "box"})).send().await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": false}));
}

// ---- projects and status files ----

/// Says yes to every folder it is asked to open, and runs nothing.
struct Opener;
impl Launcher for Opener {
    fn which(&self, _: &str) -> Option<std::path::PathBuf> {
        None
    }
    fn spawn(&self, _: &[String], _: &std::path::Path) -> std::io::Result<()> {
        panic!("must not spawn")
    }
    fn open(&self, _: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }
    fn run(&self, _: &[String]) -> std::io::Result<String> {
        panic!("must not run")
    }
}

async fn with_projects() -> Fixture {
    let features = all(Parts { launcher: Some(Arc::new(Opener)), ..Default::default() });
    start_cfg(features, None, |tmp| {
        std::fs::create_dir_all(tmp.join("projects/alpha")).unwrap();
        let mut c = Config::defaults();
        c.brain.folders = vec![tmp.join("projects").to_string_lossy().into_owned()];
        c
    })
    .await
}

fn status_file(f: &Fixture) -> std::path::PathBuf {
    f.tmp.path().join("projects/status/alpha.md")
}

#[tokio::test]
async fn projects_lists_with_and_without_status() {
    let f = with_projects().await;
    let v: Value = f.get("/api/projects").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["projects"][0]["name"], "alpha");
    assert!(v["projects"][0]["status"].is_null());
    std::fs::create_dir_all(status_file(&f).parent().unwrap()).unwrap();
    std::fs::write(status_file(&f), "stage: refining\n").unwrap();
    let v: Value = f.get("/api/projects").send().await.unwrap().json().await.unwrap();
    assert_eq!(v["projects"].as_array().unwrap().len(), 1, "status folder is not a project");
    assert_eq!(v["projects"][0]["status"]["stage"], "refining");
}

#[tokio::test]
async fn status_post_sets_stage_and_creates_file() {
    let f = with_projects().await;
    let r = f.post("/api/projects/status").json(&json!({"name": "alpha", "stage": "live"})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["status"]["stage"], "live");
    let text = std::fs::read_to_string(status_file(&f)).unwrap();
    assert!(text.starts_with("# Status") && text.contains("stage: live"), "{text}");
    let r = f.post("/api/projects/status").json(&json!({"name": "alpha", "stage": "shipping"})).send().await.unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "Unknown stage");
}

#[tokio::test]
async fn status_post_refuses_bad_names() {
    let f = with_projects().await;
    for name in ["../alpha", "a/b", "status", "nope", ""] {
        let r = f.post("/api/projects/status").json(&json!({"name": name, "next": "x"})).send().await.unwrap();
        assert_eq!(r.status(), 400, "{name}");
        assert_eq!(r.json::<Value>().await.unwrap()["error"], "Unknown project");
    }
    assert!(!f.tmp.path().join("projects/status").exists());
    assert!(!f.tmp.path().join("projects/alpha.md").exists());
}

#[tokio::test]
async fn status_post_toggle_refuses_stale_text() {
    let f = with_projects().await;
    std::fs::create_dir_all(status_file(&f).parent().unwrap()).unwrap();
    std::fs::write(status_file(&f), "- [ ] a\n").unwrap();
    let r = f.post("/api/projects/status").json(&json!({"name": "alpha", "toggle": {"index": 0, "text": "b", "done": false}})).send().await.unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap()["error"], "File changed, refresh");
    assert_eq!(std::fs::read_to_string(status_file(&f)).unwrap(), "- [ ] a\n");
    let r = f.post("/api/projects/status").json(&json!({"name": "alpha", "toggle": {"index": 0, "text": "a", "done": false}})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(std::fs::read_to_string(status_file(&f)).unwrap(), "- [x] a\n");
}

#[tokio::test]
async fn open_accepts_listed_project_root() {
    let f = with_projects().await;
    let root = f.tmp.path().join("projects/alpha").to_string_lossy().into_owned();
    let r = f.post("/api/open").json(&json!({"path": root})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let r = f.post("/api/open").json(&json!({"path": f.tmp.path().to_string_lossy()})).send().await.unwrap();
    assert_eq!(r.status(), 400, "outside every project");
}

fn layout(url: &str) -> Value {
    json!({"v": 4, "head": 60, "cols": [{"w": 1, "mods": [
        {"id": "f1", "type": "feed", "h": 0.5, "opts": {"url": url}},
        {"id": "clock", "type": "clock", "h": 0.5}]}]})
}

#[tokio::test]
async fn layout_routes_need_token() {
    let f = plain().await;
    let c = reqwest::Client::new();
    for p in ["/api/layout", "/api/modules", "/api/feed?id=f1"] {
        assert_eq!(c.get(format!("{}{p}", f.base)).send().await.unwrap().status(), 403, "GET {p}");
    }
    for p in ["/api/layout", "/api/layout/data"] {
        assert_eq!(c.post(format!("{}{p}", f.base)).send().await.unwrap().status(), 403, "POST {p}");
    }
}

#[tokio::test]
async fn layout_round_trip_and_module_data() {
    let f = plain().await;
    let get = || async { f.get("/api/layout").send().await.unwrap().json::<Value>().await.unwrap() };
    assert_eq!(get().await, json!({"layout": null, "sync": true, "widget_sections": ["now", "next", "needs", "agents", "usage"], "rev": 0.0, "waiting": []}));
    let r = f.post("/api/layout").json(&json!({"layout": {"v": 3}})).send().await.unwrap();
    assert_eq!(r.status(), 400);
    let l = layout("https://example.com");
    let r = f.post("/api/layout").json(&json!({"layout": l, "widget_sections": ["usage", "x", "usage"]})).send().await.unwrap();
    let saved: Value = r.json().await.unwrap();
    let v = get().await;
    assert_eq!(saved, json!({"ok": true, "was": 0.0, "rev": v["rev"]}));
    assert_eq!((&v["layout"], &v["widget_sections"]), (&l, &json!(["usage"])));

    let data = |id: &str, d: Value| f.post("/api/layout/data").json(&json!({"id": id, "data": d})).send();
    assert_eq!(data("nope", json!({})).await.unwrap().status(), 400);
    assert_eq!(data("clock", json!([1])).await.unwrap().status(), 400);
    assert_eq!(data("clock", json!({"x": "a".repeat(17_000)})).await.unwrap().status(), 400);
    assert_eq!(data("clock", json!({"n": 1})).await.unwrap().status(), 200);
    let v = get().await;
    assert_eq!(v["layout"]["cols"][0]["mods"][1]["data"], json!({"n": 1}));
    assert_eq!(v["layout"]["cols"][0]["mods"][0], l["cols"][0]["mods"][0]);

    let feed: Value = f.get("/api/feed?id=f1").send().await.unwrap().json().await.unwrap();
    assert_eq!(feed, json!({"ok": false, "error": "url not allowed"}));
    let feed: Value = f.get("/api/feed?id=clock").send().await.unwrap().json().await.unwrap();
    assert_eq!(feed, json!({"ok": false, "error": "no feed url"}));
}

/// A server whose shared layout came from an older HUD that dropped the `weather` tile.
async fn with_a_kept_tile(others: usize) -> Fixture {
    let tile = |id: String, kind: &str| json!({"id": id, "type": kind, "h": 0.5});
    let cols = |n: usize| (0..n).map(|i| tile(format!("c{i}"), "clock")).collect::<Vec<_>>().chunks(8).map(|c| json!({"w": 0.5, "mods": c})).collect::<Vec<_>>();
    let shared = json!({"v": 4, "cols": cols(others)});
    start_cfg(bare(), None, move |_| {
        let mut c = Config::defaults();
        c.ui.layout = Some(shared);
        c.ui.kept_tiles = vec![json!({"col": 0, "at": 0, "tile": tile("w-1".into(), "weather")})];
        c.ui.stamps.insert("layout".into(), hud_core::settings_sync::Stamp { t: 2000.0, by: "PC".into(), keeps: false });
        c
    })
    .await
}

async fn layout_of(f: &Fixture) -> Value {
    f.get("/api/layout").send().await.unwrap().json().await.unwrap()
}

fn saved_ui(f: &Fixture) -> Value {
    let text = std::fs::read_to_string(f.tmp.path().join(".hud-app-dev/config.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()["ui"].clone()
}

#[tokio::test]
async fn saving_the_shown_layout_shares_the_kept_tile_again() {
    let f = with_a_kept_tile(1).await;
    let v = layout_of(&f).await;
    assert_eq!((v["layout"]["cols"][0]["mods"][0]["id"].as_str(), v["rev"].as_f64()), (Some("w-1"), Some(2000.0)));
    let r = f.post("/api/layout").json(&json!({"layout": v["layout"], "base": v["rev"]})).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let ui = saved_ui(&f);
    assert_eq!((&ui["layout"], ui.get("kept_tiles")), (&v["layout"], None));
    assert!(layout_of(&f).await["rev"].as_f64().unwrap() > 2000.0);
}

#[tokio::test]
async fn a_tile_the_user_removes_stays_removed() {
    let f = with_a_kept_tile(1).await;
    let mut l = layout_of(&f).await["layout"].clone();
    l["cols"][0]["mods"].as_array_mut().unwrap().remove(0);
    f.post("/api/layout").json(&json!({"layout": l})).send().await.unwrap();
    assert_eq!(layout_of(&f).await["layout"], l);
}

#[tokio::test]
async fn a_tile_without_room_waits_until_the_user_adds_it() {
    let f = with_a_kept_tile(16).await;
    let v = layout_of(&f).await;
    assert_eq!(v["waiting"], json!([{"id": "w-1", "type": "weather", "h": 0.5}]));
    // Room alone does not bring it back: the open page would not know of it and drop it with its next save.
    let mut l = v["layout"].clone();
    l["cols"][1]["mods"].as_array_mut().unwrap().pop();
    f.post("/api/layout").json(&json!({"layout": l})).send().await.unwrap();
    let after = layout_of(&f).await;
    assert_eq!((&after["layout"], &after["waiting"]), (&l, &v["waiting"]));
    l["cols"][1]["mods"].as_array_mut().unwrap().push(v["waiting"][0].clone());
    f.post("/api/layout").json(&json!({"layout": l})).send().await.unwrap();
    let after = layout_of(&f).await;
    assert_eq!((&after["layout"], &after["waiting"]), (&l, &json!([])));
}

#[tokio::test]
async fn a_kept_tile_saves_its_own_data() {
    let f = with_a_kept_tile(1).await;
    let r = f.post("/api/layout/data").json(&json!({"id": "w-1", "data": {"n": 7}})).send().await.unwrap();
    let v: Value = r.json().await.unwrap();
    assert!(v["was"] == 2000.0 && v["rev"].as_f64() > Some(2000.0), "the other open pages hear of it: {v}");
    assert_eq!(saved_ui(&f)["sync_stamps"]["layout"]["t"], 2000.0, "not a change to the shared layout");
    assert_eq!(layout_of(&f).await["layout"]["cols"][0]["mods"][0]["data"], json!({"n": 7}));
    let r = f.post("/api/layout/data").json(&json!({"id": "w-1", "data": {"x": "a".repeat(17_000)}})).send().await.unwrap();
    assert_eq!(r.status(), 400);
}

#[tokio::test]
async fn a_save_from_an_older_layout_is_refused() {
    let f = with_a_kept_tile(1).await;
    let before = layout_of(&f).await;
    let r = f.post("/api/layout").json(&json!({"layout": layout("http://127.0.0.1:9"), "base": 1999.0})).send().await.unwrap();
    assert_eq!(r.status(), 409);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": false, "error": "changed"}));
    assert_eq!(layout_of(&f).await, before);
}

#[tokio::test]
async fn a_layout_that_is_not_shared_is_guarded_the_same() {
    let f = plain().await;
    f.post("/api/layout").json(&json!({"sync": false})).send().await.unwrap();
    let (one, other) = (layout("http://127.0.0.1:1"), layout("http://127.0.0.1:2"));
    let rev = layout_of(&f).await["rev"].clone();
    let state = || async { f.get("/api/state").send().await.unwrap().json::<Value>().await.unwrap()["settings_rev"].clone() };
    let before = state().await;
    let save = |l: &Value| f.post("/api/layout").json(&json!({"layout": l, "base": rev})).send();
    assert_eq!(save(&one).await.unwrap().status(), 200);
    assert_eq!(save(&other).await.unwrap().status(), 409, "the second page has not seen the first one's change");
    assert_eq!(layout_of(&f).await["layout"], one);
    assert_ne!(state().await, before, "tells the open pages to read again");
}

#[tokio::test]
async fn modules_are_listed_and_served_sandboxed() {
    let f = plain().await;
    let put = |dir: &str, id: &str| {
        let d = f.tmp.path().join(dir).join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("module.json"), json!({"id": id, "name": "N", "entry": "index.html"}).to_string()).unwrap();
        std::fs::write(d.join("index.html"), "<p>m</p>").unwrap();
    };
    let custom = ".hud-app-dev/modules";
    put("ui/modules", "clock");
    put("ui/modules", "brain");
    std::fs::write(f.tmp.path().join("ui/modules/brain/module.json"), r#"{"id": "brain", "name": "N", "kind": "page", "entry": "module.js"}"#).unwrap();
    put(custom, "clock");
    put(custom, "mine");
    put(custom, "brain");
    let v: Value = f.get("/api/modules").send().await.unwrap().json().await.unwrap();
    let urls: Vec<&str> = v["modules"].as_array().unwrap().iter().map(|m| m["url"].as_str().unwrap()).collect();
    assert_eq!(urls, ["/modules/brain/module.js", "/modules/clock/index.html", "/modules/custom/mine/index.html"]);

    for p in ["/modules/clock/index.html", "/modules/custom/mine/index.html", "/vendor/..%2fmodules/clock/index.html"] {
        let r = f.get(p).send().await.unwrap();
        assert_eq!(r.status(), 200, "{p}");
        let csp = r.headers()["content-security-policy"].to_str().unwrap();
        assert!(csp.starts_with("sandbox allow-scripts; default-src 'none';"), "{p}: {csp}");
    }
    let r = f.get("/dashboard.html").send().await.unwrap();
    assert!(r.headers()["content-security-policy"].to_str().unwrap().starts_with("default-src 'self';"));
    assert_eq!(f.raw_status("/modules/custom/mine/..%2fclock%2findex.html").await, 404);
    assert_eq!(f.raw_status("/modules/custom/..%2f..%2fsecret.txt").await, 404);
}

/// What Codex sends its hook, with the name that the hook program adds.
fn from_codex(tool: &str, input: Value) -> Value {
    json!({"hud_agent": "codex", "hook_event_name": "PermissionRequest", "tool_name": tool, "tool_input": input, "cwd": "/w/site", "session_id": "s",
        "permission_suggestions": [{"type": "addRules", "behavior": "allow", "destination": "session", "rules": [{"toolName": "Bash"}]}]})
}

#[tokio::test]
async fn a_request_of_codex_gets_a_plain_answer_only() {
    let f = plain().await;
    let r = f.post("/api/permission").json(&from_codex("Bash", json!({"command": "touch /x", "description": "Why"}))).send().await.unwrap();
    let id = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let state: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    let p = &state["permissions"][0];
    assert_eq!((&p["agent"], &p["agent_name"], &p["card"]["title"]), (&json!("codex"), &json!("Codex"), &json!("Run a command")));
    assert_eq!(p["card"]["always"], json!([]), "it takes no new rules");
    let decide = |body: Value| f.post(&format!("/api/permission/{id}/decide")).json(&body).send();
    assert_eq!(decide(json!({"decision": "allow", "always": 0})).await.unwrap().status(), 409);
    assert_eq!(decide(json!({"decision": "allow"})).await.unwrap().status(), 200);
    let w: Value = f.get(&format!("/api/permission/{id}/wait?timeout=1")).send().await.unwrap().json().await.unwrap();
    assert_eq!(w, json!({"decision": "allow"}));
}

#[tokio::test]
async fn claude_code_is_claude_code_whether_it_says_so_or_not() {
    let f = plain().await;
    let ask = json!({"hud_agent": "claude", "hud_agent_name": "Codex", "hook_event_name": "PermissionRequest", "tool_name": "ExitPlanMode", "tool_input": {"plan": "Do it"}});
    let r = f.post("/api/permission").json(&ask).send().await.unwrap();
    let id = r.json::<Value>().await.unwrap()["id"].as_str().unwrap().to_string();
    let state: Value = f.get("/api/state").send().await.unwrap().json().await.unwrap();
    assert_eq!((&state["permissions"][0]["agent"], &state["permissions"][0]["agent_name"]), (&json!("claude"), &json!("Claude")));
    f.post(&format!("/api/permission/{id}/decide")).json(&json!({"decision": "allow"})).send().await.unwrap();
    let w: Value = f.get(&format!("/api/permission/{id}/wait?timeout=1")).send().await.unwrap().json().await.unwrap();
    assert_eq!(w["updated_input"], json!({"plan": "Do it"}), "a plain yes does not approve a plan");
}

#[tokio::test]
async fn what_the_hud_cannot_answer_stays_with_the_agent() {
    let mut cfg = Config::defaults();
    let ask = |f: &Fixture, body: Value| f.post("/api/permission").json(&body).send();
    let f = plain().await;
    let codex = || from_codex("Bash", json!({"command": "ls"}));
    let with = |k: &str, v: Value| {
        let mut b = codex();
        b[k] = v;
        b
    };
    for (body, why) in [
        (with("hud_agent", json!("antigravity")), "no hook of its kind asks"),
        (with("hud_agent", json!("somebody")), "unknown"),
        (with("hud_agent", json!(7)), "no name"),
        (with("hook_event_name", json!("PreToolUse")), "it runs before every tool, asked or not"),
        (with("tool_name", json!("AskUserQuestion")), "a yes answers no question"),
        (with("tool_name", Value::Null), "nothing to show"),
    ] {
        assert_eq!(ask(&f, body).await.unwrap().status(), 409, "{why}");
    }
    assert_eq!(ask(&f, codex()).await.unwrap().status(), 200);
    cfg.set_agent("codex", false);
    let f = start_cfg(bare(), None, |_| cfg).await;
    assert_eq!(ask(&f, codex()).await.unwrap().status(), 409, "switched off");
    assert_eq!(ask(&f, json!({"tool_name": "Bash", "tool_input": {"command": "ls"}})).await.unwrap().status(), 200, "Claude Code's hook says no name");
}

/// Two boxes ticked quickly, or two pages: each edit reads the file and writes all of it.
#[tokio::test]
async fn edits_of_one_status_file_at_the_same_time_all_count() {
    let f = with_projects().await;
    std::fs::create_dir_all(status_file(&f).parent().unwrap()).unwrap();
    for _ in 0..20 {
        std::fs::write(status_file(&f), "---\nstage: building\nnext: do\n---\n- [ ] one\n- [ ] two\n").unwrap();
        let edit = |body: Value| f.post("/api/projects/status").json(&body).send();
        let toggle = |i: usize, text: &str| json!({"name": "alpha", "toggle": {"index": i, "text": text, "done": false}});
        let (a, b, c) = tokio::join!(edit(toggle(0, "one")), edit(toggle(1, "two")), edit(json!({"name": "alpha", "next": "new"})));
        assert_eq!([a, b, c].map(|r| r.unwrap().status().as_u16()), [200; 3]);
        let t = std::fs::read_to_string(status_file(&f)).unwrap();
        assert!(t.contains("[x] one") && t.contains("[x] two") && t.contains("next: new"), "{t}");
    }
}

/// Reading a pipe waits for somebody to write to it, and all other edits would wait behind it.
#[cfg(unix)]
#[tokio::test]
async fn a_status_file_that_is_no_file_is_refused_at_once() {
    let f = with_projects().await;
    std::fs::create_dir_all(status_file(&f).parent().unwrap()).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(status_file(&f)).status().unwrap().success());
    let edit = f.post("/api/projects/status").json(&json!({"name": "alpha", "next": "x"})).send();
    let r = tokio::time::timeout(std::time::Duration::from_secs(3), edit).await;
    // lets a reader that waits go, or this test would never end
    let _ = std::fs::OpenOptions::new().write(true).custom_flags(NONBLOCK).open(status_file(&f));
    assert_eq!(r.expect("answers at once").unwrap().status(), 400);
}
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(target_os = "linux")]
const NONBLOCK: i32 = 0o4000;
#[cfg(all(unix, not(target_os = "linux")))]
const NONBLOCK: i32 = 4;
