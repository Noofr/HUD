use hud_core::config::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

fn json_in(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn broken_configs_are_backed_up_once_per_distinct_contents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    for (n, bytes) in [b"[".as_slice(), b"[]", b"\xff", b""].into_iter().enumerate() {
        fs::write(&path, bytes).unwrap();
        let backup = path.with_file_name(format!("config.broken-{}.json", n + 1));
        for _ in 0..2 {
            let loaded = Config::load(&path);
            assert!(!loaded.from_file);
            assert_eq!(loaded.backup.as_ref(), Some(&backup));
            assert!(backup.is_file());
            assert_eq!(fs::read(&backup).unwrap(), bytes);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 5);
    Config::defaults().save(&path).unwrap();
    assert!(Config::load(&path).from_file);
}

#[test]
fn failed_config_read_prevents_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::create_dir(&path).unwrap();
    let loaded = Config::load(&path);
    assert!(!loaded.from_file);
    assert!(loaded.backup.is_none());
    assert!(Config::defaults().save(&path).is_err());
    assert!(path.is_dir());
}

#[cfg(unix)]
#[test]
fn defaults_from_a_failed_read_cannot_replace_the_recovered_config() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let bytes = br#"{"ui":{"compact":true}}"#;
    fs::write(&path, bytes).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let loaded = Config::load(&path);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    if loaded.from_file {
        return; // A privileged test process could still read the file.
    }
    assert!(loaded.backup.is_none());
    assert!(loaded.config.save(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn failed_backup_blocks_save_through_a_symlink() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings");
    fs::create_dir(&settings).unwrap();
    let path = settings.join("config.json");
    let target = dir.path().join("actual.json");
    fs::write(&target, b"{").unwrap();
    symlink(&target, &path).unwrap();
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o500)).unwrap();
    if fs::write(settings.join("permission-probe"), b"").is_ok() {
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o700)).unwrap();
        return;
    }

    let loaded = Config::load(&path);
    let saved = loaded.config.save(&path);
    fs::set_permissions(&settings, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(loaded.backup.is_none());
    assert!(saved.is_err());
    assert!(path.is_symlink());
    assert_eq!(fs::read(&target).unwrap(), b"{");
}

#[test]
fn concurrent_private_writes_publish_only_complete_files() {
    use hud_core::private_file;
    use std::sync::Barrier;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("settings.json");
    let first = vec![b'a'; 128 * 1024];
    let second = vec![b'b'; 128 * 1024];
    private_file::write(&path, &first).unwrap();
    let start = Barrier::new(3);
    std::thread::scope(|scope| {
        for bytes in [&first, &second] {
            scope.spawn(|| {
                start.wait();
                for _ in 0..16 {
                    private_file::write(&path, bytes).unwrap();
                }
            });
        }
        start.wait();
        for _ in 0..32 {
            let current = fs::read(&path).unwrap();
            assert!(current == first || current == second);
        }
    });

    let parent = path.parent().unwrap();
    let directory_target = parent.join("directory");
    fs::create_dir(&directory_target).unwrap();
    assert!(private_file::write(&directory_target, &first).is_err());
    assert!(directory_target.is_dir());
    assert_eq!(fs::read_dir(parent).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn saves_through_symlinks_and_ignores_legacy_temp_links() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let target = dir.path().join("dotfiles/config.json");
    fs::create_dir(target.parent().unwrap()).unwrap();
    fs::write(&target, b"{}").unwrap();
    symlink("dotfiles/config.json", &path).unwrap();
    let unrelated = dir.path().join("unrelated");
    fs::write(&unrelated, b"unchanged").unwrap();
    symlink(&unrelated, path.with_extension("tmp")).unwrap();

    let mut config = Config::load(&path).config;
    config.ui.compact = true;
    config.save(&path).unwrap();
    assert!(path.is_symlink());
    assert!(Config::load(&target).config.ui.compact);
    assert_eq!(fs::read(&unrelated).unwrap(), b"unchanged");
}

#[cfg(unix)]
#[test]
fn hud_settings_backups_and_server_info_are_private() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::live(dir.path());
    fs::create_dir(&paths.data).unwrap();
    fs::set_permissions(&paths.data, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(&paths.config, b"{}").unwrap();
    fs::set_permissions(&paths.config, fs::Permissions::from_mode(0o644)).unwrap();

    assert!(Config::load(&paths.config).from_file);
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&paths.data), 0o700);
    assert_eq!(mode(&paths.config), 0o600);

    fs::write(&paths.config, b"{").unwrap();
    Config::load(&paths.config);
    assert_eq!(mode(&paths.data.join("config.broken-1.json")), 0o600);
    Config::defaults().save(&paths.config).unwrap();
    assert_eq!(mode(&paths.config), 0o600);

    hud_core::server_info::write(&paths.server_info, 1, "").unwrap();
    assert_eq!(mode(&paths.server_info), 0o600);

    fs::set_permissions(&paths.config, fs::Permissions::from_mode(0o644)).unwrap();
    prepare_dev_config(dir.path()).unwrap();
    assert_eq!(mode(&Paths::dev(dir.path()).config), 0o600);
}

