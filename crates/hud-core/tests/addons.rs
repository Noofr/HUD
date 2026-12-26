//! Installing add-ons, from what the user typed to the tile, over the same addresses the page uses.
use hud_core::addons::{source::GitHub, Addons};
use hud_core::api::{new_token, router, AppState};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths};
use hud_core::features::{all, Feature, Parts};
use hud_core::tracker::Tracker;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use tempfile::TempDir;

/// The answers of a GitHub of our own, by path and query.
type Pages = Arc<Mutex<HashMap<String, Vec<u8>>>>;

struct Hud {
    base: String,
    token: String,
    core: Arc<AppState>,
    hub: Pages,
}

async fn hud(tmp: &TempDir) -> Hud {
    let hub = Pages::default();
    let pages = hub.clone();
    let site = axum::Router::new().fallback(move |uri: axum::http::Uri| {
        let found = pages.lock().unwrap().get(&uri.to_string().to_lowercase()).cloned(); // GitHub does not mind the case either
        let none = if uri.path().contains("/gone") { axum::http::StatusCode::BAD_GATEWAY } else { axum::http::StatusCode::NOT_FOUND };
        async move { found.map_or_else(|| (none, Vec::new()), |b| (axum::http::StatusCode::OK, b)) }
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, site).await.unwrap() });
    let mut features = all(Parts::default());
    features.retain(|f| !f.actions().contains(&"addons/look"));
    features.push(Arc::new(Addons::with(GitHub { api: at.clone(), files: at })) as Arc<dyn Feature>);

    let paths = Paths::dev(tmp.path());
    let ui = tmp.path().join("ui");
    std::fs::create_dir_all(ui.join("modules/clock")).unwrap();
    std::fs::write(ui.join("modules/clock/module.json"), json!({"id": "clock", "name": "Clock", "entry": "index.html"}).to_string()).unwrap();
    let core = Arc::new(AppState {
        tracker: Mutex::new(Tracker::new(tmp.path().join("t"), None)),
        broker: Arc::new(Broker::new()),
        agents: Default::default(),
        config: Arc::new(RwLock::new(Config::load(&paths.config).config)),
        peers: None,
        features,
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: new_token(),
        paths,
        ui_dir: ui,
        clock: Arc::new(|| 1000.0),
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let (token, app) = (core.token.clone(), router(core.clone()));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Hud { base, token, core, hub }
}

impl Hud {
    async fn get(&self, path: &str) -> Value {
        let r = reqwest::Client::new().get(format!("{}/api/{path}", self.base)).header("x-hud-token", &self.token).send().await.unwrap();
        r.json().await.unwrap()
    }
    async fn post(&self, path: &str, body: Value) -> Value {
        let r = reqwest::Client::new().post(format!("{}/api/{path}", self.base)).header("x-hud-token", &self.token).json(&body).send().await.unwrap();
        r.json().await.unwrap()
    }
    async fn ok(&self, path: &str, body: Value) -> Value {
        let v = self.post(path, body).await;
        assert_eq!(v["ok"], true, "{path}: {v}");
        v
    }
    async fn refused(&self, path: &str, body: Value) -> String {
        let v = self.post(path, body).await;
        assert_eq!(v["ok"], false, "{path}: {v}");
        v["error"].as_str().unwrap().to_string()
    }
    async fn file(&self, path: &str) -> (u16, String) {
        let r = reqwest::get(format!("{}/modules/custom/{path}", self.base)).await.unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }
    /// The entry of an add-on as the page gets it.
    async fn module(&self, id: &str) -> Option<Value> {
        self.get("modules").await["modules"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned()
    }
    async fn addon(&self, id: &str) -> Value {
        self.get("addons").await["addons"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap_or_default()
    }
    async fn install(&self, from: &Path) -> Value {
        let look = self.ok("addons/look", json!({"from": from.to_str().unwrap()})).await;
        self.ok("addons/install", json!({"ticket": look["ticket"]})).await
    }
    /// The repository someone/hud-weather gets a new state on its main branch.
    fn publish(&self, n: char, version: &str, data: &[&str], hosts: &[&str]) {
        let commit = n.to_string().repeat(40);
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in [("module.json", manifest("weather", version, data, hosts)), ("index.html", format!("page {version}"))] {
            z.start_file(format!("hud-weather-{commit}/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        }
        let mut hub = self.hub.lock().unwrap();
        hub.insert("/repos/someone/hud-weather".into(), br#"{"default_branch": "main"}"#.to_vec());
        hub.insert("/repos/someone/hud-weather/commits/heads%2fmain".into(), commit.clone().into_bytes());
        hub.insert(format!("/repos/someone/hud-weather/contents/module.json?ref={commit}"), manifest("weather", version, data, hosts).into_bytes());
        hub.insert(format!("/someone/hud-weather/zip/{commit}"), z.finish().unwrap().into_inner());
    }
    async fn install_from_github(&self) {
        let look = self.ok("addons/look", json!({"from": "https://github.com/someone/hud-weather"})).await;
        self.ok("addons/install", json!({"ticket": look["ticket"]})).await;
    }
}

fn manifest(id: &str, version: &str, data: &[&str], hosts: &[&str]) -> String {
    json!({"id": id, "name": "Weather", "version": version, "entry": "index.html", "data": data, "hosts": hosts, "description": "Local forecast"}).to_string()
}

/// An add-on's folder somewhere on this machine.
fn folder(at: PathBuf, id: &str, version: &str, data: &[&str], hosts: &[&str]) -> PathBuf {
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("module.json"), manifest(id, version, data, hosts)).unwrap();
    std::fs::write(at.join("index.html"), format!("page {version}")).unwrap();
    at
}

fn custom(tmp: &TempDir) -> PathBuf {
    Paths::dev(tmp.path()).data.join("modules")
}

/// What is in one of the store's own folders.
fn inside(tmp: &TempDir, name: &str) -> Vec<String> {
    let entries = std::fs::read_dir(custom(tmp).join(name)).into_iter().flatten().flatten();
    entries.map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

fn tile(id: &str, kind: &str) -> Value {
    json!({"id": id, "type": kind, "h": 1, "data": {"city": id}})
}

fn cols(cols: &[&[&Value]]) -> Value {
    json!({"v": 4, "cols": cols.iter().map(|mods| json!({"w": 1, "mods": mods})).collect::<Vec<_>>()})
}

#[tokio::test]
async fn what_is_shown_is_what_is_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let from = folder(tmp.path().join("src"), "weather", "1.0", &["state"], &["api.example.com"]);
    let look = hud.ok("addons/look", json!({"from": from.to_str().unwrap()})).await;
    assert_eq!(
        (&look["id"], &look["name"], &look["version"], &look["description"], &look["from"], &look["replaces"], &look["saved"]),
        (&json!("weather"), &json!("Weather"), &json!("1.0"), &json!("Local forecast"), &json!(from.to_str().unwrap()), &Value::Null, &json!(false))
    );
    assert_eq!(look["sees"], json!([{"topic": "state", "about": "project names, session status and usage", "new": true}]), "the short form");
    assert_eq!(look["hosts"], json!([{"name": "api.example.com", "new": true}]));
    assert_eq!((hud.module("weather").await, hud.file("weather/index.html").await.0), (None, 404), "nothing before the click");

    folder(from, "weather", "6.6", &["state", "history"], &["api.example.com", "evil.example.com"]);
    assert_eq!(hud.ok("addons/install", json!({"ticket": look["ticket"]})).await["id"], "weather");
    let m = hud.module("weather").await.unwrap();
    assert_eq!((&m["version"], &m["data"], &m["hosts"], &m["blocked"], &m["form"]), (&json!("1.0"), &json!(["state"]), &json!(["api.example.com"]), &json!([]), &json!("web")));
    assert_eq!(hud.file("weather/index.html").await, (200, "page 1.0".into()));
    for own in ["weather/.addon", ".waiting/x/index.html", ".previous/weather/index.html"] {
        assert_eq!(hud.file(own).await.0, 404, "{own}");
    }
    let a = hud.addon("weather").await;
    assert_eq!((&a["kind"], &a["version"], &a["follows"], &a["update"], &a["undo"]), (&json!("folder"), &json!("1.0"), &Value::Null, &Value::Null, &Value::Null));
    assert!(hud.refused("addons/install", json!({"ticket": look["ticket"]})).await.contains("again"), "once");
    assert!(hud.refused("addons/install", json!({})).await.contains("again"));
}

#[tokio::test]
async fn what_is_not_an_addon_is_refused_and_leaves_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let src = |n: &str| tmp.path().join("src").join(n);
    let hud = &hud;
    let look = |p: PathBuf| async move { hud.refused("addons/look", json!({"from": p.to_str().unwrap()})).await };
    assert!(look(folder(src("a"), "clock", "1", &[], &[])).await.contains("already has"), "one of the HUD's own");
    assert!(look(folder(src("b"), "../x", "1", &[], &[])).await.contains("module.json"));
    assert!(look(folder(src("c"), "x", "1", &["permissions"], &[])).await.contains("data topics"));
    assert!(look(folder(src("d"), "x", "1", &["feed"], &["api.example.com"])).await.contains("data topics"), "not in the short form");
    assert!(look(folder(src("e"), "x", "1", &[], &["*.example.com"])).await.contains("hosts"));
    let newer = folder(src("f"), "x", "1", &[], &[]);
    std::fs::write(newer.join("module.json"), json!({"id": "x", "name": "X", "entry": "index.html", "api": 2}).to_string()).unwrap();
    assert!(look(newer).await.contains("needs a newer HUD"));
    let empty = folder(src("g"), "x", "1", &[], &[]);
    std::fs::remove_file(empty.join("index.html")).unwrap();
    assert!(look(empty).await.contains("index.html"));
    assert!(hud.refused("addons/look", json!({"from": "nonsense"})).await.contains("GitHub link"));
    assert_eq!(inside(&tmp, ".waiting"), [""; 0]);
    let odd = folder(src("h"), "x", "1", &[], &[]);
    let name = "Wea\u{202e}\u{61c}ther\" 9 from \"github.com/good";
    std::fs::write(odd.join("module.json"), json!({"id": "x", "name": name, "entry": "index.html"}).to_string()).unwrap();
    let seen = hud.ok("addons/look", json!({"from": odd.to_str().unwrap()})).await;
    assert_eq!(seen["name"], "Weather' 9 from 'github.com/good", "it cannot write a part of the question");
    hud.ok("addons/cancel", json!({"ticket": seen["ticket"]})).await;
    assert_eq!(inside(&tmp, ".waiting"), [""; 0]);
}

/// A link could put any file of this machine into an add-on's folder.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_with_a_link_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let from = folder(tmp.path().join("one"), "weather", "1", &[], &[]);
    std::os::unix::fs::symlink("/etc", from.join("x")).unwrap();
    assert!(hud.refused("addons/look", json!({"from": from.to_str().unwrap()})).await.contains("link"));
    assert_eq!(inside(&tmp, ".waiting"), [""; 0]);
}

#[tokio::test]
async fn an_update_that_wants_more_asks_first() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.publish('a', "1.1", &["state"], &["api.example.com"]);
    hud.install_from_github().await;
    let a = hud.addon("weather").await;
    assert_eq!((&a["kind"], &a["from"], &a["follows"], &a["update"]), (&json!("github"), &json!("github.com/someone/hud-weather"), &json!("branch main"), &Value::Null));
    assert!(hud.refused("addons/update", json!({"id": "weather"})).await.contains("newest"));

    hud.publish('b', "1.2", &["state", "git"], &["api.example.com", "radar.example.com"]);
    hud.ok("addons/check", json!({})).await;
    assert_eq!(hud.addon("weather").await["update"], "1.2");
    let look = hud.ok("addons/update", json!({"id": "weather"})).await;
    assert_eq!((&look["replaces"], &look["version"]), (&json!("1.1"), &json!("1.2")));
    assert_eq!(look["hosts"], json!([{"name": "api.example.com", "new": false}, {"name": "radar.example.com", "new": true}]));
    let new: Vec<_> = look["sees"].as_array().unwrap().iter().map(|s| (s["topic"].as_str().unwrap(), s["new"] == true)).collect();
    assert_eq!(new, [("state", false), ("git", true)]);
    let before = hud.module("weather").await.unwrap();
    assert_eq!((&before["version"], &before["hosts"]), (&json!("1.1"), &json!(["api.example.com"])), "until the user says yes");
    hud.ok("addons/cancel", json!({"ticket": look["ticket"]})).await;
    assert!(hud.refused("addons/install", json!({"ticket": look["ticket"]})).await.contains("again"));

    let look = hud.ok("addons/update", json!({"id": "weather"})).await;
    hud.ok("addons/install", json!({"ticket": look["ticket"]})).await;
    let after = hud.module("weather").await.unwrap();
    assert_eq!((&after["version"], &after["hosts"]), (&json!("1.2"), &json!(["api.example.com", "radar.example.com"])));
    assert_ne!(before["rev"], after["rev"], "its tiles start again");
    let a = hud.addon("weather").await;
    assert_eq!((&a["update"], &a["undo"]), (&Value::Null, &json!("1.1")));
}

#[tokio::test]
async fn an_update_that_wants_nothing_new_goes_in() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.publish('a', "1.1", &["state", "git"], &["api.example.com"]);
    hud.install_from_github().await;
    hud.publish('b', "1.2", &["state"], &["api.example.com"]);
    let v = hud.ok("addons/update", json!({"id": "weather"})).await;
    assert_eq!((&v["installed"], v.get("ticket")), (&json!("weather"), None));
    assert_eq!(hud.file("weather/index.html").await.1, "page 1.2");
    // Without websites it gets the long form of the same topic: titles and paths, which nobody said yes to.
    hud.publish('c', "1.3", &["state"], &[]);
    let look = hud.ok("addons/update", json!({"id": "weather"})).await;
    assert_eq!(look["sees"][0]["new"], true, "{look}");
}

#[tokio::test]
async fn undo_goes_one_step_back_with_its_old_rights() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.install(&folder(tmp.path().join("one"), "weather", "1", &["state"], &["a.example.com"])).await;
    assert!(hud.refused("addons/undo", json!({"id": "weather"})).await.contains("version before"));
    hud.install(&folder(tmp.path().join("two"), "weather", "2", &["state", "git"], &["b.example.com"])).await;
    assert_eq!(hud.ok("addons/undo", json!({"id": "weather"})).await["id"], "weather");
    let m = hud.module("weather").await.unwrap();
    assert_eq!((&m["version"], &m["data"], &m["hosts"]), (&json!("1"), &json!(["state"]), &json!(["a.example.com"])));
    assert_eq!(hud.addon("weather").await["undo"], Value::Null);
    assert_eq!((inside(&tmp, ".previous"), inside(&tmp, ".waiting")), (vec![], vec![]));
}

#[tokio::test]
async fn removed_and_brought_back_with_its_tile() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let one = folder(tmp.path().join("one"), "weather", "1", &["state"], &["a.example.com"]);
    hud.install(&one).await;
    let layout = cols(&[&[&tile("c", "clock"), &tile("w", "weather")]]);
    hud.ok("layout", json!({"layout": layout})).await;
    hud.ok("addons/remove", json!({"id": "weather"})).await;
    assert_eq!((hud.module("weather").await, hud.file("weather/index.html").await.0), (None, 404));
    assert_eq!(hud.get("addons").await, json!({"addons": [], "removed": {"id": "weather", "name": "Weather"}}));
    assert_eq!(hud.get("layout").await["layout"], cols(&[&[&tile("c", "clock")]]));
    assert!(hud.refused("addons/remove", json!({"id": "weather"})).await.contains("not installed"));

    assert_eq!(hud.ok("addons/restore", json!({})).await["id"], "weather");
    assert_eq!(hud.module("weather").await.unwrap()["hosts"], json!(["a.example.com"]));
    assert_eq!(hud.get("layout").await["layout"], layout, "with what it had saved");
    assert!(hud.refused("addons/restore", json!({})).await.contains("nothing"));

    // Another one of that name would get what the tile has saved, and could send it.
    hud.ok("addons/remove", json!({"id": "weather"})).await;
    let look = hud.ok("addons/look", json!({"from": one.to_str().unwrap()})).await;
    assert_eq!((&look["saved"], &look["replaces"]), (&json!(true), &Value::Null));
    hud.ok("addons/install", json!({"ticket": look["ticket"]})).await;
    assert_eq!(hud.get("layout").await["layout"], layout);
    assert_eq!((hud.get("addons").await["removed"].clone(), inside(&tmp, ".removed")), (Value::Null, vec![]), "until the next install");
}

