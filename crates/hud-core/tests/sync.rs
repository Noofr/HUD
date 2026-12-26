use hud_core::api::{new_token, router, AppState, Peers};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths, Peer, SyncCfg, Ui};
use hud_core::features::media::{Media, Player};
use hud_core::features::{all, Parts};
use hud_core::settings_sync::{stamp_local, SettingsStore};
use hud_core::sync::{allowed_source, allowed_source_with, extra_cidrs, peer_router, PeerSync};
use hud_core::tracker::Tracker;
use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const KEY: &str = "shared-secret";


fn cfg(machine: &str, key: &str, peer: Option<(&str, u16)>) -> SyncCfg {
    SyncCfg {
        machine: machine.into(),
        key: key.into(),
        peers: peer
            .map(|(n, p)| Peer { name: Some(n.into()), host: Some("127.0.0.1".into()), port: Some(p), ssh: None, extra: Map::new() })
            .into_iter()
            .collect(),
        listen: None,
        dev_peer: false,
        extra: Map::new(),
    }
}

/// A port held for the whole test, so no other test can take it. Until `open` (via
/// `serve_peer`) a gate task accepts and drops every connection, so the peer reads as down
/// ("connect"); `open` hands the same bound listener to the server.
struct Port {
    port: u16,
    open: tokio::sync::oneshot::Sender<()>,
    gate: tokio::task::JoinHandle<tokio::net::TcpListener>,
}

async fn reserve() -> Port {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (open, mut opened) = tokio::sync::oneshot::channel::<()>();
    let gate = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut opened => return l,
                r = l.accept() => drop(r),
            }
        }
    });
    Port { port, open, gate }
}

impl Port {
    async fn listener(self) -> tokio::net::TcpListener {
        self.open.send(()).unwrap();
        self.gate.await.unwrap()
    }
}

struct Inst {
    sync: Arc<PeerSync>,
    broker: Arc<Broker>,
    api: String,
    token: String,
    config: Arc<RwLock<Config>>,
    config_path: PathBuf,
    peer_app: axum::Router,
    _tmp: tempfile::TempDir,
}

fn session(id: &str) -> Value {
    json!({"id": id, "last_ts": 1000.0, "agents": []})
}

/// One HUD: local API on a free port, peer server on `peer_port`, polling `peer` (name, port).
async fn instance(name: &str, key: &str, peer: Option<(&str, u16)>, peer_port: Port) -> Inst {
    let i = unserved_instance(name, key, peer).await;
    i.serve_peer(peer_port).await;
    i
}

/// Like `instance`, but the peer server is not started until `serve_peer`. The config (with its
/// settings store) lives in a tempdir.
async fn unserved_instance(name: &str, key: &str, peer: Option<(&str, u16)>) -> Inst {
    unserved_with(name, key, peer, None).await
}

