//! The setup window's own addresses: how things stand, and each change with its undo.
use hud_core::api::{new_token, router, AppState};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths, Peer};
use hud_core::features::launch::Launcher;
use hud_core::features::setup::Host;
use hud_core::features::{all, Parts};
use hud_core::tracker::Tracker;
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// Where Antigravity writes.
const ANTIGRAVITY: &str = ".gemini/antigravity-cli/brain";

struct App {
    hook: PathBuf,
    login: AtomicBool,
    restarts: AtomicUsize,
    window: AtomicBool,
}

impl Host for App {
    fn hook(&self) -> Option<PathBuf> {
        Some(self.hook.clone())
    }
    fn login(&self) -> Option<bool> {
        Some(self.login.load(Ordering::SeqCst))
    }
    fn set_login(&self, on: bool) -> Result<(), String> {
        self.login.store(on, Ordering::SeqCst);
        Ok(())
    }
    fn restart(&self) -> Result<(), String> {
        self.restarts.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn quit(&self) -> Result<(), String> {
        Err("not in this test".into())
    }
    fn window(&self, open: bool) -> Result<(), String> {
        self.window.store(open, Ordering::SeqCst);
        Ok(())
    }
}

/// A machine with Claude Code and one terminal.
struct Programs;
impl Launcher for Programs {
    fn which(&self, name: &str) -> Option<PathBuf> {
        ["claude", "wt", "kitty", "codex"].contains(&name).then(|| PathBuf::from(name))
    }
    fn spawn(&self, _: &[String], _: &Path) -> io::Result<()> {
        Err(io::Error::other("not here"))
    }
    fn open(&self, _: &Path) -> io::Result<()> {
        Err(io::Error::other("not here"))
    }
    fn run(&self, _: &[String]) -> io::Result<String> {
        Err(io::Error::other("not here"))
    }
}

struct Hud {
    home: tempfile::TempDir,
    app: Arc<App>,
    state: Arc<AppState>,
    base: String,
}

impl Hud {
    async fn new() -> Hud {
        Hud::with(Config::defaults(), false).await
    }

    async fn with(cfg: Config, dev: bool) -> Hud {
        let home = tempfile::tempdir().unwrap();
        let hook = home.path().join("app").join("hud-hook");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "").unwrap();
        let app = Arc::new(App { hook, login: AtomicBool::new(true), restarts: AtomicUsize::new(0), window: AtomicBool::new(false) });
        let paths = if dev { Paths::dev(home.path()) } else { Paths::live(home.path()) };
        cfg.save(&paths.config).unwrap();
        let state = Arc::new(AppState {
            tracker: Mutex::new(Tracker::new(home.path().join(".claude/projects"), None)),
            broker: Arc::new(Broker::new()),
            agents: Default::default(),
            config: Arc::new(RwLock::new(cfg)),
            peers: None,
            features: all(Parts {
                home: home.path().into(),
                launcher: Some(Arc::new(Programs)),
                host: Some(app.clone()),
                ..Default::default()
            }),
            wallpaper: Default::default(),
            limits: Default::default(),
            stop: Default::default(),
            token: new_token(),
            paths,
            ui_dir: home.path().join("ui"),
            clock: Arc::new(|| 1000.0),
        });
        for f in &state.features {
            f.start(&state, &state.stop.subscribe());
        }
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api/", l.local_addr().unwrap());
        let r = router(state.clone());
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
        Hud { home, app, state, base }
    }

    async fn look(&self) -> Value {
        let r = reqwest::Client::new().get(format!("{}setup", self.base)).header("x-hud-token", &self.state.token).send().await.unwrap();
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }

