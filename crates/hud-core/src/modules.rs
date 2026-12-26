//! Custom and built-in frame modules: manifests and the layout check (see docs/modules.md).

use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_LAYOUT: usize = 64 * 1024;
const MAX_DATA: usize = 16 * 1024;
const MAX_MANIFEST: u64 = 64 * 1024;

/// `[a-z0-9_-]{1,40}`: instance ids, module types and module folder names.
pub fn valid_id(s: &str) -> bool {
    (1..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The "Layout JSON" shape and size rules; the page normalises the shares.
pub fn valid_layout(v: &Value) -> bool {
    let share = |v: &Value| v.as_f64().is_some_and(|n| n.is_finite() && n > 0.0);
    let object_or_absent = |v: Option<&Value>| v.is_none_or(Value::is_object);
    if v["v"].as_u64() != Some(4) {
        return false;
    }
    let Some(cols) = v["cols"].as_array().filter(|c| (1..=6).contains(&c.len())) else { return false };
    let mut ids = HashSet::new();
    for col in cols {
        let Some(mods) = col["mods"].as_array().filter(|m| (1..=8).contains(&m.len())) else { return false };
        if !share(&col["w"]) {
            return false;
        }
        for m in mods {
            let Some(id) = m["id"].as_str().filter(|s| valid_id(s)) else { return false };
            if !ids.insert(id)
                || !m["type"].as_str().is_some_and(valid_id)
                || !share(&m["h"])
                || !object_or_absent(m.get("opts"))
                || !object_or_absent(m.get("data"))
            {
                return false;
            }
        }
    }
    ids.len() <= 16 && v.to_string().len() <= MAX_LAYOUT
}

/// A copy of `layout` with instance `id`'s `data` replaced; `None` for an unknown id or data that
/// is not an object, is over 16 KB, or would push the layout over its own limit.
pub fn with_data(layout: &Value, id: &str, data: &Value) -> Option<Value> {
    if !data.is_object() || data.to_string().len() > MAX_DATA {
        return None;
    }
    let mut next = layout.clone();
    let m = next["cols"]
        .as_array_mut()?
        .iter_mut()
        .filter_map(|c| c["mods"].as_array_mut())
        .flatten()
        .find(|m| m["id"] == id)?;
    m["data"] = data.clone();
    valid_layout(&next).then_some(next)
}

// ---- tiles of modules another machine does not have ----

/// The module types that the oldest HUDs have themselves. Their dashboard drops every other tile from a layout, and the
/// next change made there would remove them on every machine.
const KNOWN_TO_THE_OLDEST: &[&str] = &[
    "need", "resume", "brain", "vitals", "todo", "music", "usage", "usage-chart", "agents", "activity", "git",
    "machines", "clock", "notes", "feed",
];

pub(crate) fn tiles(layout: &Value) -> impl Iterator<Item = &Value> {
    layout["cols"].as_array().into_iter().flatten().filter_map(|c| c["mods"].as_array()).flatten()
}

pub(crate) fn has_type(layout: &Value, kind: &str) -> bool {
    tiles(layout).any(|t| t["type"] == *kind)
}

fn has_tile(layout: &Value, tile: &Value) -> bool {
    tiles(layout).any(|t| t["id"] == tile["id"] && t["type"] == tile["type"])
}

pub(crate) fn has_id(layout: &Value, id: &str) -> bool {
    tiles(layout).any(|t| t["id"] == *id)
}

/// Whether the tile of a kept entry is in `layout`.
pub(crate) fn is_back(layout: &Value, kept: &Value) -> bool {
    has_tile(layout, &kept["tile"])
}

fn alone(tile: &Value) -> Value {
    json!({"v": 4, "cols": [{"w": 1, "mods": [tile]}]})
}

/// The tiles such a HUD dropped on the way from `before` to `after`, as `{col, at, tile}`.
pub fn lost_tiles(before: &Value, after: &Value) -> Vec<Value> {
    let mut lost = Vec::new();
    for (col, c) in before["cols"].as_array().into_iter().flatten().enumerate() {
        for (at, tile) in c["mods"].as_array().into_iter().flatten().enumerate() {
            let known = tile["type"].as_str().is_some_and(|t| KNOWN_TO_THE_OLDEST.contains(&t));
            if !known && !has_tile(after, tile) {
                lost.push(json!({"col": col, "at": at, "tile": tile}));
            }
        }
    }
    lost
}

/// `layout` with the kept tiles back where they were, else in the first column with room; and the entries that wait:
/// those without room, those whose id another tile has, and those already marked `wait`.
pub fn with_kept(layout: &Value, kept: &[Value]) -> (Value, Vec<Value>) {
    let (mut shown, mut waiting) = (layout.clone(), Vec::new());
    for k in kept {
        let tile = &k["tile"];
        if has_tile(&shown, tile) || !valid_layout(&alone(tile)) {
            continue;
        }
        let place = |n: &Value| n.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        let columns = shown["cols"].as_array().map_or(0, Vec::len);
        let placed = std::iter::once(place(&k["col"])).chain(0..columns).filter(|_| k["wait"] != true).find_map(|col| {
            let mut next = shown.clone();
            let mods = next["cols"].get_mut(col)?["mods"].as_array_mut()?;
            mods.insert(place(&k["at"]).min(mods.len()), tile.clone());
            valid_layout(&next).then_some(next)
        });
        match placed {
            Some(next) => shown = next,
            None => waiting.push(k.clone()),
        }
    }
    (shown, waiting)
}

fn is_one_of(tile: &Value, types: &[String]) -> bool {
    types.iter().any(|t| tile["type"] == **t)
}

/// `layout` without the tiles of these types, or as it is when they are all it has.
pub fn without(layout: &Value, hidden: &[String]) -> Value {
    let mut left = layout.clone();
    if let Some(cols) = left["cols"].as_array_mut() {
        for c in cols.iter_mut() {
            if let Some(mods) = c["mods"].as_array_mut() {
                mods.retain(|t| !is_one_of(t, hidden));
            }
        }
        cols.retain(|c| c["mods"].as_array().is_some_and(|m| !m.is_empty()));
        if cols.is_empty() {
            return layout.clone();
        }
    }
    left
}

/// `shown`, made from `without(full, hidden)`, with the hidden tiles back where they were; and those without room, as
/// kept entries.
pub fn with_hidden(shown: &Value, full: &Value, hidden: &[String]) -> (Value, Vec<Value>) {
    let (mut next, mut single) = (shown.clone(), Vec::new());
    for (col, c) in full["cols"].as_array().into_iter().flatten().enumerate() {
        let mods = c["mods"].as_array().map(Vec::as_slice).unwrap_or_default();
        let away: Vec<_> = mods.iter().enumerate().filter(|(_, t)| is_one_of(t, hidden) && !has_tile(shown, t)).collect();
        if away.len() == mods.len() {
            let mut whole = next.clone();
            if let Some(cols) = whole["cols"].as_array_mut() {
                cols.insert(col.min(cols.len()), c.clone());
            }
            if valid_layout(&whole) {
                next = whole;
                continue;
            }
        }
        single.extend(away.into_iter().map(|(at, tile)| json!({"col": col, "at": at, "tile": tile})));
    }
    with_kept(&next, &single)
}

/// `with_data` for a kept entry.
pub fn kept_with_data(kept: &Value, data: &Value) -> Option<Value> {
    let l = with_data(&alone(&kept["tile"]), kept["tile"]["id"].as_str()?, data)?;
    let mut next = kept.clone();
    next["tile"] = l["cols"][0]["mods"][0].clone();
    Some(next)
}

// ---- manifests ----

/// The custom modules folder: `modules.dir` (`~` expanded), else `<data dir>/modules`.
pub fn custom_dir(dir: Option<&str>, data: &Path) -> PathBuf {
    let Some(dir) = dir.filter(|d| !d.is_empty()) else { return data.join("modules") };
    match Path::new(dir).strip_prefix("~") {
        Ok(rest) => crate::machine::real_home().join(rest),
        Err(_) => data.join(dir),
    }
}

fn check_option(o: &Value, keys: &mut HashSet<String>) -> bool {
    let text = |k: &str| o[k].as_str().is_some_and(|s| !s.is_empty());
    let choices = || o["choices"].as_array().is_some_and(|c| !c.is_empty() && c.iter().all(Value::is_string));
    text("key")
        && text("label")
        && keys.insert(o["key"].as_str().unwrap_or_default().to_string())
        && match o["type"].as_str() {
            Some("text" | "number" | "toggle") => true,
            Some("select") => choices(),
            _ => false,
        }
}

/// How a module runs: as a part of the dashboard, or as a page of its own in a sandboxed frame. Only the HUD's own
/// folder can hold the first kind; what a manifest elsewhere says about it does not count.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Page,
    Frame,
}

/// The names of the topics that modules may ask for; `web`: those that one may have that names websites.
pub struct Topics<'a> {
    pub module: &'a [&'a str],
    pub web: &'a [&'a str],
}