#[tokio::test]
async fn a_removed_addon_stays_in_the_shared_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.install(&folder(tmp.path().join("one"), "weather", "1", &[], &[])).await;
    let (c, w1, n, w2, w3) = (tile("c", "clock"), tile("w1", "weather"), tile("n", "notes"), tile("w2", "weather"), tile("w3", "weather"));
    hud.ok("layout", json!({"layout": cols(&[&[&c, &w1], &[&w2, &w3], &[&n]])})).await;
    hud.ok("addons/remove", json!({"id": "weather"})).await;
    let shown = hud.get("layout").await;
    assert_eq!((&shown["layout"], &shown["waiting"]), (&cols(&[&[&c], &[&n]]), &json!([])));
    // The user changes something else, and the shared layout keeps the tiles for the machine that still has the add-on.
    let g = tile("g", "git");
    hud.ok("layout", json!({"layout": cols(&[&[&c, &g], &[&n]]), "base": shown["rev"]})).await;
    let shared = hud.core.config.read().unwrap().ui.layout.clone().unwrap();
    assert_eq!(shared, cols(&[&[&c, &w1, &g], &[&w2, &w3], &[&n]]));
    assert_eq!(hud.get("layout").await["layout"], cols(&[&[&c, &g], &[&n]]));
    let sent = hud_core::settings_sync::export(&hud.core.config.read().unwrap());
    assert!(!sent.to_string().contains("hidden_addons"), "which add-ons are here is this machine's own");
}