    async fn post(&self, what: &str, body: Value) -> (u16, Value) {
        let r = reqwest::Client::new().post(format!("{}setup/{what}", self.base)).header("x-hud-token", &self.state.token);
        let r = r.json(&body).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    async fn ok(&self, what: &str, body: Value) -> Value {
        let (status, v) = self.post(what, body).await;
        assert_eq!((status, &v["ok"]), (200, &json!(true)), "{what}: {v}");
        v
    }

    /// The error of a change that is refused; the settings file stays as it is.
    async fn refused(&self, what: &str, body: Value) -> String {
        let before = self.file();
        let (status, v) = self.post(what, body.clone()).await;
        assert_eq!((status, &v["ok"]), (400, &json!(false)), "{what} {body}: {v}");
        assert_eq!(self.file(), before, "{what} {body}");
        v["error"].as_str().unwrap().to_string()
    }

    fn file(&self) -> Value {
        serde_json::from_str(&std::fs::read_to_string(&self.state.paths.config).unwrap()).unwrap()
    }

    /// What the setup shows of one agent.
    async fn agent(&self, id: &str) -> Value {
        self.look().await["agents"].as_array().unwrap().iter().find(|a| a["id"] == id).unwrap().clone()
    }

    fn claude_settings(&self) -> PathBuf {
        self.home.path().join(".claude").join("settings.json")
    }

    fn folder(&self, name: &str) -> String {
        let p = self.home.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        p.to_string_lossy().into_owned()
    }
}

#[tokio::test]
async fn shows_how_things_stand_and_changes_nothing() {
    let hud = Hud::new().await;
    let before = hud.file();
    let v = hud.look().await;
    let [claude, codex, antigravity] = [0, 1, 2].map(|i| v["agents"][i].clone());
    let of = |a: &Value| json!([a["id"], a["name"], a["found"], a["sessions"], a["on"], a["answers"]]);
    assert_eq!(of(&claude), json!(["claude", "Claude", true, 0, true, "yes"]));
    assert_eq!(of(&codex), json!(["codex", "Codex", true, 0, true, "yes"]));
    assert_eq!(of(&antigravity), json!(["antigravity", "Antigravity", false, 0, true, "no"]));
    assert_eq!((&claude["hook"]["state"], &codex["hook"]["state"], &antigravity["hook"]), (&json!("off"), &json!("off"), &Value::Null));
    assert_eq!(claude["hook"]["file"], json!(hud.claude_settings().to_string_lossy()));
    assert_eq!(codex["hook"]["file"], json!(hud.home.path().join(".codex").join("hooks.json").to_string_lossy()));
    assert!(claude["hook"]["lines"].as_str().unwrap().contains("hud-hook"));
    assert!(codex["hook"]["lines"].as_str().unwrap().contains("--agent codex"));
    assert!(codex["hint"].as_str().unwrap().contains("trust") && claude["hint"].is_null());
    assert_eq!(v["login"], true);
    assert_eq!((&v["plan_limits"], &v["restart"]), (&json!(true), &json!(false)));
    assert_eq!(v["terminal"]["chosen"], "auto");
    assert!(!hud.claude_settings().exists());
    assert_eq!(hud.file(), before);
}

/// The HUD makes the folder itself when it adds the hook; only the agent writes logs.
#[tokio::test]
async fn an_agent_is_found_by_its_logs() {
    let hud = Hud::new().await;
    hud.folder(".gemini/antigravity-cli");
    assert_eq!(hud.agent("antigravity").await["found"], false);
    hud.folder(ANTIGRAVITY);
    assert_eq!(hud.agent("antigravity").await["found"], true);
}

#[tokio::test]
async fn an_agent_is_switched_off_and_on() {
    let hud = Hud::new().await;
    let ask = |agent: Option<&str>| hud.state.broker.add(match agent {
        Some(a) => json!({"tool_name": "Bash", "hud_agent": a}),
        None => json!({"tool_name": "Bash"}),
    });
    ask(None);
    ask(Some("codex"));
    hud.ok("save", json!({"agents": {"codex": false}})).await;
    assert_eq!((hud.agent("codex").await["on"].clone(), hud.agent("claude").await["on"].clone()), (json!(false), json!(true)));
    assert_eq!(hud.file()["agents"], json!({"codex": {"on": false}}));
    let left = hud.state.broker.pending();
    assert_eq!((left.len(), &left[0]["agent"]), (1, &json!("claude")), "its request goes back to it");
    hud.ok("save", json!({"agents": {"codex": true}})).await;
    assert_eq!(hud.agent("codex").await["on"], true);
    for bad in [json!({"somebody": true}), json!({"codex": "no"}), json!([]), json!({"codex": true, "x": false})] {
        hud.refused("save", json!({"agents": bad})).await;
    }
}

#[tokio::test]
async fn each_agent_gets_its_own_hook() {
    let hud = Hud::new().await;
    hud.ok("hook", json!({"agent": "codex", "on": true})).await;
    assert_eq!((&hud.agent("codex").await["hook"]["state"], &hud.agent("claude").await["hook"]["state"]), (&json!("on"), &json!("off")));
    assert!(!hud.claude_settings().exists());
    hud.ok("hook", json!({"agent": "claude", "on": true})).await;
    hud.ok("hook", json!({"agent": "codex", "on": false})).await;
    assert_eq!((&hud.agent("codex").await["hook"]["state"], &hud.agent("claude").await["hook"]["state"]), (&json!("off"), &json!("on")));
    for agent in [json!("antigravity"), json!("somebody"), json!(3), Value::Null] {
        hud.refused("hook", json!({"agent": agent, "on": true})).await;
    }
}

#[tokio::test]
async fn sends_what_the_pages_texts_name() {
    let hud = Hud::new().await;
    assert_eq!(hud.look().await["music"]["system_covers"], cfg!(windows));
    let code = hud.folder("code");
    hud.ok("save", json!({"folders": [code]})).await;
    assert_eq!(hud.look().await["folders"]["status"], json!(Path::new(&code).join("status")));
}

#[tokio::test]
async fn the_hook_goes_in_and_out_again() {
    let hud = Hud::new().await;
    let file = hud.claude_settings();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({"model": "opus", "hooks": {"PermissionRequest": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "other"}]}]}});
    std::fs::write(&file, theirs.to_string()).unwrap();
    let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap();

    let v = hud.ok("hook", json!({"on": true})).await;
    assert!(Path::new(v["backup"].as_str().unwrap()).is_file());
    assert_eq!(hud.agent("claude").await["hook"]["state"], "on");
    assert_eq!(read()["hooks"]["PermissionRequest"].as_array().unwrap().len(), 2);
    // a second click has nothing to do, so it leaves no second backup
    assert_eq!(hud.ok("hook", json!({"on": true})).await["backup"], Value::Null);

    hud.ok("hook", json!({"on": false})).await;
    assert_eq!((read(), &hud.agent("claude").await["hook"]["state"]), (theirs, &json!("off")));
}

