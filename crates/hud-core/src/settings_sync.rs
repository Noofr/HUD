//! Settings sync between paired HUDs: last writer wins, per key, over the peer link.
//!
//! Each synced `ui` key carries a stamp `(t, by)` in `ui.sync_stamps`. A local change stamps the
//! key with `max(now, old_t + 0.001)` (a Lamport bump, so a peer's clock running ahead never makes
//! a later change lose); a remote entry wins iff its `(t, by)` is greater. Pull-only: each side
//! fetches `/peer/settings` when the other's `settings_rev` moves.

use crate::config::{Config, Ui};
use crate::modules::{is_back, lost_tiles, valid_layout};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

pub const SYNCED: [&str; 7] = ["bg_opacity", "dash_opacity", "hidden", "buddies", "on_top", "layout", "background"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Stamp {
    pub t: f64,
    pub by: String,
    /// The HUD that wrote this keeps tiles of modules it does not have (only said for `layout`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keeps: bool,
}

/// The JSON value of a synced key (`None` for any other key, or while there is no layout).
fn value_of(ui: &Ui, key: &str) -> Option<Value> {
    Some(match key {
        "bg_opacity" => json!(ui.bg_opacity),
        "dash_opacity" => json!(ui.dash_opacity),
        "hidden" => json!(ui.hidden),
        "buddies" => json!(ui.buddies),
        "on_top" => json!(ui.on_top),
        "layout" => ui.layout.clone()?,
        "background" => json!(ui.background),
        _ => return None,
    })
}

/// Whether `Config::apply_ui_changes` would take `v` for synced `key`.
fn accepted(key: &str, v: &Value) -> bool {
    match key {
        "bg_opacity" | "dash_opacity" => match v {
            Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
            Value::String(s) => s.trim().parse::<f64>().is_ok_and(f64::is_finite),
            Value::Bool(_) => true,
            _ => false,
        },
        "hidden" => v.is_array(),
        "buddies" | "on_top" => true,
        "layout" => valid_layout(v),
        "background" => v.as_str().is_some_and(|s| crate::config::BACKGROUNDS.contains(&s)),
        _ => false,
    }
}

/// Whether `key` takes part in sync on this machine (`layout` can be switched off).
fn shared(ui: &Ui, key: &str) -> bool {
    key != "layout" || ui.layout_sync
}

/// The stamp of a layout that is not shared: the open pages go by it, the other machines never see it.
const LAYOUT_HERE: &str = "layout_here";
/// The stamp of the tiles that are kept beside the shared layout, for the open pages as well.
const KEPT_HERE: &str = "kept_here";

/// Stamp every synced key whose value differs between `before` and `cfg.ui`.
pub fn stamp_local(cfg: &mut Config, before: &Ui, now: f64) {
    // Shared again: what was arranged here meanwhile counts from when that was done, or no other computer would hear of it.
    if !before.layout_sync && cfg.ui.layout_sync {
        if let Some(here) = cfg.ui.stamps.remove(LAYOUT_HERE) {
            if cfg.ui.stamps.get("layout").is_none_or(|s| here.t > s.t) {
                cfg.ui.stamps.insert("layout".into(), here);
            }
        }
    }
    for key in SYNCED.into_iter().chain([KEPT_HERE]) {
        let same = match key {
            KEPT_HERE => before.kept_tiles == cfg.ui.kept_tiles,
            _ => value_of(before, key) == value_of(&cfg.ui, key),
        };
        if same {
            continue;
        }
        let name = if key == KEPT_HERE || shared(&cfg.ui, key) { key } else { LAYOUT_HERE };
        // one arranged apart is newer than the shared one it was made from as well, whatever clock that came by
        let old_t = [name, key].iter().filter_map(|k| cfg.ui.stamps.get(*k)).map(|s| s.t).fold(0.0, f64::max);
        let stamp = Stamp {
            t: now.max(old_t + 0.001),
            by: cfg.sync.machine.clone(),
            keeps: key == "layout",
        };
        cfg.ui.stamps.insert(name.to_string(), stamp);
    }
}

/// `{"settings": {"<key>": {"v", "t", "by", "keeps"?}}}` for the stamped synced keys.
pub fn export(cfg: &Config) -> Value {
    let mut out = Map::new();
    for key in SYNCED.into_iter().filter(|k| shared(&cfg.ui, k)) {
        if let (Some(s), Some(v)) = (cfg.ui.stamps.get(key), value_of(&cfg.ui, key)) {
            let mut entry = json!({"v": v, "t": s.t, "by": s.by});
            if s.keeps {
                entry["keeps"] = json!(true);
            }
            out.insert(key.into(), entry);
        }
    }
    json!({ "settings": out })
}

/// Apply the remote entries that are newer than ours; returns the keys that won.
pub fn merge(cfg: &mut Config, remote: &Value) -> Vec<&'static str> {
    let Some(settings) = remote.get("settings").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut won = Vec::new();
    let mut changes = Map::new();
    let mut stamps = Vec::new();
    for key in SYNCED {
        if !shared(&cfg.ui, key) {
            continue;
        }
        let Some(e) = settings.get(key) else { continue };
        let Some(t) = e.get("t").and_then(Value::as_f64).filter(|t| t.is_finite()) else {
            continue;
        };
        let Some(by) = e.get("by").and_then(Value::as_str) else {
            continue;
        };
        let Some(v) = e.get("v").filter(|v| accepted(key, v)) else {
            continue;
        };
        let (lt, lby) = cfg
            .ui
            .stamps
            .get(key)
            .map_or((0.0, ""), |s| (s.t, s.by.as_str()));
        if t > lt || (t == lt && by > lby) {
            let keeps = e.get("keeps") == Some(&Value::Bool(true));
            if key == "layout" {
                keep_tiles(&mut cfg.ui, v, keeps);
            }
            won.push(key);
            changes.insert(key.into(), v.clone());
            stamps.push((key, Stamp { t, by: by.into(), keeps }));
        }
    }
    if !won.is_empty() {
        cfg.apply_ui_changes(&Value::Object(changes));
        for (key, s) in stamps {
            cfg.ui.stamps.insert(key.into(), s);
        }
    }
    won
}