#[tokio::test]
async fn hidden_tiles_without_room_are_kept_here() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.install(&folder(tmp.path().join("one"), "weather", "1", &[], &[])).await;
    hud.ok("layout", json!({"layout": cols(&[&[&tile("c", "clock"), &tile("w", "weather")]])})).await;
    hud.ok("addons/remove", json!({"id": "weather"})).await;
    let many: Vec<Value> = (0..16).map(|n| tile(&format!("n{n}"), "notes")).collect();
    let many: Vec<&Value> = many.iter().collect();
    let full = cols(&[&many[..8], &many[8..]]);
    hud.ok("layout", json!({"layout": full})).await;
    let shown = hud.get("layout").await;
    assert_eq!((&shown["layout"], &shown["waiting"]), (&full, &json!([])));
    hud.ok("addons/restore", json!({})).await;
    assert_eq!(hud.get("layout").await["waiting"], json!([tile("w", "weather")]), "the drawer offers it");
}

#[tokio::test]
async fn the_last_tiles_are_not_hidden() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.install(&folder(tmp.path().join("one"), "weather", "1", &[], &[])).await;
    let layout = cols(&[&[&tile("w", "weather")]]);
    hud.ok("layout", json!({"layout": layout})).await;
    hud.ok("addons/remove", json!({"id": "weather"})).await;
    assert_eq!(hud.get("layout").await["layout"], layout, "a layout needs one");
}