#[tokio::test]
async fn settings_of_claude_that_cannot_be_read_are_left_alone() {
    let hud = Hud::new().await;
    let file = hud.claude_settings();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ \"model\": ").unwrap();
    assert_eq!(hud.agent("claude").await["hook"]["state"], "broken");
    for on in [true, false] {
        assert!(hud.refused("hook", json!({"on": on})).await.contains("not valid JSON"));
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ \"model\": ");
    assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "no backup of a change that was not made");
}

#[tokio::test]
async fn a_test_hud_never_touches_claudes_settings() {
    let hud = Hud::with(Config::defaults(), true).await;
    assert_eq!((&hud.agent("claude").await["hook"], &hud.agent("codex").await["hook"]), (&Value::Null, &Value::Null));
    hud.refused("hook", json!({"on": true})).await;
    hud.refused("hook", json!({"agent": "codex", "on": true})).await;
    assert!(!hud.claude_settings().exists());
}

#[tokio::test]
async fn saves_each_step_and_takes_it_back() {
    let hud = Hud::new().await;
    let before = hud.file();
    let was = hud.look().await;
    let code = hud.folder("code");
    for name in ["code/a", "code/b", "code/.hidden"] {
        hud.folder(name);
    }
    hud.ok("save", json!({"plan_limits": false})).await;
    hud.ok("save", json!({"folders": [code, code]})).await;
    hud.ok("save", json!({"player": "none"})).await;
    hud.ok("save", json!({"terminal": "kitty"})).await;
    hud.ok("save", json!({"look": {"dash_opacity": 1.0, "buddies": false}})).await;
    let file = hud.file();
    assert_eq!(file["usage"]["plan_limits"], false);
    assert_eq!(file["brain"]["folders"], json!([code]), "one folder once");
    assert_eq!((&file["media"]["player"], &file["launch"]["terminal"]), (&json!("none"), &json!("kitty")));
    assert_eq!((&file["ui"]["dash_opacity"], &file["ui"]["buddies"]), (&json!(1.0), &json!(false)));
    let now = hud.look().await;
    assert_eq!(now["folders"]["chosen"], json!([code]));
    assert_eq!(now["folders"]["found"], json!([{"path": code, "projects": 2}]));

    hud.ok("save", json!({
        "plan_limits": was["plan_limits"], "folders": was["folders"]["chosen"], "player": was["music"]["player"],
        "terminal": was["terminal"]["chosen"], "look": was["look"],
    })).await;
    let after = hud.file();
    for part in ["ui", "brain", "launch"] {
        let known = |v: &Value| { let mut v = v[part].clone(); v.as_object_mut().unwrap().remove("sync_stamps"); v };
        assert_eq!(known(&after), known(&before), "{part}");
    }
    assert_eq!(hud.look().await["restart"], false, "all as it was when the HUD started");
}

