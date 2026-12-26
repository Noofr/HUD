use hud_core::config::{Config, Ui};
use hud_core::settings_sync::{export, merge, settings_rev, stamp_local, SettingsStore, Stamp};
use serde_json::{json, Value};
use std::sync::{Arc, RwLock};

fn cfg(machine: &str) -> Config {
    let mut c = Config::defaults();
    c.sync.machine = machine.into();
    c
}

/// Change `bg_opacity` locally and stamp it at `now`.
fn set_bg(c: &mut Config, v: f64, now: f64) {
    let before = c.ui.clone();
    c.ui.bg_opacity = v;
    stamp_local(c, &before, now);
}

fn remote(key: &str, v: Value, t: Value, by: &str) -> Value {
    json!({"settings": {key: {"v": v, "t": t, "by": by}}})
}

#[test]
fn local_change_stamps_only_changed_synced_keys() {
    let mut c = cfg("Mac");
    let before = c.ui.clone();
    c.ui.bg_opacity = 0.5;
    c.ui.compact = true;
    stamp_local(&mut c, &before, 1000.0);
    assert_eq!(c.ui.stamps.keys().collect::<Vec<_>>(), ["bg_opacity"]);
    assert_eq!(
        c.ui.stamps["bg_opacity"],
        Stamp {
            t: 1000.0,
            by: "Mac".into(),
            keeps: false
        }
    );
}

#[test]
fn remote_newer_wins_older_loses() {
    let mut c = cfg("Mac");
    set_bg(&mut c, 0.5, 1000.0);
    assert_eq!(
        merge(
            &mut c,
            &remote("bg_opacity", json!(0.3), json!(1001.0), "PC")
        ),
        ["bg_opacity"]
    );
    assert_eq!(c.ui.bg_opacity, 0.3);

    let mut c = cfg("Mac");
    set_bg(&mut c, 0.5, 1000.0);
    assert!(merge(
        &mut c,
        &remote("bg_opacity", json!(0.3), json!(999.0), "PC")
    )
    .is_empty());
    assert_eq!(c.ui.bg_opacity, 0.5);
}

#[test]
fn equal_stamps_break_ties_by_machine_on_both_sides() {
    let (mut mac, mut pc) = (cfg("Mac"), cfg("PC"));
    set_bg(&mut mac, 0.5, 1000.0);
    set_bg(&mut pc, 0.3, 1000.0);
    let (mac_out, pc_out) = (export(&mac), export(&pc));
    assert_eq!(merge(&mut mac, &pc_out), ["bg_opacity"]);
    assert!(merge(&mut pc, &mac_out).is_empty());
    assert_eq!(mac.ui.bg_opacity, 0.3);
    assert_eq!(pc.ui.bg_opacity, 0.3);
}

#[test]
fn future_stamp_does_not_block_a_later_local_change() {
    let (mut mac, mut pc) = (cfg("Mac"), cfg("PC"));
    set_bg(&mut mac, 0.5, 1005.0); // Mac's clock runs 5 s ahead
    assert_eq!(merge(&mut pc, &export(&mac)), ["bg_opacity"]);
    set_bg(&mut pc, 0.2, 1002.0);
    assert_eq!(pc.ui.stamps["bg_opacity"].t, 1005.001);
    assert_eq!(merge(&mut mac, &export(&pc)), ["bg_opacity"]);
    assert_eq!(mac.ui.bg_opacity, 0.2);
}

#[test]
fn merge_skips_bad_entries() {
    let mut c = cfg("Mac");
    let ui_before = serde_json::to_value(&c.ui).unwrap();
    let bad = [
        remote("bg_opacity", json!(0.3), json!("x"), "PC"),
        remote("bg_opacity", json!(0.3), json!("NaN"), "PC"),
        remote("compact", json!(true), json!(2000.0), "PC"),
        remote("widget_pos", json!([0.1, 0.1]), json!(2000.0), "PC"),
        remote("bg_opacity", json!("abc"), json!(2000.0), "PC"),
    ];
    for r in &bad {
        assert!(merge(&mut c, r).is_empty(), "{r}");
    }
    assert_eq!(serde_json::to_value(&c.ui).unwrap(), ui_before);
    assert_eq!(
        merge(&mut c, &remote("bg_opacity", json!(7), json!(2000.0), "PC")),
        ["bg_opacity"]
    );
    assert_eq!(c.ui.bg_opacity, 1.0);
}

