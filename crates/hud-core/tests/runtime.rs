use hud_core::{run, RunHandle, RunOptions, Started};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn opts(home: &Path, dev: bool) -> RunOptions {
    let ui = home.join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("index.html"), "<html>idx</html>").unwrap();
    RunOptions { dev, home: home.to_path_buf(), ui_dir: ui, host: None }
}

async fn running(home: &Path, dev: bool) -> RunHandle {
    match run(opts(home, dev)).await.unwrap() {
        Started::Running(h) => h,
        Started::AlreadyRunning => panic!("already running"),
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

async fn state(h: &RunHandle) -> reqwest::Response {
    client()
        .get(format!("http://127.0.0.1:{}/api/state", h.port))
        .header("X-HUD-Token", &h.token)
        .send()
        .await
        .unwrap()
}

/// Takes a port of the HUD in dev mode, which another test or another run of them may have for a moment. `None`: it stays taken.
async fn hold(port: u16) -> Option<tokio::net::TcpListener> {
    for _ in 0..300 {
        if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            return Some(l);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

fn info(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[tokio::test]
async fn live_run_writes_and_removes_server_info() {
    let tmp = tempfile::tempdir().unwrap();
    let h = running(tmp.path(), false).await;
    let file = tmp.path().join(".hud-app/server.json");
    let v = info(&file);
    assert_eq!(v["port"], h.port);
    assert_eq!(v["token"], h.token.as_str());
    assert_eq!(state(&h).await.status(), 200);
    let r = client().get(format!("http://127.0.0.1:{}/api/state", h.port)).send().await.unwrap();
    assert_eq!(r.status(), 403);
    h.shutdown().await;
    assert!(!file.exists());
}

#[tokio::test]
async fn second_live_run_is_already_running() {
    let tmp = tempfile::tempdir().unwrap();
    let h = running(tmp.path(), false).await;
    let file = tmp.path().join(".hud-app/server.json");
    let before = std::fs::read_to_string(&file).unwrap();
    state(&h).await; // the first answer takes longest, and the second run waits only two seconds for one
    assert!(matches!(run(opts(tmp.path(), false)).await.unwrap(), Started::AlreadyRunning));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    h.shutdown().await;
}

/// The one before it was called HUD has everything the user set up.
#[tokio::test]
async fn an_older_huds_folder_is_used_on() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join(".claude-hud")).unwrap();
    let h = running(tmp.path(), false).await;
    assert_eq!(info(&tmp.path().join(".claude-hud/server.json"))["token"], h.token.as_str());
    assert!(!tmp.path().join(".hud-app").exists());
    h.shutdown().await;
}

/// Neither finds a `server.json` yet; the second one would take another port, and the hook would only know that one.
#[tokio::test]
async fn two_starts_at_once_give_one_hud() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = tokio::join!(run(opts(tmp.path(), true)), run(opts(tmp.path(), true)));
    let mut up: Vec<RunHandle> = [a, b]
        .into_iter()
        .filter_map(|s| match s.unwrap() {
            Started::Running(h) => Some(h),
            Started::AlreadyRunning => None,
        })
        .collect();
    assert_eq!(up.len(), 1);
    up.remove(0).shutdown().await;
    running(tmp.path(), true).await.shutdown().await;
}

/// After an update the new program starts while the old one is still ending: its `server.json` may be gone already.
#[tokio::test]
async fn a_start_waits_for_a_hud_that_is_ending() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join(".hud-app");
    std::fs::create_dir_all(&data).unwrap();
    let old = std::fs::File::create(data.join("hud.lock")).unwrap();
    old.try_lock().unwrap();
    let ends = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(old);
    };
    let (new, ()) = tokio::join!(running(tmp.path(), false), ends);
    new.shutdown().await;
}

#[tokio::test]
async fn dev_and_live_paths_never_overlap() {
    let tmp = tempfile::tempdir().unwrap();
    let live = running(tmp.path(), false).await;
    let dev = running(tmp.path(), true).await;
    assert_ne!(live.port, dev.port);
    assert_ne!(live.token, dev.token);
    assert_eq!(info(&tmp.path().join(".hud-app/server.json"))["token"], live.token.as_str());
    assert_eq!(info(&tmp.path().join(".hud-app-dev/server.json"))["token"], dev.token.as_str());
    live.shutdown().await;
    dev.shutdown().await;
}

#[tokio::test]
async fn dev_never_writes_live_server_info() {
    let tmp = tempfile::tempdir().unwrap();
    let dev = running(tmp.path(), true).await;
    assert!(!tmp.path().join(".hud-app/server.json").exists());
    assert!(tmp.path().join(".hud-app-dev/server.json").exists());
    state(&dev).await; // as above
    assert!(matches!(run(opts(tmp.path(), true)).await.unwrap(), Started::AlreadyRunning));
    dev.shutdown().await;
}