#[tokio::test]
async fn says_when_a_change_needs_a_restart() {
    let hud = Hud::new().await;
    hud.ok("save", json!({"plan_limits": false, "terminal": "kitty", "look": {"buddies": false}})).await;
    assert_eq!(hud.look().await["restart"], false);
    hud.ok("save", json!({"player": "none"})).await;
    assert_eq!(hud.look().await["restart"], true);
    hud.ok("restart", json!({})).await;
    assert_eq!(hud.app.restarts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn refuses_what_makes_no_sense() {
    let hud = Hud::new().await;
    let (home, file) = (hud.home.path().to_string_lossy().into_owned(), hud.folder("x") + "/file");
    std::fs::write(&file, "").unwrap();
    let root = Path::new(&home).ancestors().last().unwrap().to_string_lossy().into_owned();
    for folder in [home.as_str(), "~", root.as_str(), "relative/folder", "", "/nowhere/at/all", file.as_str()] {
        assert!(!hud.refused("save", json!({"folders": [folder]})).await.is_empty(), "{folder}");
    }
    for body in [
        json!({"folders": "x"}), json!({"folders": [1]}), json!({"plan_limits": "yes"}), json!({"player": "winamp"}),
        json!({"terminal": "xterm"}), json!({"terminal": "custom"}), json!({"look": {"dash_opacity": 2}}),
        json!({"look": {"buddies": "no"}}), json!({"look": {"background": "fog"}}), json!({"look": {"view": "dashboard"}}),
        json!({"sync": {"key": "x"}}), json!({"plan_limits": false, "nope": 1}), json!({}),
    ] {
        hud.refused("save", body).await;
    }
    for what in ["hook", "login"] {
        hud.refused(what, json!({"on": 1})).await;
        hud.refused(what, json!({})).await;
    }
}

#[tokio::test]
async fn start_at_login_goes_on_and_off() {
    let hud = Hud::new().await;
    hud.ok("login", json!({"on": false})).await;
    assert_eq!(hud.look().await["login"], false);
    hud.ok("login", json!({"on": true})).await;
    assert_eq!(hud.look().await["login"], true);
}

#[tokio::test]
async fn two_computers_pair_with_each_others_code() {
    let named = |name: &str, host: &str| {
        let mut c = Config::defaults();
        (c.sync.machine, c.sync.listen) = (name.into(), Some(host.into()));
        c
    };
    let (a, b) = (Hud::with(named("desk", "100.64.0.1"), false).await, Hud::with(named("lap", "100.64.0.2"), false).await);
    assert_eq!(a.look().await["pairing"], json!({"name": "desk", "address": "100.64.0.1", "on": false, "others": []}));

    let from_a = a.ok("code", json!({})).await["code"].as_str().unwrap().to_string();
    let key = a.file()["sync"]["key"].as_str().unwrap().to_string();
    assert_eq!((key.len(), from_a.contains(&key)), (64, true));
    assert_eq!(a.ok("code", json!({})).await["code"], json!(from_a), "the key stays");
    assert!(!a.look().await.to_string().contains(&key), "only a click shows it");

    b.ok("pair", json!({"code": format!("  {from_a}\n")})).await;
    let from_b = b.ok("code", json!({})).await["code"].clone();
    a.ok("pair", json!({"code": from_b})).await;
    for (hud, other, host) in [(&a, "lap", "100.64.0.2"), (&b, "desk", "100.64.0.1")] {
        let v = hud.look().await;
        assert_eq!((&v["pairing"]["others"], &v["restart"]), (&json!([{"name": other, "host": host}]), &json!(true)));
        assert_eq!(hud.file()["sync"]["key"], json!(key));
    }
    // the same code again changes nothing
    a.ok("pair", json!({"code": from_b})).await;
    assert_eq!(a.look().await["pairing"]["others"].as_array().unwrap().len(), 1);

    a.ok("pair", json!({"forget": "lap"})).await;
    assert_eq!((&a.file()["sync"]["key"], &a.file()["sync"]["peers"]), (&json!(""), &json!([])));
    for hud in [&a, &b] {
        for log in [&hud.state.paths.hud_log, &hud.state.paths.ui_log] {
            assert!(!std::fs::read_to_string(log).unwrap_or_default().contains(&key));
        }
    }
}

#[tokio::test]
async fn the_setup_window_opens_and_closes() {
    let hud = Hud::new().await;
    for on in [true, false] {
        hud.ok("window", json!({"on": on})).await;
        assert_eq!(hud.app.window.load(Ordering::SeqCst), on);
    }
}

/// A choice over a value that this version does not know, and that the file therefore keeps as it is.
#[tokio::test]
async fn a_choice_replaces_a_value_from_another_version() {
    let hud = Hud::with(old(json!({
        "launch": {"terminal": "future"},
        "sync": {"machine": "desk", "listen": "100.64.0.1", "key": "k".repeat(64), "peers": [{"name": "lap", "host": "100.64.0.2", "port": "47822", "ssh": "lap"}]},
    })), false).await;
    hud.ok("save", json!({"terminal": "kitty"})).await;
    hud.ok("pair", json!({"code": format!("claude-hud|lap|100.64.0.2|47832|{}|paired", "k".repeat(64))})).await;
    let c = Config::load(&hud.state.paths.config).config;
    assert_eq!((json!(c.launch)["terminal"].clone(), c.sync.peers[0].port, c.sync.peers[0].ssh.as_deref()), (json!("kitty"), Some(47832), Some("lap")));
}

/// A `config.json` from before.
fn old(v: Value) -> Config {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("config.json"), v.to_string()).unwrap();
    Config::load(&tmp.path().join("config.json")).config
}

#[tokio::test]
async fn all_that_is_shown_can_be_put_back() {
    let many: Vec<String> = (0..25).map(|n| format!("/away/{n}")).collect();
    let mut cfg = old(json!({"brain": {"folders": many}, "media": {"player": "vlc"}, "launch": {"terminal": "wt"}}));
    cfg.ui.dash_opacity = 1.2; // a paired HUD may send that
    let hud = Hud::with(cfg, false).await;
    let was = hud.look().await;
    hud.ok("save", json!({"folders": [], "player": "auto", "terminal": "auto", "look": {"dash_opacity": 0.5}})).await;
    hud.ok("save", json!({
        "folders": was["folders"]["chosen"], "player": was["music"]["player"], "terminal": was["terminal"]["chosen"], "look": was["look"],
    })).await;
    let now = hud.look().await;
    for part in ["folders", "music", "terminal", "look", "restart"] {
        assert_eq!(now[part], was[part], "{part}");
    }
}

/// People copy it to begin with.
#[test]
fn the_example_file_sends_nothing_away_unasked() {
    let example: Value = serde_json::from_str(include_str!("../../../examples/config.json")).unwrap();
    assert_eq!((old(example.clone()).plan_limits(), &example["media"]["player"]), (false, &json!("none")));
}

/// The other HUD answers only addresses it was told of.
#[tokio::test]
async fn no_code_for_a_network_that_the_hud_would_turn_away() {
    let lan = |allowed: Value| old(json!({"sync": {"machine": "desk", "listen": "192.168.1.10", "allowed_cidrs": allowed}}));
    let hud = Hud::with(lan(json!([])), false).await;
    let why = hud.refused("code", json!({})).await;
    assert!(why.contains("sync.allowed_cidrs") && why.ends_with("then start the HUD again."), "{why}");
    Hud::with(lan(json!(["192.168.1.0/24"])), false).await.ok("code", json!({})).await;
}

#[tokio::test]
async fn a_folder_comes_back_even_while_its_disk_is_away() {
    let hud = Hud::new().await;
    let disk = hud.folder("disk");
    hud.ok("save", json!({"folders": [disk]})).await;
    hud.ok("save", json!({"folders": []})).await;
    std::fs::remove_dir(&disk).unwrap();
    hud.ok("save", json!({"folders": [disk]})).await;
    assert_eq!(hud.look().await["folders"]["missing"], json!([disk]));
}

/// A look into these folders makes macOS ask the user, who only opened a window.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn does_not_look_where_the_system_would_ask() {
    let hud = Hud::new().await;
    for p in ["Documents/a", "Documents/GitHub/b", "Desktop/c", "elsewhere/d"] {
        let cwd = hud.folder(p);
        let dir = hud.home.path().join(".claude/projects").join(p.replace('/', "-"));
        std::fs::create_dir_all(&dir).unwrap();
        let line = json!({"type": "user", "cwd": cwd, "sessionId": p, "timestamp": "2026-12-01T00:00:00Z", "message": {"role": "user", "content": "x"}});
        std::fs::write(dir.join(format!("{}.jsonl", p.replace('/', "-"))), format!("{line}\n")).unwrap();
    }
    hud_core::runtime::follow(&hud.state.tracker, 1000.0, || true);
    std::os::unix::fs::symlink(hud.home.path().join("Documents/GitHub"), hud.home.path().join("code")).unwrap();
    let v = hud.look().await;
    assert_eq!(v["agents"][0]["sessions"], 4);
    assert_eq!(v["folders"]["found"], json!([{"path": hud.folder("elsewhere"), "projects": 1}]));
}