/// `unserved_instance` with `player` behind both the local API and the peer server.
async fn unserved_with(name: &str, key: &str, peer: Option<(&str, u16)>, player: Option<Arc<Media>>) -> Inst {
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::dev(tmp.path());
    let mut c = Config::defaults();
    c.sync = cfg(name, key, peer);
    c.save(&paths.config).unwrap();
    let config = Arc::new(RwLock::new(c));
    let store = Arc::new(SettingsStore::new(config.clone(), paths.config.clone()));
    let broker = Arc::new(Broker::new());
    let sync = Arc::new(PeerSync::new(&cfg(name, key, peer)).with_settings(store));
    let token = new_token();
    let config_path = paths.config.clone();
    let state = Arc::new(AppState {
        tracker: std::sync::Mutex::new(Tracker::new(tmp.path().join("t"), None)),
        broker: broker.clone(),
        agents: Default::default(),
        config: config.clone(),
        peers: Some(sync.clone()),
        features: all(Parts { player: player.clone(), ..Default::default() }),
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: token.clone(),
        paths,
        ui_dir: tmp.path().join("ui"),
        clock: Arc::new(|| 1000.0),
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let app = router(state);
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let b2 = broker.clone();
    let id = format!("{name}-1");
    let local: Arc<dyn Fn() -> Value + Send + Sync> =
        Arc::new(move || json!({"now": 1000.0, "sessions": [session(&id)], "usage": {}, "permissions": b2.pending()}));
    let hist: Arc<dyn Fn() -> Vec<Value> + Send + Sync> = Arc::new(|| vec![json!({"id": "h1", "last_ts": 5.0, "cwd": "/srv/h1"})]);
    let peer_app = peer_router(sync.clone(), local, hist, broker.clone(), player);
    Inst { sync, broker, api, token, config, config_path, peer_app, _tmp: tmp }
}

impl Inst {
    async fn serve_peer(&self, port: Port) {
        let l = port.listener().await;
        let app = self.peer_app.clone();
        tokio::spawn(async move { axum::serve(l, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap() });
    }

    /// A local settings change, stamped at `now` and saved (what `save_settings` does).
    fn change(&self, now: f64, f: impl FnOnce(&mut Ui)) {
        let mut c = self.config.write().unwrap();
        let before = c.ui.clone();
        f(&mut c.ui);
        stamp_local(&mut c, &before, now);
        c.save(&self.config_path).unwrap();
    }

    fn ui(&self) -> Ui {
        self.config.read().unwrap().ui.clone()
    }

    fn mtime(&self) -> std::time::SystemTime {
        std::fs::metadata(&self.config_path).unwrap().modified().unwrap()
    }

    async fn state(&self) -> Value {
        client().get(format!("{}/api/state", self.api)).header("X-HUD-Token", &self.token).send().await.unwrap().json().await.unwrap()
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[test]
fn extra_cidrs_widen_the_allowed_sources() {
    let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
    let mut c = cfg("peer-a", "k", None);
    assert!(!allowed_source_with(ip("192.168.1.5"), &extra_cidrs(&c).0));
    c.extra.insert("allowed_cidrs".into(), json!(["192.168.1.0/24", "fd00::/8"]));
    let (extra, bad) = extra_cidrs(&c);
    assert!(bad.is_empty());
    for ok in ["192.168.1.5", "::ffff:192.168.1.5", "fd12::1", "127.0.0.1"] {
        assert!(allowed_source_with(ip(ok), &extra), "{ok}");
    }
    for no in ["192.168.2.5", "8.8.8.8", "fe80::1"] {
        assert!(!allowed_source_with(ip(no), &extra), "{no}");
    }
    let refused = json!(["0.0.0.0/0", "::/0", "192.168.1.0/2", "10.0.0.0/33", "10.0.0.1", "10.0.0.0/+8", "x/8", 7]);
    c.extra.insert("allowed_cidrs".into(), refused);
    let (extra, bad) = extra_cidrs(&c);
    assert!(extra.is_empty());
    assert_eq!(bad.len(), 8);
}

#[test]
fn allowed_sources() {
    for ok in ["127.0.0.1", "::1", "100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::5", "::ffff:100.100.1.1"] {
        assert!(allowed_source(ok.parse().unwrap()), "{ok}");
    }
    for no in ["192.168.1.5", "100.128.0.1", "100.63.255.255", "8.8.8.8", "fe80::1", "::ffff:8.8.8.8"] {
        assert!(!allowed_source(no.parse().unwrap()), "{no}");
    }
}

/// A computer that falls asleep never hears that the other one closed a kept connection: it would hold it for good.
#[tokio::test]
async fn a_connection_ends_with_its_answer() {
    use tokio::io::AsyncReadExt;
    let p = reserve().await;
    let port = p.port;
    let _i = instance("Mac", KEY, None, p).await;
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    c.write_all(format!("GET /peer/state HTTP/1.1\r\nHost: mac\r\nX-HUD-Peer: {KEY}\r\n\r\n").as_bytes()).await.unwrap();
    let mut said = String::new();
    tokio::time::timeout(Duration::from_secs(2), c.read_to_string(&mut said)).await.expect("kept open").unwrap();
    assert!(said.starts_with("HTTP/1.1 200"), "{said}");
}

#[tokio::test]
async fn wrong_key_rejected() {
    let p = reserve().await;
    let port = p.port;
    let _i = instance("Mac", KEY, None, p).await;
    let url = format!("http://127.0.0.1:{port}/peer/state");
    let c = client();
    assert_eq!(c.get(&url).header("X-HUD-Peer", "wrong").send().await.unwrap().status(), 403);
    assert_eq!(c.get(&url).send().await.unwrap().status(), 403);
    assert_eq!(c.get(&url).header("X-HUD-Peer", KEY).send().await.unwrap().status(), 200);
    assert_eq!(c.post(format!("http://127.0.0.1:{port}/peer/permission/x/decide")).send().await.unwrap().status(), 403);

    let p2 = reserve().await;
    let port2 = p2.port;
    let _e = instance("Mac", "", None, p2).await;
    let url = format!("http://127.0.0.1:{port2}/peer/state");
    assert_eq!(c.get(&url).header("X-HUD-Peer", "").send().await.unwrap().status(), 403);
    assert_eq!(c.get(&url).send().await.unwrap().status(), 403);
}

async fn pair() -> (Inst, Inst) {
    let (pa, pb) = (reserve().await, reserve().await);
    let (na, nb) = (pa.port, pb.port);
    let a = instance("PC", KEY, Some(("Mac", nb)), pa).await;
    let b = instance("Mac", KEY, Some(("PC", na)), pb).await;
    (a, b)
}

#[tokio::test]
async fn two_rust_peers_see_each_other() {
    let (a, _b) = pair().await;
    a.sync.poll_once().await;
    let st = a.state().await;
    let machines: Vec<(String, String)> = st["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["id"].as_str().unwrap().into(), s["machine"].as_str().unwrap().into()))
        .collect();
    assert!(machines.contains(&("Mac-1".into(), "Mac".into())), "{machines:?}");
    assert_eq!(st["peers"], json!([{"name": "Mac", "online": true, "error": null}]));
    let h = a.sync.histories().await;
    assert_eq!(h["Mac"][0]["id"], "h1");
    assert_eq!(a.sync.session("Mac", None, "h1").await, Some((None, "/srv/h1".into())), "an older HUD does not name the agent");
    assert!(a.sync.session("Mac", Some("claude"), "h1").await.is_some(), "it is Claude Code");
    assert_eq!(a.sync.session("Mac", Some("codex"), "h1").await, None);
    assert_eq!(a.sync.session("Mac", None, "nope").await, None);
    assert_eq!(a.sync.session("ghost", None, "h1").await, None);
}

#[tokio::test]
async fn peer_permission_remote_allow_reaches_origin() {
    let (a, b) = pair().await;
    let rid = b.broker.add(json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "/x"}));
    a.sync.poll_once().await;
    let st = a.state().await;
    assert_eq!(st["permissions"][0]["machine"], "Mac");
    assert_eq!(st["permissions"][0]["id"], rid.as_str());
    let r = client()
        .post(format!("{}/api/permission/{rid}/decide", a.api))
        .header("X-HUD-Token", &a.token)
        .json(&json!({"decision": "allow", "machine": "Mac"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(b.broker.wait(&rid, Duration::from_secs(1)).await.as_deref(), Some("allow"));
    assert!(!a.sync.remote_decide("Mac", "nope", "allow", None, None, None).await);
    assert!(!a.sync.remote_decide("Nobody", &rid, "allow", None, None, None).await);
}

#[tokio::test]
async fn peer_answers_and_cancel_reach_origin() {
    let (a, b) = pair().await;
    let ask = json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [
        {"question": "Pick?", "header": "P", "options": [{"label": "One"}, {"label": "Two"}]}]}});
    let rid = b.broker.add(ask.clone());
    let decide = |body: Value| client().post(format!("{}/api/permission/{rid}/decide", a.api)).header("X-HUD-Token", &a.token).json(&body).send();
    assert_eq!(decide(json!({"decision": "allow", "machine": "Mac"})).await.unwrap().status(), 409);
    assert_eq!(decide(json!({"decision": "allow", "answers": [[0]], "machine": "Mac"})).await.unwrap().status(), 200);
    let o = b.broker.wait_outcome(&rid, Duration::from_secs(1)).await.unwrap();
    assert_eq!(o.updated_input.unwrap()["answers"], json!({"Pick?": "One"}));

    let rid = b.broker.add(ask);
    let r: Value = client()
        .post(format!("{}/api/permission/{rid}/cancel", a.api))
        .header("X-HUD-Token", &a.token)
        .json(&json!({"machine": "Mac"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r, json!({"ok": true}));
    assert!(b.broker.pending().is_empty());
    assert!(!a.sync.remote_cancel("Mac", &rid).await, "already gone");
}

#[tokio::test]
async fn offline_peer_marked_offline() {
    let closed = reserve().await;
    let s = PeerSync::new(&cfg("PC", KEY, Some(("Mac", closed.port))));
    s.poll_once().await;
    let v = &s.views()[0];
    assert!(!v.online && v.state.is_none());
    assert_eq!(v.error.as_deref(), Some("connect"));
}

#[tokio::test]
async fn slow_peer_does_not_block_state() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = vec![];
        while let Ok((s, _)) = l.accept().await {
            held.push(s); // accept, never answer
        }
    });
    let a = instance("PC", KEY, Some(("Mac", port)), reserve().await).await;
    let s2 = a.sync.clone();
    let poll = tokio::spawn(async move { s2.poll_once().await });
    tokio::time::sleep(Duration::from_millis(200)).await; // until the peer is being asked
    let st = a.state().await;
    assert!(!poll.is_finished(), "the state waited for the silent peer");
    assert_eq!(st["peers"][0]["online"], false);
    poll.await.unwrap();
    assert_eq!(a.sync.views()[0].error.as_deref(), Some("timeout"));
}

/// Peers are asked at the same time: ones that never answer must not make a healthy one look offline.
#[tokio::test]
async fn silent_peers_do_not_delay_a_healthy_one() {
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent_port = silent.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = vec![];
        while let Ok((s, _)) = silent.accept().await {
            held.push(s);
        }
    });
    let port = reserve().await;
    let healthy = port.port;
    let _b = instance("Mac", KEY, None, port).await;
    let mut c = cfg("PC", KEY, Some(("Mac", healthy)));
    for n in ["a", "b", "c"] {
        c.peers.insert(0, cfg("PC", KEY, Some((n, silent_port))).peers.remove(0));
    }
    let s = PeerSync::new(&c);
    let t = Instant::now();
    s.poll_once().await;
    assert!(t.elapsed() < Duration::from_secs(8), "one timeout of 3 s, not three: {:?}", t.elapsed());
    let online: Vec<bool> = s.views().iter().map(|v| v.online).collect();
    assert_eq!(online, [false, false, false, true]);
}

#[tokio::test]
async fn stale_after_8s() {
    let reserved = reserve().await;
    let port = reserved.port;
    let _b = instance("Mac", KEY, None, reserved).await;
    let now = Arc::new(AtomicU64::new(1_000_000));
    let n2 = now.clone();
    let s = PeerSync::with_clock(&cfg("PC", KEY, Some(("Mac", port))), Arc::new(move || n2.load(Ordering::SeqCst) as f64 / 1000.0));
    s.poll_once().await;
    assert!(s.views()[0].online);
    now.fetch_add(7_900, Ordering::SeqCst);
    assert!(s.views()[0].online);
    now.fetch_add(200, Ordering::SeqCst);
    let v = &s.views()[0];
    assert!(!v.online && v.state.is_none());
}

/// A peer whose one session is running; its state and history answer anyone.
async fn busy_peer() -> u16 {
    use axum::routing::get;
    let app = axum::Router::new()
        .route("/peer/state", get(|| async { json!({"now": 1.0, "sessions": []}).to_string() }))
        .route("/peer/history", get(|| async { json!({"sessions": [{"id": "h1", "live": true}]}).to_string() }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    port
}

#[tokio::test]
async fn nothing_runs_on_a_computer_that_is_away() {
    let port = busy_peer().await;
    let now = Arc::new(AtomicU64::new(1000));
    let n2 = now.clone();
    let s = PeerSync::with_clock(&cfg("PC", KEY, Some(("Mac", port))), Arc::new(move || n2.load(Ordering::SeqCst) as f64));
    s.poll_once().await;
    assert_eq!(s.histories().await["Mac"][0]["live"], true);
    now.fetch_add(60, Ordering::SeqCst);
    assert_eq!(s.histories().await["Mac"][0]["live"], false);
}

#[tokio::test]
async fn a_clock_set_back_does_not_freeze_the_other_computer() {
    let port = busy_peer().await;
    let now = Arc::new(AtomicU64::new(10_000));
    let n2 = now.clone();
    let s = PeerSync::with_clock(&cfg("PC", KEY, Some(("Mac", port))), Arc::new(move || n2.load(Ordering::SeqCst) as f64));
    s.poll_once().await;
    assert_eq!(s.histories().await["Mac"][0]["live"], true);
    now.store(1000, Ordering::SeqCst);
    assert!(!s.views()[0].online, "an answer from the future says nothing about now");
    assert_eq!(s.histories().await["Mac"][0]["live"], false);
}

#[tokio::test]
async fn settings_follow_the_newest_writer() {
    let (pc, mac) = pair().await;
    mac.change(1000.0, |ui| ui.dash_opacity = 0.2);
    mac.sync.poll_once().await;
    pc.sync.poll_once().await;
    assert_eq!(pc.ui().dash_opacity, 0.2);
    assert_eq!(Config::load(&pc.config_path).config.ui.dash_opacity, 0.2);
    let rev = mac.state().await["settings_rev"].clone();
    assert_eq!(rev, json!(1000.0));
    assert_eq!(pc.state().await["settings_rev"], rev);
}

#[tokio::test]
async fn converged_peers_stay_quiet() {
    let (pc, mac) = pair().await;
    mac.change(1000.0, |ui| ui.dash_opacity = 0.2);
    for _ in 0..2 {
        mac.sync.poll_once().await;
        pc.sync.poll_once().await;
    }
    assert_eq!(pc.ui().dash_opacity, 0.2);
    let (m_pc, m_mac) = (pc.mtime(), mac.mtime());
    let (r_pc, r_mac) = (pc.state().await["settings_rev"].clone(), mac.state().await["settings_rev"].clone());
    for _ in 0..3 {
        mac.sync.poll_once().await;
        pc.sync.poll_once().await;
    }
    assert_eq!((pc.mtime(), mac.mtime()), (m_pc, m_mac));
    assert_eq!(pc.state().await["settings_rev"], r_pc);
    assert_eq!(mac.state().await["settings_rev"], r_mac);
}

/// The link is down (the Mac's peer server is not answering) while the Mac changes a setting;
/// the PC's failed poll changes nothing, and its first good poll catches up.
#[tokio::test]
async fn offline_peer_catches_up() {
    let mac_port = reserve().await;
    let mac = unserved_instance("Mac", KEY, None).await;
    let pc = instance("PC", KEY, Some(("Mac", mac_port.port)), reserve().await).await;
    mac.change(1000.0, |ui| ui.buddies = false);
    pc.sync.poll_once().await;
    assert_eq!(pc.sync.views()[0].error.as_deref(), Some("connect"));
    assert!(pc.ui().buddies);
    mac.serve_peer(mac_port).await;
    pc.sync.poll_once().await;
    assert!(!pc.ui().buddies);
}

#[tokio::test]
async fn peer_settings_needs_the_key() {
    let reserved = reserve().await;
    let port = reserved.port;
    let _i = instance("Mac", KEY, None, reserved).await;
    let url = format!("http://127.0.0.1:{port}/peer/settings");
    assert_eq!(client().get(&url).send().await.unwrap().status(), 403);
    let r = client().get(&url).header("X-HUD-Peer", KEY).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"settings": {}}));
}