/// Why a manifest made for a later HUD is refused.
pub(crate) const NEWER: &str = "needs a newer HUD";
/// The add-on format this HUD knows (`api` in `module.json`).
const API: u64 = 1;
const MAX_HOSTS: usize = 5;

/// The websites that a manifest names.
pub fn hosts(m: &Value) -> Vec<&str> {
    m["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn check_hosts(m: &Value) -> bool {
    let named = hosts(m);
    let list = m.get("hosts").is_none_or(|h| h.as_array().is_some_and(|a| a.len() == named.len()));
    let once: HashSet<_> = named.iter().collect();
    list && named.len() <= MAX_HOSTS && once.len() == named.len() && named.iter().all(|h| crate::addons::web::host_ok(h))
}

/// The reason `m`, read from folder `folder`, is not a usable manifest.
fn check_manifest(m: &Value, folder: &str, kind: Kind, topics: &Topics) -> Result<(), &'static str> {
    if !m.is_object() {
        return Err("not an object");
    }
    match m.get("api").map(Value::as_u64) {
        None | Some(Some(1..=API)) => {}
        Some(Some(n)) if n > API => return Err(NEWER),
        _ => return Err("bad api"),
    }
    if !valid_id(folder) || m["id"].as_str() != Some(folder) {
        return Err("id must match the folder name");
    }
    if !m["name"].as_str().is_some_and(|n| !n.trim().is_empty() && n.chars().count() <= 60) {
        return Err("bad name");
    }
    let plain = |e: &str, end: &str| {
        e.ends_with(end) && !e.starts_with('.') && e.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let end = if kind == Kind::Page { ".js" } else { ".html" };
    if !m["entry"].as_str().is_some_and(|e| plain(e, end)) {
        return Err("bad entry");
    }
    if kind == Kind::Page && !m.get("style").is_none_or(|s| s.as_str().is_some_and(|s| plain(s, ".css"))) {
        return Err("bad style");
    }
    if !check_hosts(m) {
        return Err("bad hosts");
    }
    let allowed = if hosts(m).is_empty() { topics.module } else { topics.web };
    // a page module takes its data from the page itself, which may see all of it
    let topic = |t: &Value| t.as_str().is_some_and(|t| kind == Kind::Page || allowed.contains(&t));
    if !m.get("data").is_none_or(|d| d.as_array().is_some_and(|a| a.iter().all(topic))) {
        return Err("bad data topics");
    }
    let mut keys = HashSet::new();
    let options = |o: &Value| o.as_array().is_some_and(|a| a.len() <= 20 && a.iter().all(|o| check_option(o, &mut keys)));
    if !m.get("options").is_none_or(options) {
        return Err("bad options");
    }
    Ok(())
}

/// Why an add-on with this manifest cannot be installed as `id`.
pub(crate) fn check_addon(m: &Value, id: &str, topics: &Topics) -> Result<(), &'static str> {
    check_manifest(m, id, Kind::Frame, topics)
}

