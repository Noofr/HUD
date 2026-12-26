use hud_core::features::feed::feed_url_ok;
use hud_core::modules::{list, lost_tiles, valid_layout, with_kept, Topics};
use serde_json::{json, Value};

const STATE: Topics = Topics { module: &["state", "feed"], web: &["state"] };

fn layout(cols: Vec<Value>) -> Value {
    json!({"v": 4, "head": 60, "cols": cols})
}

fn col(ids: &[&str]) -> Value {
    let mods: Vec<Value> = ids.iter().map(|i| json!({"id": i, "type": "clock", "h": 0.5})).collect();
    json!({"w": 0.5, "mods": mods})
}

#[test]
fn layout_rules() {
    assert!(valid_layout(&layout(vec![col(&["a", "b"])])));
    let many: Vec<String> = (0..17).map(|i| format!("m{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let mut bad = vec![
        json!(null),
        json!({"v": 3, "cols": [col(&["a"])]}),
        layout(vec![]),
        layout(["a", "b", "c", "d", "e", "f", "g"].iter().map(|i| col(&[*i])).collect()),
        layout(vec![col(&[])]),
        layout(vec![col(&many[..9])]),
        layout(vec![col(&many[..8]), col(&many[8..16]), col(&many[16..])]),
        layout(vec![col(&["a"]), col(&["a"])]),
        layout(vec![col(&["A"])]),
        layout(vec![col(&[&"x".repeat(41)])]),
    ];
    let big = json!({"x": "a".repeat(70_000)});
    for (key, value) in [("h", json!(0)), ("type", json!("../x")), ("opts", json!(1)), ("data", json!([])), ("data", big)] {
        let mut l = layout(vec![col(&["a"])]);
        l["cols"][0]["mods"][0][key] = value;
        bad.push(l);
    }
    for l in bad {
        assert!(!valid_layout(&l), "{}", l.to_string().chars().take(200).collect::<String>());
    }
}

#[test]
fn feed_urls() {
    let own = [5000, 5001];
    for ok in ["http://127.0.0.1:8080/x?y=1", "http://localhost", "http://[::1]:9000/", "http://localhost:3000#a"] {
        assert!(feed_url_ok(ok, &own), "{ok}");
    }
    for bad in [
        "", "https://127.0.0.1:8080", "file:///etc/passwd", "http://example.com", "http://127.0.0.1.evil.com",
        "http://localhost.evil.com", "http://localhost@evil.com", "http://evil.com@localhost", "http://127.0.0.1:80@evil.com",
        "http://2130706433", "http://0x7f000001", "http://0x7f.0.0.1", "http://127.1", "http://0177.0.0.1", "http://0.0.0.0:8080",
        "http://[::ffff:127.0.0.1]:8080", "http://localhost:+8080", "http://localhost:", "http://localhost:0", "http://localhost:65536",
        "http://localhost\\@evil.com", "http://local\thost", " http://localhost", "http://localhost:5000", "http://127.0.0.1:5001",
        "http://127.0.0.1:47821/api/state", "http://localhost:47822", "http://[::1]:47823", "http://127.0.0.1:47831", "http://127.0.0.1:047832",
    ] {
        assert!(!feed_url_ok(bad, &own), "{bad}");
    }
}

#[test]
fn bad_manifests_are_skipped_and_logged() {
    let d = tempfile::tempdir().unwrap();
    let (ui, custom, log) = (d.path().join("ui"), d.path().join("custom"), d.path().join("ui.log"));
    let put = |id: &str, m: Value| {
        std::fs::create_dir_all(custom.join(id)).unwrap();
        std::fs::write(custom.join(id).join("module.json"), m.to_string()).unwrap();
    };
    let base = |id: &str| {
        json!({"id": id, "name": "N", "entry": "index.html", "data": ["state"], "native": true,
            "options": [{"key": "mode", "label": "Show", "type": "select", "choices": ["a"]}]})
    };
    put("good", base("good"));
    let many: Vec<Value> = (0..21).map(|i| json!({"key": format!("k{i}"), "label": "K", "type": "text"})).collect();
    for (id, key, value) in [
        ("other", "id", json!("good")),
        ("noname", "name", json!("")),
        ("longname", "name", json!("n".repeat(61))),
        ("path", "entry", json!("../x.html")),
        ("notpage", "entry", json!("x.js")),
        ("topic", "data", json!(["token"])),
        ("kind", "options", json!([{"key": "k", "label": "K", "type": "code"}])),
        ("toomany", "options", json!(many)),
    ] {
        let mut m = base(id);
        m[key] = value;
        put(id, m);
    }
    let got = list(&ui, &custom, &STATE, &log);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((&got[0]["source"], &got[0]["url"]), (&json!("custom"), &json!("/modules/custom/good/index.html")));
    assert_eq!(got[0]["kind"], "frame");
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 8);
}