#[test]
fn the_defaults_of_a_new_config() {
    let c = Config::defaults();
    assert_eq!(c.budgets.five_hour, 15_000_000.0);
    assert_eq!(c.budgets.week, 150_000_000.0);
    assert_eq!(
        (c.ui.on_top, c.ui.bg_opacity, c.ui.compact, c.ui.buddies, c.ui.effects),
        (false, 0.82, false, true, true)
    );
    assert_eq!(c.ui.dash_opacity, 0.64);
    assert_eq!(c.ui.view, "widget");
    assert!(c.ui.hidden.is_empty());
    assert_eq!(c.brain.folders, vec!["~/projects".to_string()]);
    assert_eq!(c.sync.machine, hud_core::machine::host_name());
    assert!(!c.sync.machine.is_empty() && !c.sync.machine.contains('.'));
}

#[test]
fn missing_file_is_created_with_defaults() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sub").join("config.json");
    let l = Config::load(&p);
    assert!(!l.from_file && l.fresh);
    assert!(p.exists());
    let l2 = Config::load(&p);
    assert!(l2.from_file && !l2.fresh);
}

/// The meter sends Claude Code's sign-in to Anthropic and the player loads covers from Spotify: a new user says yes first.
#[test]
fn a_new_user_is_asked_before_the_meter_and_the_music() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    for c in [Config::load(&p).config, Config::load(&p).config] {
        assert!(!c.plan_limits());
        assert_eq!(c.extra["media"]["player"], "none");
    }
    // whoever has a file from before keeps both
    fs::write(&p, "{}").unwrap();
    let c = Config::load(&p).config;
    assert!(c.plan_limits() && !c.extra.contains_key("media"));
    // a file that cannot be read may have said no
    for (text, on) in [("{not json", false), (r#"{"usage": {"plan_limits": false}}"#, false), (r#"{"usage": {"plan_limits": "off"}}"#, false), (r#"{"usage": {"plan_limits": true}}"#, true), (r#"{"usage": {}}"#, true)] {
        fs::write(&p, text).unwrap();
        assert_eq!(Config::load(&p).config.plan_limits(), on, "{text}");
    }
}

#[test]
fn bad_file_falls_back_without_writing() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, "{not json").unwrap();
    let l = Config::load(&p);
    assert!(!l.from_file);
    assert_eq!(l.config.ui.bg_opacity, 0.82);
    assert_eq!(fs::read_to_string(&p).unwrap(), "{not json");
}

/// PowerShell 5 and older Notepads begin a file with a byte order mark.
#[test]
fn a_file_with_a_byte_order_mark_is_read() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, "\u{feff}{\"ui\": {\"compact\": true}}").unwrap();
    let l = Config::load(&p);
    assert!(l.from_file && l.backup.is_none() && l.config.ui.compact);
    l.config.save(&p).unwrap();
    assert_eq!(json_in(&p)["ui"]["compact"], true);
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1, "nothing was broken");
}