// ---- peer media ----

struct FakeMedia {
    open: bool,
    presses: std::sync::Mutex<Vec<String>>,
}

impl FakeMedia {
    fn new(open: bool) -> Arc<FakeMedia> {
        Arc::new(FakeMedia { open, presses: std::sync::Mutex::new(Vec::new()) })
    }
    fn presses(&self) -> Vec<String> {
        self.presses.lock().unwrap().clone()
    }
}

impl Player for FakeMedia {
    fn state(&self) -> Value {
        json!({"ok": true, "open": self.open, "title": "T", "artist": "A", "playing": self.open})
    }
    fn art(&self) -> Option<(String, Vec<u8>)> {
        Some(("image/png".into(), vec![1, 2, 3]))
    }
    fn press(&self, what: &str) -> Value {
        self.presses.lock().unwrap().push(what.into());
        json!({"ok": self.open})
    }
}

fn plays(player: &Arc<FakeMedia>) -> Option<Arc<Media>> {
    Some(Arc::new(Media::with_timing(player.clone(), Duration::ZERO, Duration::ZERO)))
}

/// PC and Mac, each with its own fake player; the Mac polls nothing yet but knows the PC.
async fn media_pair(pc_open: bool) -> (Inst, Arc<FakeMedia>, Inst, Arc<FakeMedia>, u16) {
    let (pr, mr) = (reserve().await, reserve().await);
    let (pp, mp) = (pr.port, mr.port);
    let (pcm, macm) = (FakeMedia::new(pc_open), FakeMedia::new(true));
    let pc = unserved_with("PC", KEY, Some(("Mac", mp)), plays(&pcm)).await;
    pc.serve_peer(pr).await;
    let mac = unserved_with("Mac", KEY, Some(("PC", pp)), plays(&macm)).await;
    mac.serve_peer(mr).await;
    (pc, pcm, mac, macm, pp)
}