/// One folder is one line, however it is written, and one that is gone is said to be.
#[tokio::test]
async fn folders_are_shown_as_they_were_written() {
    let hud = Hud::with(old(json!({"brain": {"folders": ["~/projects", "~/gone"]}})), false).await;
    hud.folder("projects/a");
    let v = hud.look().await;
    let status = hud.home.path().join("projects").join("status");
    assert_eq!(v["folders"], json!({"chosen": ["~/projects", "~/gone"], "found": [{"path": "~/projects", "projects": 1}], "missing": ["~/gone"], "status": status}));
}

/// Each shows its code before it has seen the other's.
#[tokio::test]
async fn two_computers_that_both_made_a_key_end_with_one() {
    let named = |name: &str, host: &str| {
        let mut c = Config::defaults();
        (c.sync.machine, c.sync.listen) = (name.into(), Some(host.into()));
        c
    };
    let (a, b) = (Hud::with(named("desk", "100.64.0.1"), false).await, Hud::with(named("lap", "100.64.0.2"), false).await);
    let (from_a, from_b) = (a.ok("code", json!({})).await["code"].clone(), b.ok("code", json!({})).await["code"].clone());
    a.ok("pair", json!({"code": from_b})).await;
    b.ok("pair", json!({"code": from_a})).await;
    assert_eq!(a.file()["sync"]["key"], b.file()["sync"]["key"]);
}