#[test]
fn wrong_types_replaced_by_defaults() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(
        &p,
        r#"{"ui":{"bg_opacity":"x","dash_opacity":[1],"compact":3,"on_top":true,"hidden":[1]},
            "sync":{"peers":[{"host":"h","port":5},{"name":"x"},3]},
            "brain":{"folders":"nope"}}"#,
    )
    .unwrap();
    let c = Config::load(&p).config;
    assert_eq!(c.ui.bg_opacity, 0.82);
    assert_eq!(c.ui.dash_opacity, 0.64);
    assert!(!c.ui.compact);
    assert!(c.ui.on_top);
    assert!(c.ui.hidden.is_empty());
    assert!(c.ui.buddies);
    assert_eq!(c.sync.peers.len(), 2); // the host-less entry is kept; the bare `3` is not an object
    assert_eq!(c.sync.peers[0].host.as_deref(), Some("h"));
    assert_eq!(c.sync.peers[0].port, Some(5));
    assert_eq!(c.brain.folders, vec!["~/projects".to_string()]);
}

#[test]
fn a_kept_tile_that_is_not_an_object_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, r#"{"ui":{"kept_tiles":["weather",3,null]}}"#).unwrap();
    let mut c = Config::load(&p).config;
    assert!(c.ui.kept_tiles.is_empty());
    c.ui.take_layout(&serde_json::json!({"v": 4, "cols": []}));
}

#[test]
fn unknown_keys_survive_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, r#"{"budgets":{"_note":"n"},"sync":{"listen":"100.1.2.3"},"zzz":1}"#).unwrap();
    let c = Config::load(&p).config;
    assert_eq!(c.sync.listen.as_deref(), Some("100.1.2.3"));
    c.save(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["budgets"]["_note"], "n");
    assert_eq!(v["sync"]["listen"], "100.1.2.3");
    assert_eq!(v["zzz"], 1);
    let c2 = Config::load(&p).config;
    assert_eq!(c2.extra["zzz"], 1);
    assert_eq!(c2.budgets.extra["_note"], "n");
}

/// The HUD's own texts send people into this file while it runs, and it reads the file only when it starts.
#[test]
fn a_save_keeps_what_was_edited_in_the_file_meanwhile() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    let layout = |h: f64| json!({"v": 4, "cols": [{"w": 1, "mods": [{"id": "need", "type": "need", "h": h}]}]});
    fs::write(&p, json!({"sync": {"key": "short"}, "brain": {"folders": "~/code"}, "ui": {"layout": layout(1.0)}}).to_string()).unwrap();
    let mut c = Config::load(&p).config;
    c.save(&p).unwrap();
    let mut file = json_in(&p);
    assert_eq!(file["brain"]["folders"], "~/code", "not used, but not thrown away");
    file["sync"]["listen"] = json!("100.64.0.9");
    file["sync"]["allowed_cidrs"] = json!(["10.8.0.0/16"]);
    file["sync"].as_object_mut().unwrap().remove("key");
    file["budgets"]["week"] = json!(7);
    file["media"] = json!({"later": 1});
    file["ui"] = json!({"compact": true});
    fs::write(&p, file.to_string()).unwrap();

    c.apply_ui_changes(&json!({"view": "dashboard", "layout": layout(2.0)}));
    c.set_player("none");
    c.save(&p).unwrap();
    file["media"]["player"] = json!("none");
    file["ui"] = json!({"compact": true, "view": "dashboard", "layout": layout(2.0)});
    assert_eq!(json_in(&p), file);
}

#[test]
fn every_change_reaches_the_file_and_an_old_file_gets_all_settings() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, r#"{"ui": {"compact": true, "layout": {"v": 4, "cols": [{"w": 1, "mods": [{"id": "need", "type": "need", "h": 1}]}]}}, "update": {"token": "t"}}"#).unwrap();
    let mut c = Config::load(&p).config;
    let same = |c: &Config| assert_eq!(json_in(&p), serde_json::to_value(c).unwrap());
    c.save(&p).unwrap();
    same(&c);
    for compact in [false, true] {
        let mut next = c.clone();
        next.ui.compact = compact;
        next.save(&p).unwrap();
        same(&next);
        c = next;
    }
    c.apply_ui_changes(&json!({"layout": null}));
    c.extra.remove("update");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let _ = c.save(&p); // fails, unless this test may do everything
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }
    c.save(&p).unwrap();
    same(&c);
    fs::remove_file(&p).unwrap();
    c.save(&p).unwrap();
    same(&c);
}