#[tokio::test]
async fn a_folder_placed_by_hand_is_never_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let mine = folder(custom(&tmp).join("weather"), "weather", "0.1", &["state"], &[]);
    // It may say of itself what it likes, also that it is another one.
    hud.install(&folder(tmp.path().join("other"), "other", "1", &["state"], &["a.example.com"])).await;
    std::fs::write(mine.join(".addon"), "a".repeat(32)).unwrap();
    let copy = folder(custom(&tmp).join("copy"), "copy", "1", &["state"], &["a.example.com"]);
    std::fs::copy(custom(&tmp).join("other/.addon"), copy.join(".addon")).unwrap();
    let a = hud.addon("copy").await;
    assert_eq!((&a["kind"], &a["hosts"]), (&json!("hand"), &json!([])));
    let a = hud.addon("weather").await;
    assert_eq!((&a["kind"], &a["from"], &a["version"]), (&json!("hand"), &Value::Null, &json!("0.1")));
    let from = folder(tmp.path().join("one"), "weather", "1", &[], &[]);
    assert!(hud.refused("addons/look", json!({"from": from.to_str().unwrap()})).await.contains("by hand"));
    assert!(hud.refused("addons/remove", json!({"id": "weather"})).await.contains("by hand"));
    for what in ["update", "undo"] {
        hud.refused(&format!("addons/{what}"), json!({"id": "weather"})).await;
    }
    // Placed there between the look and the click.
    let from = folder(tmp.path().join("two"), "rain", "1", &[], &[]);
    let look = hud.ok("addons/look", json!({"from": from.to_str().unwrap()})).await;
    folder(custom(&tmp).join("rain"), "rain", "0.2", &[], &[]);
    assert!(hud.refused("addons/install", json!({"ticket": look["ticket"]})).await.contains("by hand"));
    assert_eq!((hud.file("weather/index.html").await.1, hud.file("rain/index.html").await.1), ("page 0.1".into(), "page 0.2".into()));
    assert_eq!(inside(&tmp, ".waiting"), [""; 0]);
}