/// The reasons in the log, one for each manifest that is not used.
fn refused(manifests: &[Value]) -> (Vec<Value>, Vec<String>) {
    let d = tempfile::tempdir().unwrap();
    let (custom, log) = (d.path().join("custom"), d.path().join("ui.log"));
    for (i, m) in manifests.iter().enumerate() {
        let id = format!("m{i}");
        let mut whole = json!({"id": id, "name": "N", "entry": "index.html"});
        whole.as_object_mut().unwrap().extend(m.as_object().unwrap().clone());
        std::fs::create_dir_all(custom.join(&id)).unwrap();
        std::fs::write(custom.join(&id).join("module.json"), whole.to_string()).unwrap();
    }
    let got = list(d.path(), &custom, &STATE, &log);
    let why = std::fs::read_to_string(&log).unwrap_or_default();
    (got, why.lines().filter_map(|l| l.split_once("module ").map(|(_, w)| w.to_string())).collect())
}

#[test]
fn hosts_are_exact_public_names() {
    for bad in [
        json!(["*.a.com"]), json!(["a"]), json!(["1.2.3.4"]), json!(["[::1]"]), json!(["a.local"]), json!(["A.com"]), json!(["a.com:8443"]),
        json!(["https://a.com"]), json!(["a.com/x"]), json!(["a.com."]), json!([".a.com"]), json!(["a..com"]), json!(["-a.com"]), json!(["a.com", "a.com"]),
        json!(["a.0x7f"]), json!(["a.1"]), json!(["x.localhost"]), json!(["x.internal"]), json!(["pc.tail1234.ts.net"]), json!(["a_b.com"]), json!([7]), json!("a.com"),
        json!(["a1.com", "a2.com", "a3.com", "a4.com", "a5.com", "a6.com"]),
    ] {
        assert_eq!(refused(&[json!({"hosts": bad})]).1, ["m0: bad hosts"], "{bad}");
    }
    let (got, why) = refused(&[json!({"hosts": ["api.open-meteo.com", "xn--bcher-kva.example"], "data": ["state"]}), json!({"hosts": []}), json!({})]);
    assert!(why.is_empty(), "{why:?}");
    let short: Vec<_> = got.iter().map(|m| (&m["form"], &m["hosts"], &m["blocked"])).collect();
    assert_eq!(
        short,
        [
            (&json!("web"), &json!([]), &json!(["api.open-meteo.com", "xn--bcher-kva.example"])),
            (&json!("module"), &json!([]), &json!([])),
            (&json!("module"), &json!([]), &json!([])),
        ],
        "named is not approved"
    );
}

#[test]
fn a_module_that_names_websites_cannot_have_every_topic() {
    let (_, why) = refused(&[json!({"hosts": ["a.com"], "data": ["feed"]}), json!({"data": ["feed"]})]);
    assert_eq!(why, ["m0: bad data topics"]);
}

#[test]
fn an_addon_for_a_newer_hud_says_so() {
    let (_, why) = refused(&[json!({"api": 1}), json!({"api": 2}), json!({"api": "1"}), json!({"api": 0})]);
    assert_eq!(why, ["m1: needs a newer HUD", "m2: bad api", "m3: bad api"]);
}

#[test]
fn only_the_huds_own_folder_holds_page_modules() {
    let d = tempfile::tempdir().unwrap();
    let (ui, custom, log) = (d.path().join("ui"), d.path().join("custom"), d.path().join("ui.log"));
    let put = |dir: &std::path::Path, id: &str, m: Value| {
        std::fs::create_dir_all(dir.join(id)).unwrap();
        std::fs::write(dir.join(id).join("module.json"), m.to_string()).unwrap();
    };
    let page = |id: &str| json!({"id": id, "name": "N", "kind": "page", "entry": "module.js", "style": "module.css", "data": ["projects"]});
    put(&ui.join("modules"), "todo", page("todo"));
    put(&ui.join("modules"), "clock", json!({"id": "clock", "name": "N", "entry": "index.html"}));
    put(&ui.join("modules"), "odd", json!({"id": "odd", "name": "N", "kind": "page", "entry": "index.html"}));
    put(&custom, "sneaky", page("sneaky"));   // no frame can be made of a script
    put(&custom, "todo", json!({"id": "todo", "name": "N", "entry": "index.html"}));   // a built-in's id
    put(&custom, "mine", json!({"id": "mine", "name": "N", "kind": "page", "style": "x.css", "entry": "index.html"}));
    let got = list(&ui, &custom, &STATE, &log);
    let short: Vec<_> = got.iter().map(|m| (m["url"].as_str().unwrap(), m["kind"].as_str().unwrap(), m["style"].as_str())).collect();
    assert_eq!(
        short,
        [
            ("/modules/clock/index.html", "frame", None),
            ("/modules/todo/module.js", "page", Some("/modules/todo/module.css")),
            ("/modules/custom/mine/index.html", "frame", None),
        ]
    );
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 3);
}

