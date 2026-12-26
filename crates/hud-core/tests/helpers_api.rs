use hud_core::api::{new_token, router, AppState};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths};
use hud_core::features::brain::graph::Graph;
use hud_core::features::{all, Parts};
use hud_core::features::launch::Launcher;
use hud_core::features::system::SystemSampler;
use hud_core::tracker::Tracker;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

struct NoLaunch;
impl Launcher for NoLaunch {
    fn which(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn spawn(&self, _: &[String], _: &Path) -> io::Result<()> {
        panic!("must not spawn")
    }
    fn open(&self, _: &Path) -> io::Result<()> {
        panic!("must not open")
    }
    fn run(&self, _: &[String]) -> io::Result<String> {
        panic!("must not run")
    }
}

#[tokio::test]
async fn helper_routes_answer_with_local_helpers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("transcripts");
    std::fs::create_dir_all(&root).unwrap();
    let token = new_token();
    let parts = Parts {
        graph: Some(Graph::new(vec![])),
        sampler: Some(SystemSampler::start(Duration::from_secs(60))),
        launcher: Some(Arc::new(NoLaunch)),
        ..Default::default()
    };
    let state = Arc::new(AppState {
        tracker: Mutex::new(Tracker::new(root, None)),
        broker: Arc::new(Broker::new()),
        agents: Default::default(),
        config: Arc::new(RwLock::new(Config::defaults())),
        peers: None,
        features: all(parts),
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: token.clone(),
        paths: Paths::dev(tmp.path()),
        ui_dir: tmp.path().join("ui"),
        clock: Arc::new(|| 1000.0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    let c = reqwest::Client::new();
    let get = |p: &str| {
        c.get(format!("{base}{p}"))
            .header("x-hud-token", &token)
            .send()
    };
    let post = |p: &str, b: Value| {
        c.post(format!("{base}{p}"))
            .header("x-hud-token", &token)
            .json(&b)
            .send()
    };

    assert_eq!(get("/api/system").await.unwrap().status(), 200);
    let g = get("/api/graph").await.unwrap();
    assert_eq!(g.status(), 200);
    let g = g.json::<Value>().await.unwrap();
    assert!(g.get("projects").is_some());
    let again = get(&format!("/api/graph?have={}", g["version"].as_str().unwrap())).await.unwrap();
    let again = again.json::<Value>().await.unwrap();
    assert!(again["projects"].as_array().unwrap().iter().all(|p| p["same"] == true), "{again}");
    let r = post(
        "/api/resume",
        json!({"session_id": "11111111-2222-3333-4444-555555555555"}),
    )
    .await
    .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({"ok": false, "error": "Unknown session"})
    );
    let r = post("/api/open", json!({"path": tmp.path().to_string_lossy()}))
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap(), json!({"ok": false}));
    assert_eq!(get("/api/media").await.unwrap().status(), 404);
}