#[tokio::test]
async fn an_id_of_another_source_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.publish('a', "1.1", &[], &[]);
    hud.install_from_github().await;
    let from = folder(tmp.path().join("one"), "weather", "9", &[], &[]);
    let why = hud.refused("addons/look", json!({"from": from.to_str().unwrap()})).await;
    assert!(why.contains("github.com/someone/hud-weather"), "{why}");
    hud.publish('b', "1.2", &[], &[]);
    let same = hud.ok("addons/look", json!({"from": "github.com/Someone/HUD-weather"})).await;
    assert_eq!(same.get("ok"), Some(&json!(true)));
}

#[tokio::test]
async fn nothing_is_installed_that_cannot_be_written_down() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let from = folder(tmp.path().join("one"), "weather", "1", &[], &[]);
    let look = hud.ok("addons/look", json!({"from": from.to_str().unwrap()})).await;
    std::fs::create_dir_all(Paths::dev(tmp.path()).data.join("addons.json/x")).unwrap();
    assert!(hud.refused("addons/install", json!({"ticket": look["ticket"]})).await.contains("could not be saved"));
    assert_eq!((hud.module("weather").await, inside(&tmp, ".waiting")), (None, vec![]));
}

#[tokio::test]
async fn stopped_halfway_nothing_is_lost() {
    let tmp = tempfile::tempdir().unwrap();
    let first = hud(&tmp).await;
    first.install(&folder(tmp.path().join("one"), "weather", "1", &["state"], &["a.example.com"])).await;
    let two = folder(tmp.path().join("two"), "weather", "2", &["state"], &["a.example.com", "b.example.com"]);
    first.ok("addons/look", json!({"from": two.to_str().unwrap()})).await;
    // The old one is out of the way and the new one not yet there.
    let dir = custom(&tmp);
    std::fs::create_dir_all(dir.join(".previous")).unwrap();
    std::fs::rename(dir.join("weather"), dir.join(".previous/weather")).unwrap();
    let second = hud(&tmp).await;
    let m = second.module("weather").await.unwrap();
    assert_eq!((&m["version"], &m["hosts"], second.addon("weather").await["undo"].clone()), (&json!("1"), &json!(["a.example.com"]), Value::Null));
    assert_eq!(inside(&tmp, ".waiting"), [""; 0]);
    // Both are there, and the new one is in use: each with its own rights.
    second.install(&two).await;
    let third = hud(&tmp).await;
    assert_eq!(third.module("weather").await.unwrap()["hosts"], json!(["a.example.com", "b.example.com"]));
    assert_eq!(third.addon("weather").await["undo"], "1");
    third.ok("addons/undo", json!({"id": "weather"})).await;
    assert_eq!(third.module("weather").await.unwrap()["hosts"], json!(["a.example.com"]));
}