#[test]
fn a_broken_file_that_was_repaired_meanwhile_is_not_replaced() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, r#"{"sync": {"key": "k""#).unwrap();
    let mut c = Config::load(&p).config;
    fs::write(&p, r#"{"sync": {"key": "k"}}"#).unwrap();
    c.ui.compact = true;
    c.save(&p).unwrap();
    assert_eq!(json_in(&p), json!({"sync": {"key": "k"}, "ui": {"compact": true}}));
}

#[test]
fn save_is_atomic() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    Config::defaults().save(&p).unwrap();
    assert!(p.exists());
    assert!(!d.path().join("config.tmp").exists());
}

#[test]
fn apply_ui_changes_validates() {
    let mut c = Config::defaults();
    c.apply_ui_changes(&json!({"bg_opacity": 7, "dash_opacity": -2, "hidden": (0..600).map(|i| i.to_string()).collect::<Vec<_>>(), "nope": 1, "compact": true}));
    assert_eq!(c.ui.bg_opacity, 1.0);
    assert_eq!(c.ui.dash_opacity, 0.0);
    assert_eq!(c.ui.hidden.len(), 500);
    assert!(c.ui.compact);
    c.apply_ui_changes(&json!({"dash_opacity": "0.3"}));
    assert_eq!(c.ui.dash_opacity, 0.3);
    assert_eq!(c.ui.bg_opacity, 1.0);
    assert!(!c.ui.extra.contains_key("nope"));
}

#[test]
fn key_never_in_debug() {
    let d = tempfile::tempdir().unwrap();
    let mut c = Config::defaults();
    c.sync.key = "s3cret".into();
    c.save(&d.path().join("config.json")).unwrap();
    let s = format!("{c:?}");
    assert!(!s.contains("s3cret"));
    assert!(s.contains("<hidden>"));
}

#[test]
fn dev_and_live_paths_differ() {
    let h = std::path::Path::new("/h");
    let (l, d) = (Paths::live(h), Paths::dev(h));
    assert_ne!(l.data, d.data);
    assert_ne!(l.config, d.config);
    assert_ne!(l.server_info, d.server_info);
    assert_ne!(l.ui_log, d.ui_log);
    assert_ne!(l.hud_log, d.hud_log);
    assert_ne!(l.local_port, d.local_port);
    assert_ne!(l.peer_port, d.peer_port);
    assert_eq!((l.local_port, l.peer_port, l.dev), (47821, 47822, false));
    assert_eq!((d.local_port, d.peer_port, d.dev), (47831, 47832, true));
}

/// An install from when it was called Claude HUD keeps its folder. A new folder counts once a HUD has run in it: somebody may
/// have made it by hand, after the README.
#[test]
fn the_settings_stay_in_the_folder_they_are_in() {
    for (now, before, of) in [(".hud-app", ".claude-hud", Paths::live as fn(&std::path::Path) -> Paths), (".hud-app-dev", ".claude-hud-dev", Paths::dev)] {
        let t = tempfile::tempdir().unwrap();
        let (h, now, before) = (t.path(), t.path().join(now), t.path().join(before));
        assert_eq!(of(h).data, now, "neither is there");
        fs::create_dir(&before).unwrap();
        assert_eq!(of(h).data, before);
        fs::create_dir_all(now.join("modules")).unwrap();
        fs::write(now.join("config.json"), "{}").unwrap();
        assert_eq!(of(h).data, before, "no HUD has run in the new one");
        fs::write(now.join("hud.lock"), "").unwrap();
        assert_eq!(of(h).data, now);
        fs::remove_dir(&before).unwrap();
        assert_eq!(of(h).data, now);
    }
}

#[test]
fn prepare_dev_config_copies_once() {
    let h = tempfile::tempdir().unwrap();
    let (l, d) = (Paths::live(h.path()), Paths::dev(h.path()));
    fs::create_dir_all(&l.data).unwrap();
    fs::write(&l.config, "one").unwrap();
    prepare_dev_config(h.path()).unwrap();
    assert_eq!(fs::read_to_string(&d.config).unwrap(), "one");
    fs::write(&l.config, "two").unwrap();
    prepare_dev_config(h.path()).unwrap();
    assert_eq!(fs::read_to_string(&d.config).unwrap(), "one");
}