#[test]
fn settings_rev_grows_on_every_change() {
    let mut c = cfg("Mac");
    let r0 = settings_rev(&c.ui);
    set_bg(&mut c, 0.5, 1000.0);
    let r1 = settings_rev(&c.ui);
    assert!(r1 > r0);
    assert_eq!(
        merge(&mut c, &remote("buddies", json!(false), json!(500.0), "PC")),
        ["buddies"]
    );
    assert!(settings_rev(&c.ui) > r1);
}

#[test]
fn unknown_keys_survive_a_merge_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let mut c = cfg("Mac");
    c.ui.extra.insert("zzz".into(), json!(1));
    c.extra.insert("update".into(), json!({"channel": "x"}));
    c.save(&path).unwrap();
    let store = SettingsStore::new(Arc::new(RwLock::new(c)), path.clone());
    assert!(store.merge_remote(&remote("bg_opacity", json!(0.3), json!(1000.0), "PC")).unwrap());
    assert!(!store.merge_remote(&remote("bg_opacity", json!(0.3), json!(1000.0), "PC")).unwrap());
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["ui"]["zzz"], 1);
    assert!(saved.get("update").is_some());
    assert_eq!(saved["ui"]["sync_stamps"]["bg_opacity"]["by"], "PC");
    assert_eq!(Config::load(&path).config.ui.bg_opacity, 0.3);
    assert_eq!(store.export()["settings"]["bg_opacity"]["v"], 0.3);
    assert_eq!(store.rev(), 1000.0);
}

#[test]
fn layout_syncs_only_while_enabled_and_valid() {
    let good = json!({"v": 4, "cols": [{"w": 1, "mods": [{"id": "need", "type": "need", "h": 1}]}]});
    let mut mac = cfg("Mac");
    let before = mac.ui.clone();
    mac.ui.layout = Some(good.clone());
    stamp_local(&mut mac, &before, 1000.0);
    let out = export(&mac);
    assert_eq!(out["settings"]["layout"]["v"], good);

    let mut pc = cfg("PC");
    pc.ui.layout_sync = false;
    assert!(merge(&mut pc, &out).is_empty());
    pc.ui.layout_sync = true;
    assert!(merge(&mut pc, &remote("layout", json!({"v": 4}), json!(2000.0), "Mac")).is_empty());
    assert!(merge(&mut pc, &remote("layout", Value::Null, json!(2000.0), "Mac")).is_empty());
    assert_eq!(merge(&mut pc, &out), ["layout"]);
    assert_eq!(pc.ui.layout, Some(good));

    mac.ui.layout_sync = false;
    assert!(export(&mac)["settings"].get("layout").is_none());
    let before = mac.ui.clone();
    mac.ui.layout = None;
    stamp_local(&mut mac, &before, 3000.0);
    assert_eq!(mac.ui.stamps["layout"].t, 1000.0);
}

fn shared(mods: Value) -> Value {
    json!({"v": 4, "cols": [{"w": 1, "mods": mods}]})
}

/// A Mac whose shared layout has an add-on's tile, stamped at 1000.
fn mac_with_addon() -> Config {
    let mut mac = cfg("Mac");
    let before = mac.ui.clone();
    mac.ui.layout = Some(shared(json!([{"id": "need", "type": "need", "h": 1}, {"id": "w-1", "type": "weather", "h": 1, "data": {"n": 1}}])));
    stamp_local(&mut mac, &before, 1000.0);
    mac
}

fn shown_ids(c: &Config) -> Vec<String> {
    let l = c.ui.shown_layout().0.unwrap();
    let cols = l["cols"].as_array().unwrap().iter();
    cols.flat_map(|c| c["mods"].as_array().unwrap()).map(|m| m["id"].as_str().unwrap().into()).collect()
}