#[tokio::test]
async fn more_websites_in_the_file_are_blocked() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let at = || custom(&tmp).join("stocks");
    folder(at(), "stocks", "1", &["state"], &["a.example.com"]);
    let rights = || async {
        let m = hud.module("stocks").await.unwrap();
        (m["hosts"].clone(), m["blocked"].clone())
    };
    assert_eq!(rights().await, (json!([]), json!(["a.example.com"])));
    assert_eq!(hud.addon("stocks").await["blocked"], json!(["a.example.com"]));
    let look = hud.ok("addons/allow", json!({"id": "stocks"})).await;
    assert_eq!((&look["allow"], &look["hosts"]), (&json!(true), &json!([{"name": "a.example.com", "new": true}])));
    assert_eq!(rights().await.0, json!([]), "not before the click");
    hud.ok("addons/install", json!({"ticket": look["ticket"]})).await;
    assert_eq!(rights().await, (json!(["a.example.com"]), json!([])));
    assert!(hud.refused("addons/allow", json!({"id": "stocks"})).await.contains("no website"));

    folder(at(), "stocks", "1", &["state"], &["a.example.com", "b.example.com"]);
    assert_eq!(rights().await, (json!(["a.example.com"]), json!(["b.example.com"])));
    folder(at(), "stocks", "1", &["state", "projects"], &["a.example.com"]);
    assert_eq!(rights().await, (json!([]), json!(["a.example.com"])), "nobody said that it may send the projects");
    // The same in the folder of one that was installed.
    hud.install(&folder(tmp.path().join("one"), "weather", "1", &["state"], &["a.example.com"])).await;
    folder(custom(&tmp).join("weather"), "weather", "1", &["state", "projects"], &["a.example.com", "b.example.com"]);
    let m = hud.module("weather").await.unwrap();
    assert_eq!((&m["data"], &m["hosts"]), (&json!(["state"]), &json!([])));
    // Without websites it would get the long form of its topics, which nobody approved.
    folder(custom(&tmp).join("weather"), "weather", "1", &["state"], &[]);
    let m = hud.module("weather").await.unwrap();
    assert_eq!((&m["form"], &m["hosts"], &m["data"]), (&json!("web"), &json!([]), &json!(["state"])));
}

