use hud_app::commands as cmd;
use hud_app::window::WindowLayer;
use hud_app::AppState;
use hud_core::view::{RegionKind, View};
use hud_core::{run, RunOptions, Started};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    covered: std::sync::atomic::AtomicBool,
}
impl Fake {
    fn log(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}
impl WindowLayer for Fake {
    fn apply(&self, region: RegionKind, topmost: bool) {
        self.calls.lock().unwrap().push(format!("apply({region:?},{topmost})"));
    }
    fn show(&self) {
        self.calls.lock().unwrap().push("show".into());
    }
    fn reapply_all(&self) {}
    fn typing(&self, on: bool) {
        self.calls.lock().unwrap().push(format!("typing({on})"));
    }
    fn covered(&self) -> bool {
        self.covered.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn reregion(&self, prev: Option<[f64; 2]>) {
        let what = match prev {
            Some(p) => format!("reregion(drag from {p:?})"),
            None => "reregion(exact)".into(),
        };
        self.calls.lock().unwrap().push(what);
    }
}

struct Rig {
    state: AppState,
    layer: Arc<Fake>,
    events: Arc<Mutex<Vec<String>>>,
    _home: tempfile::TempDir,
}

async fn rig(config: Option<&str>) -> Rig {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join(".hud-app-dev");
    std::fs::create_dir_all(&data).unwrap();
    if let Some(c) = config {
        std::fs::write(data.join("config.json"), c).unwrap();
    }
    let ui = home.path().join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("index.html"), "x").unwrap();
    let Started::Running(core) = run(RunOptions { dev: true, home: home.path().into(), ui_dir: ui, host: None }).await.unwrap() else {
        panic!("already running")
    };
    let layer = Arc::new(Fake::default());
    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = events.clone();
    let state = AppState::new(core, layer.clone(), Arc::new(move |v: View| ev.lock().unwrap().push(v.as_str().into())));
    Rig { state, layer, events, _home: home }
}

fn saved_view(r: &Rig) -> String {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&r.state.core.paths.config).unwrap_or("{}".into())).unwrap_or_default();
    v["ui"]["view"].as_str().unwrap_or("").to_string()
}

#[tokio::test]
async fn ready_shows_once() {
    let r = rig(None).await;
    cmd::ready(&r.state);
    cmd::ready(&r.state);
    assert_eq!(r.layer.log().iter().filter(|c| *c == "show").count(), 1);
}

#[tokio::test]
async fn typing_reaches_the_window_and_an_update_waits_for_it() {
    let r = rig(None).await;
    cmd::typing(&r.state, Some(true));
    cmd::typing(&r.state, Some(false));
    assert_eq!(r.layer.log(), ["typing(true)", "typing(false)"]);
    let before = r.state.last_touch_ms();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    cmd::typing(&r.state, None);
    assert!(r.state.last_touch_ms() > before);
    assert_eq!(r.layer.log().len(), 2, "still typing: nothing asks for the keyboard again");
    cmd::ready(&r.state); // the page came anew: none of its boxes is in use
    assert!(r.layer.log().ends_with(&["typing(false)".to_string(), "show".to_string()]));
}