/// A tile kept here needs its settings (at most 16 KB of data) in `config.json`, so there is an end to them.
const KEPT_MAX: usize = 16;

/// `layout` is about to replace ours. When its writer drops tiles it does not know (it does not say `keeps`), hold on to
/// those here, beside the shared layout. That one and its stamp stay exactly as they came, so two machines never
/// rewrite each other in turns.
fn keep_tiles(ui: &mut Ui, layout: &Value, keeps: bool) {
    if !keeps {
        let (shown, waiting) = ui.full_layout();
        ui.kept_tiles = shown.map(|s| lost_tiles(&s, layout)).unwrap_or_default();
        ui.kept_tiles.extend(waiting);
        ui.kept_tiles.truncate(KEPT_MAX);
    }
    ui.kept_tiles.retain(|k| !is_back(layout, k));
}

/// Moves whenever the layout changes, 0 if it never has: a save names the one it was made from.
pub fn layout_rev(ui: &Ui) -> f64 {
    ["layout", LAYOUT_HERE, KEPT_HERE].iter().filter_map(|k| ui.stamps.get(*k)).map(|s| s.t).sum()
}

/// Sum of all stamps' `t`: moves on every local stamp and every remote win.
pub fn settings_rev(ui: &Ui) -> f64 {
    ui.stamps.values().map(|s| s.t).sum()
}

/// The live config plus where it is saved; what the peer link reads and merges into.
pub struct SettingsStore {
    config: Arc<RwLock<Config>>,
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(config: Arc<RwLock<Config>>, path: PathBuf) -> SettingsStore {
        SettingsStore { config, path }
    }

    pub fn export(&self) -> Value {
        export(&self.config.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// What the other computers go by: moves with what `export` gives them, so also when the layout is shared again.
    pub fn rev(&self) -> f64 {
        let c = self.config.read().unwrap_or_else(|e| e.into_inner());
        SYNCED.iter().filter(|k| shared(&c.ui, k)).filter_map(|k| c.ui.stamps.get(*k)).map(|s| s.t).sum()
    }

    /// Whether the other computers' layout is taken here.
    pub fn layout_shared(&self) -> bool {
        self.config.read().unwrap_or_else(|e| e.into_inner()).ui.layout_sync
    }

    /// Merge under the write lock; saves the config only when something won. Returns whether it did. What cannot be
    /// saved is not taken over: it would be gone after the next start, and never asked for again.
    pub fn merge_remote(&self, remote: &Value) -> std::io::Result<bool> {
        let mut c = self.config.write().unwrap_or_else(|e| e.into_inner());
        let mut next = c.clone();
        if merge(&mut next, remote).is_empty() {
            return Ok(false);
        }
        next.save(&self.path)?;
        *c = next;
        Ok(true)
    }
}