#[test]
fn every_module_of_the_hud_is_listed() {
    let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui");
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("ui.log");
    let got = list(&ui, d.path(), &Topics { module: &["state", "system", "activity", "usage_series", "git", "feed"], web: &[] }, &log);
    assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "");
    let pages: Vec<_> = got.iter().filter(|m| m["kind"] == "page").filter_map(|m| m["id"].as_str()).collect();
    assert!(["brain", "music", "need", "resume", "todo", "vitals"].iter().all(|id| pages.contains(id)), "{pages:?}");
}

fn tile(id: &str, kind: &str) -> Value {
    json!({"id": id, "type": kind, "h": 0.5, "opts": {"city": "Lisbon"}, "data": {"n": 1}})
}

fn tiles(n: usize, name: &str) -> Vec<Value> {
    (0..n).map(|i| json!({"id": format!("{name}{i}"), "type": "clock", "h": 0.5})).collect()
}

fn board(cols: Vec<Vec<Value>>) -> Value {
    layout(cols.into_iter().map(|mods| json!({"w": 0.5, "mods": mods})).collect())
}

#[test]
fn a_dropped_addon_tile_goes_back_where_it_was() {
    let before = board(vec![tiles(2, "a"), vec![tile("weather-1", "weather"), tile("clock-9", "clock")]]);
    let after = board(vec![tiles(2, "a"), vec![tile("clock-9", "clock")]]);
    let kept = lost_tiles(&before, &after);
    assert_eq!(kept, [json!({"col": 1, "at": 0, "tile": tile("weather-1", "weather")})]);
    assert_eq!(with_kept(&after, &kept), (before.clone(), vec![]));
    assert_eq!(with_kept(&before, &kept), (before, vec![]), "a tile that is there is not added again");
}

#[test]
fn built_in_tiles_are_never_kept() {
    let before = board(vec![vec![tile("clock-9", "clock"), tile("music", "music"), tile("a", "usage-chart")], tiles(1, "b")]);
    assert_eq!(lost_tiles(&before, &board(vec![tiles(1, "b")])), Vec::<Value>::new());
}

#[test]
fn without_room_in_its_column_it_takes_the_first_one_with_room() {
    let kept = [json!({"col": 1, "at": 5, "tile": tile("weather-1", "weather")})];
    let (shown, waiting) = with_kept(&board(vec![tiles(3, "a"), tiles(8, "b")]), &kept);
    assert_eq!((shown["cols"][0]["mods"][3]["id"].as_str(), waiting.len()), (Some("weather-1"), 0));
    let (shown, waiting) = with_kept(&board(vec![tiles(3, "a")]), &kept);   // its column is gone
    assert_eq!((shown["cols"][0]["mods"][3]["id"].as_str(), waiting.len()), (Some("weather-1"), 0));
}

#[test]
fn with_sixteen_tiles_it_waits() {
    let full = board(vec![tiles(6, "a"), tiles(6, "b"), tiles(4, "c")]);
    let kept = vec![json!({"col": 0, "at": 0, "tile": tile("weather-1", "weather")})];
    assert_eq!(with_kept(&full, &kept), (full, kept));
}

#[test]
fn damaged_kept_entries_are_harmless() {
    let l = board(vec![tiles(1, "a")]);
    let bad = [json!(null), json!({"col": -1, "at": "x", "tile": {"id": "Bad Id"}}), json!({"tile": {"id": "x", "type": "../y", "h": 1}})];
    assert_eq!(with_kept(&l, &bad).0, l);
}

/// The page puts it on the screen as it is.
#[test]
fn a_description_that_is_no_text_is_left_out() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("custom");
    std::fs::create_dir_all(dir.join("odd")).unwrap();
    std::fs::write(dir.join("odd/module.json"), json!({"id": "odd", "name": "Odd", "entry": "index.html", "description": {"toString": 1}, "version": [2]}).to_string()).unwrap();
    let topics = hud_core::modules::Topics { module: &[], web: &[] };
    let list = hud_core::modules::list(tmp.path(), &dir, &topics, &tmp.path().join("log"));
    assert_eq!((list.len(), list[0].get("description"), list[0].get("version")), (1, None, None));
}