#[test]
fn peer_omits_null_keys_and_keeps_extras() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, r#"{"sync":{"peers":[{"host":"a"},{"host":"b","port":9,"tag":"x"}]}}"#).unwrap();
    let c = Config::load(&p).config;
    c.save(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    let a = v["sync"]["peers"][0].as_object().unwrap();
    assert!(!a.contains_key("port") && !a.contains_key("name"));
    assert_eq!(v["sync"]["peers"][1]["tag"], "x");
    assert_eq!(v["sync"]["peers"][1]["port"], 9);
}

#[test]
fn load_clamps_and_caps() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    let hidden: Vec<String> = (0..600).map(|i| i.to_string()).collect();
    fs::write(&p, json!({"ui": {"bg_opacity": 3.5, "dash_opacity": -1, "hidden": hidden}}).to_string()).unwrap();
    let c = Config::load(&p).config;
    assert_eq!(c.ui.bg_opacity, 1.0);
    assert_eq!(c.ui.dash_opacity, 0.0);
    assert_eq!(c.ui.hidden.len(), 500);
}

#[test]
fn default_save_has_no_dev_peer() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    Config::defaults().save(&p).unwrap();
    assert!(!fs::read_to_string(&p).unwrap().contains("dev_peer"));
}

#[test]
fn malformed_known_peer_keys_survive_a_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    fs::write(&p, r#"{"sync":{"peers":[{"host":"h","name":5,"port":"9","tag":"x"}]}}"#).unwrap();
    let c = Config::load(&p).config;
    assert_eq!(c.sync.peers[0].name, None);
    assert_eq!(c.sync.peers[0].port, None);
    c.save(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["sync"]["peers"][0], json!({"host":"h","name":5,"port":"9","tag":"x"}));
}

#[test]
fn peers_without_a_usable_host_survive_and_are_ignored_by_sync() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    let peers = json!([{"name": "nohost"}, {"host": 7, "port": 3}, {"host": "ok", "port": 4}]);
    fs::write(&p, json!({"sync": {"peers": peers}}).to_string()).unwrap();
    let c = Config::load(&p).config;
    c.save(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["sync"]["peers"], peers);
    use hud_core::api::Peers;
    let s = hud_core::sync::PeerSync::new(&c.sync);
    assert_eq!(s.views().iter().map(|v| v.name.clone()).collect::<Vec<_>>(), ["ok"]);
}

#[test]
fn widget_pos_round_trips_and_bad_values_are_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let mut c = Config::defaults();
    assert_eq!(c.ui.widget_pos, None);
    assert!(serde_json::to_value(&c.ui).unwrap()["widget_pos"].is_null());
    c.apply_ui_changes(&json!({"widget_pos": [0.25, 0.75]}));
    c.save(&path).unwrap();
    assert_eq!(Config::load(&path).config.ui.widget_pos, Some([0.25, 0.75]));
    for bad in [json!("x"), json!([1]), json!([null, 1]), json!([1, "a"]), json!([1, 2, 3])] {
        fs::write(&path, json!({"ui": {"widget_pos": bad}}).to_string()).unwrap();
        let l = Config::load(&path).config;
        assert_eq!(l.ui.widget_pos, None, "{bad}");
        l.save(&path).unwrap();
        assert_eq!(json_in(&path)["ui"]["widget_pos"], bad);
    }
    c.apply_ui_changes(&json!({"widget_pos": "x"}));
    assert_eq!(c.ui.widget_pos, None);
}

#[test]
fn sync_stamps_round_trip_and_bad_entries_are_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let raw = json!({"ui": {"sync_stamps": {"on_top": {"t": 5.0, "by": "PC"}, "hidden": {"t": "x", "by": "PC"}}}});
    fs::write(&path, raw.to_string()).unwrap();
    let c = Config::load(&path).config;
    assert_eq!(c.ui.stamps.len(), 1);
    assert_eq!(c.ui.stamps["on_top"], hud_core::settings_sync::Stamp { t: 5.0, by: "PC".into(), keeps: false });
    c.save(&path).unwrap();
    let again = Config::load(&path).config;
    assert_eq!(again.ui.stamps, c.ui.stamps);
    assert_eq!(json_in(&path)["ui"]["sync_stamps"], raw["ui"]["sync_stamps"]);

    Config::defaults().save(&path).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert!(saved["ui"].get("sync_stamps").is_none());
}