pub(crate) fn read_manifest(folder: &Path) -> Option<Value> {
    let file = folder.join("module.json");
    std::fs::metadata(&file).ok().filter(|m| m.is_file() && m.len() <= MAX_MANIFEST)?;
    serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()
}

fn scan(dir: &Path, source: &str, url: &str, topics: &Topics, taken: &mut HashSet<String>, out: &mut Vec<Value>, log: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    for path in folders {
        let folder = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // A built-in "custom" would collide with the custom modules' URL.
        if folder.starts_with('.') || (folder == "custom" && source == "builtin") {
            continue;
        }
        let parsed = read_manifest(&path)
            .ok_or("no readable module.json")
            .and_then(|m| {
                let kind = if source == "builtin" && m["kind"] == "page" { Kind::Page } else { Kind::Frame };
                check_manifest(&m, &folder, kind, topics).map(|()| (m, kind))
            })
            .and_then(|m| if taken.insert(folder.clone()) { Ok(m) } else { Err("id of a built-in module") });
        match parsed {
            Ok((mut m, kind)) => {
                let style = m["style"].as_str().filter(|_| kind == Kind::Page).map(|s| format!("{url}{folder}/{s}"));
                m["kind"] = json!(if kind == Kind::Page { "page" } else { "frame" });
                m["source"] = json!(source);
                m["url"] = json!(format!("{url}{folder}/{}", m["entry"].as_str().unwrap_or_default()));
                if kind == Kind::Frame {
                    // what it names is not what the user approved: that is in the add-ons' own records
                    let named = hosts(&m).iter().map(|h| json!(h)).collect::<Vec<_>>();
                    m["form"] = json!(if named.is_empty() { "module" } else { "web" });
                    m["blocked"] = named.into();
                    m["hosts"] = json!([]);
                }
                if let Some(o) = m.as_object_mut() {
                    o.retain(|k, v| !["description", "version"].contains(&k.as_str()) || v.is_string()); // the page shows them
                    o.remove("style");
                    o.extend(style.map(|s| ("style".to_string(), json!(s))));
                }
                out.push(m);
            }
            Err(why) => crate::logs::append_capped(log, &format!("module {folder}: {why}")),
        }
    }
}

/// Every usable manifest: built-ins from `<ui_dir>/modules`, then the custom folder.
pub fn list(ui_dir: &Path, custom: &Path, topics: &Topics, log: &Path) -> Vec<Value> {
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    scan(&ui_dir.join("modules"), "builtin", "/modules/", topics, &mut taken, &mut out, log);
    scan(custom, "custom", "/modules/custom/", topics, &mut taken, &mut out, log);
    out
}