async fn code_of(hud: &Hud) -> Value {
    hud.ok("code", json!({})).await["code"].clone()
}

/// The third one has shown its own code before it saw the others'.
#[tokio::test]
async fn a_third_computer_takes_the_key_of_the_two() {
    let named = |name: &str, host: &str, key: &str| {
        let mut c = Config::defaults();
        (c.sync.machine, c.sync.listen, c.sync.key) = (name.into(), Some(host.into()), key.into());
        c
    };
    // its own key is the smaller one
    let a = Hud::with(named("desk", "100.64.0.1", &"b".repeat(64)), false).await;
    let b = Hud::with(named("lap", "100.64.0.2", ""), false).await;
    let c = Hud::with(named("mini", "100.64.0.3", &"a".repeat(64)), false).await;
    b.ok("pair", json!({"code": code_of(&a).await})).await;
    a.ok("pair", json!({"code": code_of(&b).await})).await;

    let early = code_of(&c).await;
    assert_eq!(a.refused("pair", json!({"code": early})).await, "Paste this computer's code into the new one first, then the new one's code here.");
    c.ok("pair", json!({"code": code_of(&a).await})).await;
    a.ok("pair", json!({"code": code_of(&c).await})).await;
    for hud in [&a, &b, &c] {
        assert_eq!(hud.file()["sync"]["key"], json!("b".repeat(64)));
    }
}