#[test]
fn stamp_times_survive_a_save_and_reload_exactly() {
    // CI once read 1797242791.25762 back as 1797242791.2576199 without serde_json's float_roundtrip.
    let base = 1797242791.25762_f64.to_bits();
    let bad: Vec<String> = (0..200_000u64)
        .map(|i| f64::from_bits(base - 100_000 + i))
        .filter(|t| {
            let back: f64 = serde_json::from_str(&serde_json::to_string(t).unwrap()).unwrap();
            back.to_bits() != t.to_bits()
        })
        .map(|t| t.to_string())
        .collect();
    assert!(bad.is_empty(), "{} of 200000 drift, e.g. {:?}", bad.len(), &bad[..bad.len().min(3)]);
}

#[test]
fn permissions_parse_and_survive_save() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    let section = json!({
        "cards": [{"tool": "mcp__db__*", "kind": "shell", "fields": ["sql"], "mine": 1}, 7],
        "risky": [{"pattern": "drop", "label": "Drops data"}, {"pattern": 5}],
        "other": true
    });
    fs::write(&p, json!({"permissions": section}).to_string()).unwrap();
    let c = Config::load(&p).config;
    assert_eq!((c.permissions.cards.len(), c.permissions.risky.len()), (1, 1));
    assert_eq!(c.permissions.cards[0].fields, vec!["sql".to_string()]);
    assert_eq!(c.permissions.cards[0].title, None);
    c.save(&p).unwrap();
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["permissions"], section);
}

#[test]
fn layout_keys_default_filter_and_round_trip() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("config.json");
    // An invalid saved layout is kept as written, but not used.
    fs::write(&p, r#"{"ui":{"layout":{"v":9},"widget_sections":["usage","x","now","usage"]}}"#).unwrap();
    let mut c = Config::load(&p).config;
    assert!(c.ui.layout.is_none() && c.ui.layout_sync);
    assert_eq!(c.ui.widget_sections, ["usage", "now"]);
    let saved = serde_json::to_value(&c).unwrap();
    assert_eq!(saved["ui"]["layout"], json!({"v": 9}));
    assert!(saved["ui"].get("layout_sync").is_none());

    let good = json!({"v": 4, "cols": [{"w": 1, "mods": [{"id": "need", "type": "need", "h": 1}]}]});
    c.apply_ui_changes(&json!({"layout": good, "layout_sync": false}));
    c.apply_ui_changes(&json!({"layout": {"v": 4, "cols": []}}));
    assert_eq!(c.ui.layout, Some(good.clone()));
    c.save(&p).unwrap();
    let mut c = Config::load(&p).config;
    assert_eq!((c.ui.layout.clone(), c.ui.layout_sync), (Some(good), false));
    c.apply_ui_changes(&json!({"layout": null}));
    assert!(serde_json::to_value(&c.ui).unwrap().get("layout").is_none());
}

#[test]
fn background_takes_only_known_styles() {
    let mut c = Config::defaults();
    assert_eq!(c.ui.background, "mesh");
    c.apply_ui_changes(&json!({"background": "cover"}));
    assert_eq!(c.ui.background, "cover");
    c.apply_ui_changes(&json!({"background": "topography"}));
    assert_eq!(c.ui.background, "cover");
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("config.json");
    fs::write(&p, r#"{"ui": {"background": "topography"}}"#).unwrap();
    assert_eq!(Config::load(&p).config.ui.background, "mesh");
}

#[test]
fn an_agent_is_on_until_the_user_switches_it_off() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("config.json");
    let mut c = Config::defaults();
    assert!(c.agent_on("codex"));
    c.set_agent("codex", false);
    c.save(&path).unwrap();
    let mut c = Config::load(&path).config;
    assert!(!c.agent_on("codex") && c.agent_on("claude"));
    c.set_agent("codex", true);
    assert!(c.agent_on("codex"));
    // what cannot be read is no yes to answer for it
    std::fs::write(&path, r#"{"agents": {"codex": {"on": "nope", "x": 1}, "claude": 3}}"#).unwrap();
    let mut c = Config::load(&path).config;
    assert!(!c.agent_on("codex"));
    c.set_agent("codex", true);
    c.set_agent("claude", false);
    c.save(&path).unwrap();
    assert_eq!(json_in(&path)["agents"], json!({"codex": {"on": true, "x": 1}, "claude": {"on": false}}));
}