impl Inst {
    async fn get(&self, path: &str) -> reqwest::Response {
        client().get(format!("{}{path}", self.api)).header("X-HUD-Token", &self.token).send().await.unwrap()
    }
    async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        client().post(format!("{}{path}", self.api)).header("X-HUD-Token", &self.token).json(&body).send().await.unwrap()
    }
}

#[tokio::test]
async fn media_from_peer_is_proxied() {
    let (_pc, _pcm, mac, _macm, _) = media_pair(true).await;
    let r = mac.get("/api/media?from=PC").await;
    assert_eq!(r.status(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["title"], "T");
    assert_eq!(v["machine"], "PC");
    let v: Value = mac.get("/api/media").await.json().await.unwrap();
    assert_eq!(v["machine"], "Mac");
    let v: Value = mac.get("/api/media?from=Mac").await.json().await.unwrap();
    assert_eq!(v["machine"], "Mac");
}

#[tokio::test]
async fn peer_art_is_proxied() {
    let (_pc, _pcm, mac, _macm, _) = media_pair(true).await;
    let r = client().get(format!("{}/api/media/art?from=PC&t={}", mac.api, mac.token)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/png");
    assert_eq!(r.bytes().await.unwrap().to_vec(), vec![1u8, 2, 3]);
}

#[tokio::test]
async fn peer_press_reaches_the_peer_player() {
    let (_pc, pcm, mac, macm, _) = media_pair(true).await;
    let r = mac.post("/api/media/next", json!({"machine": "PC"})).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["ok"], true);
    assert_eq!(pcm.presses(), vec!["next".to_string()]);
    assert!(macm.presses().is_empty());
}

#[tokio::test]
async fn peer_press_rejects_unknown_actions() {
    let (_pc, pcm, mac, _macm, pp) = media_pair(true).await;
    assert_eq!(mac.post("/api/media/eject", json!({"machine": "PC"})).await.status(), 404);
    assert!(pcm.presses().is_empty());
    let r = client().post(format!("http://127.0.0.1:{pp}/peer/media/eject")).header("X-HUD-Peer", KEY).send().await.unwrap();
    assert_eq!(r.status(), 404);
    assert!(pcm.presses().is_empty());
}

#[tokio::test]
async fn peer_press_with_player_closed_launches_nothing() {
    let (_pc, pcm, mac, macm, _) = media_pair(false).await;
    let r = mac.post("/api/media/toggle", json!({"machine": "PC"})).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Value>().await.unwrap()["ok"], false);
    assert_eq!(pcm.presses(), vec!["toggle".to_string()]);
    assert!(macm.presses().is_empty());
}