#[tokio::test]
async fn request_and_done_apply_region_and_save() {
    let r = rig(Some(r#"{"ui":{"on_top":true,"view":"widget"}}"#)).await;
    cmd::init(&r.state);
    assert_eq!(r.layer.log().last().unwrap(), "apply(Widget,true)");
    cmd::request_view(&r.state, "dashboard").unwrap();
    assert!(r.layer.log().contains(&"apply(Full,false)".to_string()));
    assert_eq!(r.events.lock().unwrap().last().unwrap(), "opening");
    assert_eq!(cmd::view_state(&r.state), "opening");
    cmd::view_done(&r.state);
    assert_eq!(cmd::view_state(&r.state), "dashboard");
    assert_eq!(r.state.view_state(), View::Dashboard);
    assert_eq!(saved_view(&r), "dashboard");
    cmd::request_view(&r.state, "widget").unwrap();
    assert_eq!(r.events.lock().unwrap().last().unwrap(), "folding");
    assert_eq!(saved_view(&r), "dashboard", "saved only on settle");
    cmd::view_done(&r.state);
    assert_eq!(r.layer.log().last().unwrap(), "apply(Widget,true)");
    assert_eq!(saved_view(&r), "widget");
    assert!(cmd::request_view(&r.state, "bogus").is_err());
}

#[tokio::test]
async fn save_settings_validates_and_reapplies() {
    let r = rig(None).await;
    cmd::init(&r.state);
    let ui = cmd::save_settings(&r.state, serde_json::json!({"bg_opacity": 5})).unwrap();
    assert_eq!(ui["bg_opacity"], 1.0);
    assert_eq!(cmd::get_settings(&r.state)["bg_opacity"], 1.0);
    let ui = cmd::save_settings(&r.state, serde_json::json!({"dash_opacity": 0.4})).unwrap();
    assert_eq!(ui["dash_opacity"], 0.4);
    assert_eq!(cmd::get_settings(&r.state)["dash_opacity"], 0.4);
    let n = |r: &Rig| r.layer.log().len();
    let before = n(&r);
    cmd::save_settings(&r.state, serde_json::json!({"buddies": false})).unwrap();
    let plain = n(&r) - before; // set_on_top's own apply
    let before = n(&r);
    cmd::save_settings(&r.state, serde_json::json!({"compact": true})).unwrap();
    assert_eq!(n(&r) - before, plain + 1, "compact adds one region re-apply");
    assert!(r.layer.log().last().unwrap().starts_with("apply(Widget,"));
    cmd::save_settings(&r.state, serde_json::json!({"on_top": true})).unwrap();
    assert_eq!(r.layer.log().last().unwrap(), "apply(Widget,true)");
}

#[tokio::test]
async fn widget_rect_shape() {
    let r = rig(None).await;
    let v = cmd::widget_rect(&r.state);
    for k in ["x", "y", "w", "h", "gutter"] {
        assert!(v.get(k).is_some(), "missing {k}");
    }
    assert_eq!(v["gutter"], 24);
}

#[tokio::test]
async fn hud_log_appends_to_ui_log() {
    let r = rig(None).await;
    cmd::hud_log(&r.state, "boom");
    assert!(std::fs::read_to_string(&r.state.core.paths.ui_log).unwrap().contains("boom"));
}

#[tokio::test]
async fn start_view_from_config() {
    let r = rig(Some(r#"{"ui":{"view":"dashboard"}}"#)).await;
    assert_eq!(r.state.view_state(), View::Dashboard);
    cmd::init(&r.state);
    assert_eq!(r.layer.log().last().unwrap(), "apply(Full,false)");
}

#[tokio::test]
async fn save_settings_ignores_view_key() {
    let r = rig(None).await;
    let ui = cmd::save_settings(&r.state, serde_json::json!({"view": "dashboard"})).unwrap();
    assert_ne!(ui["view"], "dashboard");
    assert_eq!(r.state.view_state(), View::Widget);
}

#[tokio::test]
async fn save_failure_leaves_config_unchanged() {
    let r = rig(None).await;
    // a folder in the file's place cannot be replaced
    std::fs::remove_file(&r.state.core.paths.config).unwrap();
    std::fs::create_dir_all(r.state.core.paths.config.join("x")).unwrap();
    assert!(cmd::save_settings(&r.state, serde_json::json!({"bg_opacity": 0.3})).is_err());
    assert_ne!(cmd::get_settings(&r.state)["bg_opacity"], 0.3);
}

fn saved_json(r: &Rig) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(&r.state.core.paths.config).unwrap_or("{}".into())).unwrap_or_default()
}

#[tokio::test]
async fn move_widget_updates_rect_and_saves_only_on_end() {
    let r = rig(Some(r#"{"ui":{"view":"widget"}}"#)).await;
    cmd::init(&r.state);
    let before = std::fs::read_to_string(&r.state.core.paths.config).unwrap();
    let n = r.layer.log().len();
    let got = cmd::move_widget(&r.state, 100.0, 50.0, false, None).unwrap();
    assert_eq!(got["x"], 100.0);
    assert_eq!(got["y"], 50.0);
    let rect = cmd::widget_rect(&r.state);
    assert_eq!(rect["x"], 100.0);
    assert_eq!(rect["y"], 50.0);
    // while dragging, the region covers where the widget was (top-right default) and where it is now
    assert_eq!(r.layer.log()[n..], ["reregion(drag from [1.0, 0.0])".to_string()], "the region follows the move");
    assert_eq!(std::fs::read_to_string(&r.state.core.paths.config).unwrap(), before, "not saved while moving");
    // off-screen asks are clamped to the work area (the Fake is 1920 x 1080 CSS px)
    let got = cmd::move_widget(&r.state, 5000.0, -20.0, true, None).unwrap();
    assert_eq!(got["x"], 1920.0 - 424.0);
    assert_eq!(got["y"], 0.0);
    assert_eq!(saved_json(&r)["ui"]["widget_pos"], serde_json::json!([1.0, 0.0]));
    assert_eq!(r.layer.log().last().unwrap(), "reregion(exact)", "the end clips to exactly the widget");
    cmd::move_widget(&r.state, 748.0, 184.0, true, None).unwrap();
    // with the drag's start given, the region spans the start, not just the last move
    let n = r.layer.log().len();
    cmd::move_widget(&r.state, 800.0, 200.0, false, Some((1496.0, 0.0))).unwrap();
    assert_eq!(r.layer.log()[n..], ["reregion(drag from [1.0, 0.0])".to_string()]);
    assert_eq!(saved_json(&r)["ui"]["widget_pos"], serde_json::json!([0.5, 0.5]));
}

#[tokio::test]
async fn move_widget_ignored_outside_widget_view() {
    let r = rig(Some(r#"{"ui":{"view":"dashboard"}}"#)).await;
    cmd::init(&r.state);
    let n = r.layer.log().len();
    assert_eq!(cmd::move_widget(&r.state, 100.0, 50.0, true, None).unwrap(), serde_json::json!(false));
    assert_eq!(r.layer.log().len(), n);
    assert!(cmd::get_settings(&r.state)["widget_pos"].is_null());
    assert!(saved_json(&r)["ui"].get("widget_pos").is_none_or(|v| v.is_null()));
}

#[tokio::test]
async fn save_settings_stamps_synced_keys() {
    let r = rig(None).await;
    cmd::init(&r.state);
    let ui = cmd::save_settings(&r.state, serde_json::json!({"bg_opacity": 0.4, "compact": true})).unwrap();
    assert!(ui["sync_stamps"]["bg_opacity"]["by"].is_string(), "{ui}");
    assert!(ui["sync_stamps"]["bg_opacity"]["t"].as_f64().unwrap() > 1.0e9, "wall-clock seconds");
    assert!(ui["sync_stamps"].get("compact").is_none());
    assert_eq!(saved_json(&r)["ui"]["sync_stamps"], ui["sync_stamps"]);
}

#[tokio::test]
async fn follow_settings_applies_a_remote_pin() {
    let r = rig(Some(r#"{"ui":{"view":"widget","on_top":false}}"#)).await;
    cmd::init(&r.state);
    let n = r.layer.log().len();
    cmd::follow_settings(&r.state);
    assert_eq!(r.layer.log().len(), n, "nothing to follow");
    r.state.core.config.write().unwrap().ui.on_top = true; // what a remote win writes
    cmd::follow_settings(&r.state);
    assert_eq!(r.layer.log()[n..], ["apply(Widget,true)".to_string()]);
    cmd::follow_settings(&r.state);
    assert_eq!(r.layer.log().len(), n + 1, "applied once");
    assert!(!r.layer.log().contains(&"show".to_string()), "never shows or raises otherwise");
}

#[tokio::test]
async fn the_page_rests_once_the_window_stays_covered_and_wakes_at_once() {
    let r = rig(None).await;
    let cover = |on| r.layer.covered.store(on, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(cmd::look_covered(&r.state), None);
    cover(true);
    assert_eq!(cmd::look_covered(&r.state), None, "one look can catch a window flying past");
    assert!(!r.state.covered());
    assert_eq!(cmd::look_covered(&r.state), Some(true));
    assert!(r.state.covered());
    // a page that loaded meanwhile must hear it too
    assert_eq!((0..cmd::REMIND_LOOKS).filter_map(|_| cmd::look_covered(&r.state)).collect::<Vec<_>>(), [true]);
    cover(false);
    assert_eq!(cmd::look_covered(&r.state), Some(false));
    assert!(!r.state.covered());
    assert_eq!(cmd::look_covered(&r.state), None);
}