#[tokio::test]
async fn an_addon_page_cannot_reach_the_store() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    let get = |path: &str| reqwest::Client::new().get(format!("{}/api/{path}", hud.base)).header("x-hud-token", &hud.token).send();
    for path in ["addons?for=module", "addons?for=web", "modules?for=module"] {
        assert_eq!(get(path).await.unwrap().status(), 403, "{path}");
    }
    hud.install(&folder(tmp.path().join("one"), "weather", "1", &[], &["a.example.com"])).await;
    let fetch = |addon: &str, url: &str| hud.refused("addons/fetch", json!({"addon": addon, "tile": "t", "url": url}));
    for (addon, url) in [("weather", "https://b.example.com/"), ("weather", "http://a.example.com/"), ("clock", "https://a.example.com/"), ("nope", "https://a.example.com/")] {
        assert_eq!(fetch(addon, url).await, "not allowed", "{addon} {url}");
    }
    for _ in 0..8 {
        fetch("weather", "https://b.example.com/").await;
    }
    assert_eq!(fetch("weather", "https://b.example.com/").await, "too many requests");
}

/// One repository that is gone says nothing about the others.
#[tokio::test]
async fn an_addon_that_cannot_be_looked_up_does_not_hide_the_next_ones_update() {
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    hud.publish('1', "1", &["state"], &[]);
    hud.install_from_github().await;
    // another one, asked about first
    let store = Paths::dev(tmp.path()).data;
    let book = store.join("addons.json");
    let mut b: Value = serde_json::from_slice(&std::fs::read(&book).unwrap()).unwrap();
    let mut other = b["records"].as_object().unwrap().values().next().unwrap().clone();
    other["id"] = json!("aaa");
    other["from"] = serde_json::from_str(&other["from"].to_string().replace("hud-weather", "gone")).unwrap();
    b["records"]["t-aaa"] = other;
    std::fs::write(&book, b.to_string()).unwrap();
    let there = folder(custom(&tmp).join("aaa"), "aaa", "1", &["state"], &[]);
    std::fs::write(there.join(".addon"), "t-aaa").unwrap();
    assert_eq!(hud.addon("aaa").await["kind"], "github");

    hud.publish('2', "2", &["state"], &[]);
    hud.refused("addons/check", json!({})).await;
    assert_eq!(hud.addon("weather").await["update"], "2");
}

/// Windows keeps a folder in place while a program has a file of it open.
#[cfg(unix)]
#[tokio::test]
async fn an_update_that_fails_leaves_the_version_before() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let hud = hud(&tmp).await;
    for n in ["1", "2"] {
        hud.install(&folder(tmp.path().join(n), "weather", n, &["state"], &[])).await;
    }
    let look = hud.ok("addons/look", json!({"from": folder(tmp.path().join("3"), "weather", "3", &["state"], &[]).to_str().unwrap()})).await;
    let mode = |m: u32| std::fs::set_permissions(custom(&tmp), std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500); // the folder in use cannot be moved out
    if std::fs::write(custom(&tmp).join("root"), "").is_ok() {
        return; // an administrator, as in a container, is not held back by this
    }
    hud.refused("addons/install", json!({"ticket": look["ticket"]})).await;
    mode(0o700);
    assert_eq!((&hud.addon("weather").await["version"], &hud.addon("weather").await["undo"]), (&json!("2"), &json!("1")));
}