#[tokio::test]
async fn media_from_offline_peer_is_502() {
    let (_pc, _pcm, mac, _macm, _) = media_pair(true).await;
    let r = mac.get("/api/media?from=Nobody").await;
    assert_eq!(r.status(), 502);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"error": "peer"}));
    let r = mac.post("/api/media/next", json!({"machine": "Nobody"})).await;
    assert_eq!(r.status(), 502);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": false, "error": "peer"}));

    let closed = reserve().await;
    let lone = unserved_with("Mac", KEY, Some(("PC", closed.port)), plays(&FakeMedia::new(true))).await;
    let t = Instant::now();
    let r = lone.get("/api/media?from=PC").await;
    assert_eq!(r.status(), 502);
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed()); // an answer, not a wait without end
    let art = client().get(format!("{}/api/media/art?from=PC&t={}", lone.api, lone.token)).send().await.unwrap();
    assert_eq!(art.status(), 404);
}

#[tokio::test]
async fn peer_media_needs_the_key() {
    let (_pc, pcm, _mac, _macm, pp) = media_pair(true).await;
    let c = client();
    assert_eq!(c.get(format!("http://127.0.0.1:{pp}/peer/media")).send().await.unwrap().status(), 403);
    assert_eq!(c.get(format!("http://127.0.0.1:{pp}/peer/media/art")).send().await.unwrap().status(), 403);
    assert_eq!(c.post(format!("http://127.0.0.1:{pp}/peer/media/next")).send().await.unwrap().status(), 403);
    assert!(pcm.presses().is_empty());
    let r = c.get(format!("http://127.0.0.1:{pp}/peer/media")).header("X-HUD-Peer", KEY).send().await.unwrap();
    assert_eq!(r.status(), 200);
}