#[test]
fn an_older_hud_cannot_remove_an_addon_tile() {
    let mut mac = mac_with_addon();
    let from_pc = shared(json!([{"id": "clock", "type": "clock", "h": 1}, {"id": "need", "type": "need", "h": 1}]));
    assert_eq!(merge(&mut mac, &remote("layout", from_pc.clone(), json!(2000.0), "PC")), ["layout"]);
    assert_eq!(mac.ui.layout, Some(from_pc.clone()), "the shared layout is taken exactly as it came");
    assert_eq!(settings_rev(&mac.ui), 2000.0, "and so is its stamp: nothing new to send back");
    assert_eq!(export(&mac)["settings"]["layout"], json!({"v": from_pc, "t": 2000.0, "by": "PC"}));
    assert_eq!(shown_ids(&mac), ["clock", "w-1", "need"]);
}

#[test]
fn a_second_older_layout_keeps_what_was_kept() {
    let mut mac = mac_with_addon();
    for (t, id) in [(2000.0, "need"), (3000.0, "clock")] {
        merge(&mut mac, &remote("layout", shared(json!([{"id": id, "type": id, "h": 1}])), json!(t), "PC"));
    }
    assert_eq!(shown_ids(&mac), ["clock", "w-1"]);
}

#[test]
fn a_hud_that_keeps_addons_can_remove_one() {
    let mut mac = mac_with_addon();
    let ours = &export(&mac)["settings"]["layout"];
    assert_eq!((&ours["by"], &ours["keeps"]), (&json!("Mac"), &json!(true)), "we say that we are one");
    merge(&mut mac, &from_new(shared(json!([{"id": "need", "type": "need", "h": 1}])), 2000.0));
    assert_eq!(shown_ids(&mac), ["need"]);
}

/// A layout written by a HUD that keeps tiles.
fn from_new(layout: Value, t: f64) -> Value {
    let mut r = remote("layout", layout, json!(t), "Laptop");
    r["settings"]["layout"]["keeps"] = json!(true);
    r
}

#[test]
fn a_newer_hud_passes_an_older_ones_layout_on_as_such() {
    let mut laptop = mac_with_addon();
    merge(&mut laptop, &remote("layout", shared(json!([{"id": "need", "type": "need", "h": 1}])), json!(2000.0), "PC"));
    let mut mac = mac_with_addon();
    merge(&mut mac, &export(&laptop));
    assert_eq!(shown_ids(&mac), ["need", "w-1"], "the PC dropped it, not the laptop's user");
}

#[test]
fn a_kept_tile_that_was_shared_again_can_be_removed() {
    let mut mac = mac_with_addon();
    let whole = mac.ui.layout.clone().unwrap();
    let without = shared(json!([{"id": "need", "type": "need", "h": 1}]));
    merge(&mut mac, &remote("layout", without.clone(), json!(2000.0), "PC"));
    merge(&mut mac, &from_new(whole, 3000.0));
    merge(&mut mac, &from_new(without, 4000.0));
    assert_eq!(shown_ids(&mac), ["need"]);
}

#[test]
fn a_kept_tile_whose_id_was_given_away_waits() {
    let mut mac = mac_with_addon();
    merge(&mut mac, &remote("layout", shared(json!([{"id": "w-1", "type": "clock", "h": 1}])), json!(2000.0), "PC"));
    let (shown, waiting) = mac.ui.shown_layout();
    assert_eq!(shown, mac.ui.layout);
    assert_eq!((waiting.len(), &waiting[0]["tile"]["type"]), (1, &json!("weather")));
}

#[test]
fn kept_tiles_do_not_pile_up_without_end() {
    let mut mac = mac_with_addon();
    for n in 0..40 {
        let t = 2000.0 + f64::from(n) * 2.0;
        merge(&mut mac, &from_new(shared(json!([{"id": format!("x-{n}"), "type": "weather", "h": 1}])), t));
        merge(&mut mac, &remote("layout", shared(json!([{"id": "need", "type": "need", "h": 1}])), json!(t + 1.0), "PC"));
    }
    assert_eq!(mac.ui.kept_tiles.len(), 16);
    for n in 33..40 {
        assert!(mac.ui.kept_tiles.iter().any(|k| k["tile"]["id"] == format!("x-{n}")), "x-{n}: the newest stay");
    }
}

#[test]
fn kept_tiles_stay_on_this_machine_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let mut mac = mac_with_addon();
    merge(&mut mac, &remote("layout", shared(json!([{"id": "need", "type": "need", "h": 1}])), json!(2000.0), "PC"));
    assert!(!export(&mac).to_string().contains("weather"));
    mac.save(&path).unwrap();
    assert_eq!(shown_ids(&Config::load(&path).config), ["need", "w-1"]);
}