#[tokio::test]
async fn a_code_that_was_cut_off_is_refused() {
    let hud = Hud::new().await;
    let key = "k".repeat(64);
    for end in ["new", "paired"] {
        let code = format!("claude-hud|lap|100.64.0.2|47822|{key}|{end}");
        for cut in (code.find(&key).unwrap() + 20)..code.len() {
            assert!(hud.refused("pair", json!({"code": code[..cut]})).await.contains("not a pairing code"), "{}", &code[..cut]);
        }
    }
}

#[tokio::test]
async fn says_what_to_do_when_both_have_the_same_name() {
    let named = |host: &str| {
        let mut c = Config::defaults();
        (c.sync.machine, c.sync.listen) = ("desk".into(), Some(host.into()));
        c
    };
    let (a, b) = (Hud::with(named("100.64.0.1"), false).await, Hud::with(named("100.64.0.2"), false).await);
    let code = code_of(&a).await;
    assert!(a.refused("pair", json!({"code": code})).await.contains("own code"));
    let why = b.refused("pair", json!({"code": code})).await;
    assert!(why.contains("same name") && why.contains("`sync.machine`"), "{why}");
}

#[tokio::test]
async fn a_code_never_replaces_the_key_of_another_pairing() {
    let mut cfg = Config::defaults();
    (cfg.sync.machine, cfg.sync.listen, cfg.sync.key) = ("desk".into(), Some("100.64.0.1".into()), "k".repeat(64));
    cfg.sync.peers = vec![serde_json::from_value::<Peer>(json!({"name": "old", "host": "100.64.0.9"})).unwrap()];
    let hud = Hud::with(cfg, false).await;
    let code = |name: &str, host: &str, port: &str, key: &str| json!({"code": format!("claude-hud|{name}|{host}|{port}|{key}|new")});
    let other = "ab".repeat(32);
    assert!(hud.refused("pair", code("lap", "100.64.0.2", "47822", &other)).await.contains("into the new one first"));
    let theirs = format!("claude-hud|lap|100.64.0.2|47822|{other}|paired");
    assert!(hud.refused("pair", json!({"code": theirs})).await.contains("into the new one first"), "both are paired");
    let same = "k".repeat(64);
    for bad in [
        code("lap", "100.64.0.2", "0", &same), code("lap", "", "47822", &same), code("", "100.64.0.2", "47822", &same),
        code("lap", "a b", "47822", &same), code("lap", "x/y", "47822", &same), code("lap", "100.64.0.2", "47822", "short"),
        code("desk", "100.64.0.2", "47822", &same), code("lap", "100.64.0.1", "47822", &same),
        json!({"code": "hello"}), json!({"code": 5}), json!({"forget": "nobody"}), json!({}),
    ] {
        hud.refused("pair", bad).await;
    }
    for elsewhere in ["127.0.0.1", "::1", "0.0.0.0", "8.8.8.8", "192.168.1.11", "evil.example"] {
        let why = hud.refused("pair", code("lap", elsewhere, "47822", &same)).await;
        assert!(why.contains("sync.allowed_cidrs") || why.contains("not a pairing code"), "{elsewhere}: {why}");
    }
    hud.ok("pair", code("lap", "100.64.0.2", "47822", &same)).await;
    hud.ok("pair", json!({"forget": "lap"})).await;
    assert_eq!(hud.file()["sync"]["key"], json!(same), "another computer still uses it");
}