/// A peer whose `/peer/media/art` answers `ctype` with `body` (no key check: it is the fake).
async fn art_peer(ctype: &'static str, body: Vec<u8>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let app = axum::Router::new().fallback(move || {
        let body = body.clone();
        async move { ([(axum::http::header::CONTENT_TYPE, ctype)], body) }
    });
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    port
}

async fn art_via(port: u16) -> reqwest::Response {
    let mac = unserved_with("Mac", KEY, Some(("PC", port)), plays(&FakeMedia::new(true))).await;
    client().get(format!("{}/api/media/art?from=PC&t={}", mac.api, mac.token)).send().await.unwrap()
}

#[tokio::test]
async fn peer_art_accepts_only_raster_covers() {
    let r = art_via(art_peer("image/jpeg", vec![9, 9]).await).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    assert_eq!(r.bytes().await.unwrap().to_vec(), vec![9u8, 9]);
    for (ctype, body) in [("text/html", b"<script>".to_vec()), ("image/svg+xml", b"<svg/>".to_vec())] {
        let r = art_via(art_peer(ctype, body).await).await;
        assert_eq!(r.status(), 404, "{ctype}");
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    }
}

#[tokio::test]
async fn peer_art_over_5mb_is_refused() {
    let r = art_via(art_peer("image/png", vec![0; 5 * 1024 * 1024 + 1]).await).await;
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn silent_peer_media_is_502_in_time() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((sock, _)) = l.accept().await {
            held.push(sock);
        }
    });
    let mac = unserved_with("Mac", KEY, Some(("PC", port)), plays(&FakeMedia::new(true))).await;
    let t = Instant::now();
    assert_eq!(mac.get("/api/media?from=PC").await.status(), 502);
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed()); // an answer, not a wait without end
}