/// Else no other computer would hear of it, and each would show another layout for good.
#[test]
fn a_layout_that_is_shared_again_counts_from_when_it_was_made() {
    let mut mac = cfg("Mac");
    let mut change = |now: f64, f: &dyn Fn(&mut hud_core::config::Ui)| {
        let before = mac.ui.clone();
        f(&mut mac.ui);
        stamp_local(&mut mac, &before, now);
        export(&mac)["settings"]["layout"].clone()
    };
    let (one, two) = (shared(json!([{"id": "need", "type": "need", "h": 1}])), shared(json!([{"id": "clock", "type": "clock", "h": 1}])));
    change(1000.0, &|ui| ui.layout = Some(one.clone()));
    change(1500.0, &|ui| ui.layout_sync = false);
    assert_eq!(change(2000.0, &|ui| ui.layout = Some(two.clone())), Value::Null);
    let out = change(3000.0, &|ui| ui.layout_sync = true);
    assert_eq!((&out["v"], &out["t"]), (&two, &json!(2000.0)), "one made elsewhere since then is newer");
}

#[test]
fn what_cannot_be_saved_is_not_taken_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    std::fs::create_dir(&path).unwrap(); // no file can take its place
    let config = Arc::new(RwLock::new(cfg("Mac")));
    let store = SettingsStore::new(config.clone(), path.clone());
    let news = remote("bg_opacity", json!(0.3), json!(2000.0), "PC");
    assert!(store.merge_remote(&news).is_err());
    assert_eq!((config.read().unwrap().ui.bg_opacity, store.rev()), (Config::defaults().ui.bg_opacity, 0.0));
    std::fs::remove_dir(&path).unwrap();
    assert!(store.merge_remote(&news).unwrap(), "asked for again");
    assert_eq!(Config::load(&path).config.ui.bg_opacity, 0.3);
}

/// The other computers ask for the settings only when this number moves.
#[test]
fn sharing_the_layout_again_moves_what_the_others_go_by() {
    let dir = tempfile::tempdir().unwrap();
    let config = Arc::new(RwLock::new(cfg("Mac")));
    let store = SettingsStore::new(config.clone(), dir.path().join("config.json"));
    let change = |now: f64, f: &dyn Fn(&mut Ui)| {
        let mut c = config.write().unwrap();
        let before = c.ui.clone();
        f(&mut c.ui);
        stamp_local(&mut c, &before, now);
    };
    let one = shared(json!([{"id": "need", "type": "need", "h": 1}]));
    change(500.0, &|ui| ui.layout_sync = false);
    change(1000.0, &|ui| ui.layout = Some(one.clone()));
    let off = store.rev();
    change(2000.0, &|ui| ui.layout_sync = true);
    assert!(store.export()["settings"].get("layout").is_some());
    assert_ne!(store.rev(), off, "one never shared before");
    change(3000.0, &|ui| ui.layout_sync = false);
    let off = store.rev();
    change(4000.0, &|ui| ui.layout_sync = true);
    assert_ne!(store.rev(), off, "one that did not change meanwhile");
}

/// The layout came from a computer whose clock is ahead.
#[test]
fn a_layout_arranged_apart_is_newer_than_the_shared_one_it_was_made_from() {
    let mut mac = cfg("Mac");
    let (one, two) = (shared(json!([{"id": "need", "type": "need", "h": 1}])), shared(json!([{"id": "clock", "type": "clock", "h": 1}])));
    merge(&mut mac, &remote("layout", one, json!(4000.0), "PC"));
    for (now, f) in [
        (1000.0, &(|ui: &mut Ui| ui.layout_sync = false) as &dyn Fn(&mut Ui)),
        (2000.0, &|ui| ui.layout = Some(two.clone())),
        (3000.0, &|ui| ui.layout_sync = true),
    ] {
        let before = mac.ui.clone();
        f(&mut mac.ui);
        stamp_local(&mut mac, &before, now);
    }
    let out = &export(&mac)["settings"]["layout"];
    assert_eq!((&out["v"], &out["by"]), (&two, &json!("Mac")));
    assert!(out["t"].as_f64().unwrap() > 4000.0);
}