#[tokio::test]
async fn nothing_to_pair_with_without_an_address() {
    let mut cfg = Config::defaults();
    cfg.sync.listen = Some("127.0.0.1".into());
    let hud = Hud::with(cfg, false).await;
    assert_eq!(hud.look().await["pairing"]["address"], Value::Null);
    hud.refused("code", json!({})).await;
}

#[tokio::test]
async fn does_not_restart_while_claude_waits_for_an_answer() {
    let hud = Hud::new().await;
    let r = reqwest::Client::new().post(format!("{}permission", hud.base)).header("x-hud-token", &hud.state.token);
    let r = r.json(&json!({"session_id": "s", "tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "/x"}));
    let waiting = tokio::spawn(r.send());
    while hud.state.broker.pending().is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    hud.refused("restart", json!({})).await;
    assert_eq!(hud.app.restarts.load(Ordering::SeqCst), 0);
    waiting.abort();
}

#[tokio::test]
async fn without_the_app_its_steps_are_not_offered() {
    let mut hud = Hud::new().await;
    let state = Arc::get_mut(&mut hud.state);
    assert!(state.is_none(), "served, so a second one is made");
    let list = all(Parts { home: hud.home.path().into(), ..Default::default() });
    let f = list.iter().find(|f| f.actions().contains(&"setup/hook")).unwrap();
    let ask = hud_core::features::Ask { query: "", now: 0.0 };
    let hud_core::features::Body::Json(v) = f.read("setup", &ask, &hud.state).await.body else { panic!() };
    assert_eq!((&v["agents"][0]["hook"], &v["login"], &v["can_restart"]), (&Value::Null, &Value::Null, &json!(false)));
    for (what, body) in [("setup/hook", json!({"on": true})), ("setup/login", json!({"on": true})), ("setup/restart", json!({})), ("setup/quit", json!({})), ("setup/window", json!({"on": true}))] {
        assert_eq!(f.act(what, body.as_object().unwrap(), &hud.state).await.status, 400, "{what}");
    }
}