// ---- removing a computer ----

/// `pc` also knows the computer `name`, which it never asks.
fn also_knows(pc: &Inst, name: &str) {
    let mut c = pc.config.write().unwrap();
    c.sync.peers.push(Peer { name: Some(name.into()), host: Some("100.64.0.3".into()), port: Some(1), ssh: None, extra: Map::new() });
    c.save(&pc.config_path).unwrap();
}

async fn remove(pc: &Inst, name: &str) {
    let r = client().post(format!("{}/api/setup/pair", pc.api)).header("X-HUD-Token", &pc.token);
    assert_eq!(r.json(&json!({"forget": name})).send().await.unwrap().status(), 200);
}

/// Without a restart: it is not served, and not asked either.
#[tokio::test]
async fn the_last_computer_removed_gets_and_gives_nothing_more() {
    let (pc, mac) = pair().await;
    pc.sync.poll_once().await;
    mac.sync.poll_once().await;
    assert!(pc.sync.views()[0].online && mac.sync.views()[0].error.is_none());

    remove(&pc, "Mac").await;
    mac.sync.poll_once().await;
    assert_eq!(mac.sync.views()[0].error.as_deref(), Some("status 403"));
    assert!(mac.sync.media("PC").await.is_none() && !mac.sync.remote_cancel("PC", "1").await);
    pc.sync.poll_once().await;
    assert!(pc.sync.views().is_empty() && pc.sync.histories().await.is_empty());
    assert!(!pc.sync.remote_decide("Mac", "1", "allow", None, None, None).await);
    let look: Value = client().get(format!("{}/api/setup", pc.api)).header("X-HUD-Token", &pc.token).send().await.unwrap().json().await.unwrap();
    assert_eq!(look["restart"], true, "also when the same computer is paired again before the restart");
}

/// All computers share one key: the window says so.
#[tokio::test]
async fn one_of_several_removed_still_knows_the_key() {
    let (pc, mac) = pair().await;
    also_knows(&pc, "Tab");
    remove(&pc, "Mac").await;
    mac.sync.poll_once().await;
    assert!(mac.sync.views()[0].online);
}

/// The key goes to the computers that were paired, not to where one of them points.
#[tokio::test]
async fn the_key_does_not_follow_a_redirect() {
    let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let to = other.local_addr().unwrap();
    let peer = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = peer.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = peer.accept().await {
            let mut lines = BufReader::new(&mut c).lines();
            while lines.next_line().await.is_ok_and(|l| l.is_some_and(|l| !l.is_empty())) {}
            let _ = c.write_all(format!("HTTP/1.1 307 x\r\nLocation: http://{to}/peer/state\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
        }
    });
    let sync = PeerSync::new(&cfg("pc", KEY, Some(("mac", port))));
    let asked = tokio::spawn(async move { other.accept().await.is_ok() });
    sync.poll_once().await;
    assert!(!asked.is_finished(), "the other place was asked");
    assert_eq!(sync.views()[0].error.as_deref(), Some("status 307"));
}

/// A peer that answers each path with what `say` gives, `None` for an error.
async fn peer_that(say: impl Fn(&str) -> Option<String> + Clone + Send + Sync + 'static) -> u16 {
    let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
        let said = say(uri.path());
        async move { said.ok_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR) }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    port
}

fn clock_of(now: &Arc<AtomicU64>) -> Arc<dyn Fn() -> f64 + Send + Sync> {
    let now = now.clone();
    Arc::new(move || now.load(Ordering::SeqCst) as f64)
}