/// The module pages name their own server in their content policy; it must be the port really in use.
#[tokio::test]
async fn modules_load_when_the_usual_port_is_taken() {
    let tmp = tempfile::tempdir().unwrap();
    let usual = hud_core::config::Paths::dev(tmp.path()).local_port;
    let _taken = hold(usual).await; // or a HUD in dev mode has it, which does as well
    let h = running(tmp.path(), true).await;
    assert_ne!(h.port, usual);
    let module = tmp.path().join("ui/modules/clock");
    std::fs::create_dir_all(&module).unwrap();
    std::fs::write(module.join("index.html"), "<p>m</p>").unwrap();
    let r = client().get(format!("http://127.0.0.1:{}/modules/clock/index.html", h.port)).send().await.unwrap();
    let csp = r.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains(&format!("http://127.0.0.1:{}/modules/", h.port)), "{csp}");
    h.shutdown().await;
}

/// Reading a week of transcripts takes seconds; the pages must get an answer meanwhile.
#[test]
fn reading_transcripts_never_blocks_the_state() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("t/proj");
    std::fs::create_dir_all(&project).unwrap();
    let ts = "2026-12-02T23:59:50Z";
    let row = format!(r#"{{"type":"assistant","timestamp":"{ts}","cwd":"/w","message":{{"id":"m","stop_reason":"end_turn","content":[]}}}}"#);
    for i in 0..3 {
        std::fs::write(project.join(format!("{i}.jsonl")), format!("{row}\n")).unwrap();
    }
    let tracker = std::sync::Mutex::new(hud_core::tracker::Tracker::new(tmp.path().join("t"), None));
    let mut reads = 0;
    hud_core::runtime::follow(&tracker, 1796256000.0, || {
        reads += 1;
        tracker.try_lock().is_ok()
    });
    assert_eq!(reads, 3, "asked before every file, with the tracker free");
    assert_eq!(tracker.lock().unwrap().snapshot(1796256000.0).sessions.len(), 3);
}

/// The first read of a week of transcripts takes long; a running session must not stand still until it is through.
#[test]
fn a_running_session_is_followed_while_old_transcripts_are_read() {
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("t/proj");
    std::fs::create_dir_all(&project).unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let row = |ts: &str| format!("{{\"type\":\"assistant\",\"timestamp\":\"{ts}\",\"cwd\":\"/w\",\"message\":{{\"id\":\"{ts}\",\"stop_reason\":\"end_turn\",\"content\":[]}}}}\n");
    let written = |file: &Path, secs: u64| {
        let at = std::time::SystemTime::now() - Duration::from_secs(secs);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
    };
    let newest = project.join("newest.jsonl");
    for (i, name) in ["newest", "middle", "oldest"].iter().enumerate() {
        let file = project.join(format!("{name}.jsonl"));
        std::fs::write(&file, row("2026-01-01T00:00:00Z")).unwrap();
        written(&file, 100 * (i as u64 + 1));
    }
    let tracker = std::sync::Mutex::new(hud_core::tracker::Tracker::new(tmp.path().join("t"), None));
    let last = || tracker.lock().unwrap().transcripts().find(|s| s.path == newest).map(|s| s.last_ts);
    let (mut reads, mut before, mut during) = (0, None, None);
    hud_core::runtime::follow(&tracker, now, || {
        reads += 1;
        if reads == 2 {
            before = last();
            let mut f = std::fs::File::options().append(true).open(&newest).unwrap();
            std::io::Write::write_all(&mut f, row("2026-01-01T00:05:00Z").as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(1100));
        }
        if reads == 3 {
            during = last();
        }
        true
    });
    assert_eq!(reads, 3, "no file is read twice");
    assert_eq!(during.unwrap() - before.unwrap(), 300.0);
}

/// Tailscale connects after the HUD has started: its address cannot be had at first.
#[tokio::test]
async fn other_machines_get_in_as_soon_as_the_address_is_there() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(".hud-app-dev")).unwrap();
    let sync = r#"{"sync": {"key": "a-key-for-this-test", "listen": "127.0.0.1", "dev_peer": true, "peers": [{"name": "Other", "host": "127.0.0.1", "port": 9}]}}"#;
    std::fs::write(tmp.path().join(".hud-app-dev/config.json"), sync).unwrap();
    let held = hold(47832).await.expect("port 47832 is taken: end the other HUD in dev mode");
    let h = running(tmp.path(), true).await;
    drop(held);
    let ask = || client().get("http://127.0.0.1:47832/peer/state").send();
    let mut left = 300;
    let answer = loop {
        if let Ok(r) = ask().await {
            break r;
        }
        left -= 1;
        assert!(left > 0, "nobody listens for the other machines");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(answer.status(), 403);
    h.shutdown().await;
}