/// The Projects tile continues the newest session, on whichever computer that is.
#[tokio::test]
async fn times_from_a_computer_with_another_clock_are_put_into_ours() {
    let port = peer_that(|path| {
        Some(match path {
            "/peer/state" => json!({"now": 8200.0, "sessions": []}).to_string(),
            _ => json!({"sessions": [{"id": "h1", "last_ts": 8000.0, "live": false}]}).to_string(),
        })
    })
    .await;
    let now = Arc::new(AtomicU64::new(1000));
    let s = PeerSync::with_clock(&cfg("PC", KEY, Some(("Mac", port))), clock_of(&now));
    s.poll_once().await;
    assert_eq!(s.histories().await["Mac"][0]["last_ts"], 800.0);
    now.store(1005, Ordering::SeqCst);
    let v = s.views().remove(0);
    assert_eq!(v.state.unwrap()["now"], 8205.0, "or its requests would seem newer with every look");
}

#[tokio::test]
async fn a_session_that_ended_is_not_called_running_because_its_list_fails() {
    let (n, asked) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(1000)));
    let n2 = n.clone();
    let port = peer_that(move |path| match path {
        "/peer/state" if n2.load(Ordering::SeqCst) == 0 => Some(json!({"now": 1.0, "sessions": [{"id": "a"}, {"id": "b"}]}).to_string()),
        "/peer/state" => Some(json!({"now": 1.0, "sessions": [{"id": "b"}]}).to_string()),
        _ if n2.load(Ordering::SeqCst) == 0 => Some(json!({"sessions": [{"id": "a", "live": true}, {"id": "b", "live": true}]}).to_string()),
        _ => None,
    })
    .await;
    let s = PeerSync::with_clock(&cfg("PC", KEY, Some(("Mac", port))), clock_of(&asked));
    let live = || async { s.histories().await["Mac"].iter().map(|r| r["live"] == true).collect::<Vec<_>>() };
    s.poll_once().await;
    assert_eq!(live().await, [true, true]);
    n.store(1, Ordering::SeqCst);
    asked.fetch_add(3600, Ordering::SeqCst);
    s.poll_once().await;
    assert_eq!(live().await, [false, true]);
}

#[tokio::test]
async fn an_endless_answer_is_not_kept_in_memory() {
    let port = peer_that(|_| Some(format!("{{\"now\": 1, \"x\": \"{}\"}}", "a".repeat(17 * 1024 * 1024)))).await;
    let s = PeerSync::new(&cfg("PC", KEY, Some(("Mac", port))));
    s.poll_once().await;
    assert_eq!(s.views()[0].error.as_deref(), Some("size"));
}

/// One that answers within its time but slowly must not make the others look away.
#[tokio::test]
async fn every_computer_is_asked_at_its_own_pace() {
    let asked = Arc::new(AtomicU64::new(0));
    let a2 = asked.clone();
    let quick = peer_that(move |_| {
        a2.fetch_add(1, Ordering::SeqCst);
        Some(json!({"now": 1.0, "sessions": []}).to_string())
    })
    .await;
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(); // takes calls and never answers
    let mut c = cfg("PC", KEY, Some(("quick", quick)));
    c.peers.extend(cfg("PC", KEY, Some(("slow", silent.local_addr().unwrap().port()))).peers);
    let s = PeerSync::new(&c);
    let _ = tokio::time::timeout(Duration::from_millis(2500), s.keep_polling()).await;
    assert!(asked.load(Ordering::SeqCst) >= 2, "the slow one takes 3 s");
}

/// An answer that was under way when its computer was removed.
#[tokio::test]
async fn a_computer_that_was_removed_meanwhile_decides_nothing() {
    use tokio::io::AsyncReadExt;
    let p = reserve().await;
    let port = p.port;
    let mac = instance("Mac", KEY, Some(("PC", 1)), p).await;
    let rid = mac.broker.add(json!({"tool_name": "Bash"}));
    let body = r#"{"decision":"allow"}"#;
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let head = format!("POST /peer/permission/{rid}/decide HTTP/1.1\r\nHost: mac\r\nX-HUD-Peer: {KEY}\r\nContent-Length: {}\r\n\r\n", body.len());
    c.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    remove(&mac, "PC").await;
    c.write_all(body.as_bytes()).await.unwrap();
    let mut said = String::new();
    c.read_to_string(&mut said).await.unwrap();
    assert!(said.starts_with("HTTP/1.1 403"), "{said}");
    assert_eq!(mac.broker.pending().len(), 1);
}