#[tokio::test]
async fn dropping_the_handle_stops_the_server() {
    let tmp = tempfile::tempdir().unwrap();
    let h = running(tmp.path(), true).await;
    let (url, token) = (format!("http://127.0.0.1:{}/api/state", h.port), h.token.clone());
    // whoever gets the port next does not know this token
    let answers = || async { client().get(&url).header("X-HUD-Token", &token).send().await.is_ok_and(|r| r.status() == 200) };
    assert!(answers().await);
    drop(h);
    let mut left = 300;
    while answers().await {
        left -= 1;
        assert!(left > 0, "nobody holds it any more, and it still answers");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[test]
fn poll_panic_is_logged_and_next_tick_runs() {
    use hud_core::api::{new_token, AppState};
    use hud_core::broker::Broker;
    use hud_core::config::{Config, Paths};
    use hud_core::tracker::Tracker;
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState {
        tracker: std::sync::Mutex::new(Tracker::new(tmp.path().join("t"), None)),
        broker: std::sync::Arc::new(Broker::new()),
        agents: Default::default(),
        config: std::sync::Arc::new(std::sync::RwLock::new(Config::defaults())),
        peers: None,
        features: Vec::new(),
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: new_token(),
        paths: Paths::dev(tmp.path()),
        ui_dir: tmp.path().to_path_buf(),
        clock: std::sync::Arc::new(|| 0.0),
    };
    hud_core::runtime::poll_tick(&state, |_| panic!("boom"));
    assert!(std::fs::read_to_string(&state.paths.hud_log).unwrap().contains("poll error: boom"));
    let mut ran = false;
    hud_core::runtime::poll_tick(&state, |_| ran = true); // the lock was poisoned by the panic; the next tick still runs
    assert!(ran);
}

fn write_ui(dir: &Path) -> PathBuf {
    let ui = dir.join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("index.html"), "x").unwrap();
    ui
}

#[test]
fn find_ui_dir_order_and_boundary() {
    std::env::remove_var("HUD_UI");
    // beside the exe
    let t = tempfile::tempdir().unwrap();
    let ui = write_ui(&t.path().join("app"));
    assert_eq!(hud_core::find_ui_dir(&t.path().join("app/hud")), Some(ui));
    // dev checkout: stops at the workspace root and accepts its ui/
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("Cargo.toml"), "[workspace]\nmembers = []\n").unwrap();
    let ui = write_ui(t.path());
    assert_eq!(hud_core::find_ui_dir(&t.path().join("target/release/hud")), Some(ui));
    // an installed layout (exe not under a `target` dir) never takes the workspace fallback
    let t = tempfile::tempdir().unwrap();
    std::fs::write(t.path().join("Cargo.toml"), "[workspace]\n").unwrap();
    write_ui(t.path());
    assert_eq!(hud_core::find_ui_dir(&t.path().join("bin/hud")), None);
    // a ui/ above the workspace root is never picked
    let t = tempfile::tempdir().unwrap();
    write_ui(t.path());
    let ws = t.path().join("repo");
    std::fs::create_dir_all(ws.join("target/release")).unwrap();
    std::fs::write(ws.join("Cargo.toml"), "[workspace]\n").unwrap();
    assert_eq!(hud_core::find_ui_dir(&ws.join("target/release/hud")), None);
    // no workspace marker at all: a grandparent ui/ is not picked
    let t = tempfile::tempdir().unwrap();
    write_ui(t.path());
    std::fs::create_dir_all(t.path().join("a/b")).unwrap();
    assert_eq!(hud_core::find_ui_dir(&t.path().join("a/b/hud")), None);
    // explicit override wins
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("index.html"), "y").unwrap();
    std::env::set_var("HUD_UI", other.path());
    assert_eq!(hud_core::find_ui_dir(&t.path().join("a/b/hud")), Some(other.path().to_path_buf()));
    std::env::remove_var("HUD_UI");
}

#[tokio::test]
async fn unreadable_settings_are_kept_and_the_log_says_where() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join(".hud-app-dev");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("config.json"), "{ \"peers\": [").unwrap();
    let h = running(tmp.path(), true).await;
    let log = std::fs::read_to_string(&h.paths.hud_log).unwrap();
    assert!(log.contains("config.broken-1.json"), "{log}");
    assert_eq!(std::fs::read_to_string(data.join("config.broken-1.json")).unwrap(), "{ \"peers\": [");
    h.shutdown().await;
}

/// Any program may listen by now where the HUD before did, and the hook program would hand it requests to answer.
#[tokio::test]
async fn a_start_takes_the_address_of_an_ended_hud_away_first() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".hud-app/server.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"port": 1, "token": "old"}"#).unwrap();
    let _taken = tokio::net::TcpListener::bind(("127.0.0.1", 47821)).await; // then the start waits two seconds for it
    let start = tokio::spawn({
        let o = opts(tmp.path(), false);
        async move { run(o).await.unwrap() }
    });
    let mut away = false;
    while !start.is_finished() {
        away |= !file.exists();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let Started::Running(h) = start.await.unwrap() else { panic!("already running") };
    assert!(away, "it stayed until the new one was written");
    h.shutdown().await;
}
