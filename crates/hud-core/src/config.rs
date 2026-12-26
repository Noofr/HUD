//! Config loading/validation/atomic save and live vs dev paths.

use crate::data_folder::data_folder;
use crate::modules::valid_layout;
use crate::private_file;
use crate::settings_sync::Stamp;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::{fmt, fs, io, path::{Path, PathBuf}};

#[derive(Debug, Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub config: PathBuf,
    pub server_info: PathBuf,
    pub ui_log: PathBuf,
    pub hud_log: PathBuf,
    pub local_port: u16,
    pub peer_port: u16,
    pub dev: bool,
}

impl Paths {
    /// The folder with the files that describe agents.
    pub fn agents(&self) -> PathBuf {
        self.data.join("agents")
    }

    fn at(data: PathBuf, local_port: u16, peer_port: u16, dev: bool) -> Paths {
        Paths {
            config: data.join("config.json"),
            server_info: data.join("server.json"),
            ui_log: data.join("ui.log"),
            hud_log: data.join("hud.log"),
            data,
            local_port,
            peer_port,
            dev,
        }
    }
    pub fn live(home: &Path) -> Paths {
        Paths::at(data_folder(home, false), 47821, 47822, false)
    }
    pub fn dev(home: &Path) -> Paths {
        Paths::at(data_folder(home, true), 47831, 47832, true)
    }
}

/// Copy the live config into the dev folder, only when the dev config is missing.
pub fn prepare_dev_config(home: &Path) -> io::Result<()> {
    let (live, dev) = (Paths::live(home), Paths::dev(home));
    if dev.config.exists() {
        return Ok(());
    }
    match fs::read(&live.config) {
        Ok(bytes) => match private_file::create(&dev.config, &bytes) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => result?,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(&dev.data)?,
        Err(e) => return Err(e),
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Budgets {
    pub five_hour: f64,
    pub week: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The background styles the UI draws; the first is the default.
pub const BACKGROUNDS: [&str; 3] = ["mesh", "blob", "cover"];

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Ui {
    pub on_top: bool,
    pub bg_opacity: f64,
    /// Fill of the dashboard's modules, 0 (clear) to 1 (solid).
    pub dash_opacity: f64,
    pub compact: bool,
    pub buddies: bool,
    pub effects: bool,
    /// The background style behind the modules (`BACKGROUNDS`).
    pub background: String,
    pub view: String,
    pub hidden: Vec<String>,
    /// Widget position as fractions of the free span (x, y); `None` is top-right.
    pub widget_pos: Option<[f64; 2]>,
    /// Module layout v4 (`modules::valid_layout`). An invalid saved one stays raw in `extra`, so a
    /// save writes it back unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Value>,
    /// Whether `layout` takes part in settings sync; itself never synced.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub layout_sync: bool,
    /// Tiles an older HUD dropped from the shared layout (`modules::lost_tiles`); never synced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_tiles: Vec<Value>,
    /// Add-ons removed on this machine: their tiles stay in the shared layout and are not shown here; never synced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_addons: Vec<String>,
    /// The small widget's sections, in order.
    #[serde(default = "default_sections")]
    pub widget_sections: Vec<String>,
    /// Last-writer-wins stamps of the synced keys (`settings_sync`).
    #[serde(rename = "sync_stamps", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub stamps: BTreeMap<String, Stamp>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Ui {
    /// The shared layout with the kept tiles in it, and the kept entries that wait for room.
    pub fn full_layout(&self) -> (Option<Value>, Vec<Value>) {
        match &self.layout {
            Some(l) => {
                let (shown, waiting) = crate::modules::with_kept(l, &self.kept_tiles);
                (Some(shown), waiting)
            }
            None => (None, self.kept_tiles.clone()),
        }
    }

    /// The layout to show: `full_layout` without the tiles of the add-ons removed here.
    pub fn shown_layout(&self) -> (Option<Value>, Vec<Value>) {
        let (full, mut waiting) = self.full_layout();
        waiting.retain(|k| !self.hidden_addons.iter().any(|a| k["tile"]["type"] == **a));
        (full.map(|l| crate::modules::without(&l, &self.hidden_addons)), waiting)
    }

    /// The user saved `layout`, made from what `shown_layout` gave: a kept tile is in it, or was removed by them. Only
    /// those that were waiting are still kept, and wait until they are added. Returns the layout to share, which has the
    /// hidden tiles too.
    pub fn take_layout(&mut self, layout: &Value) -> Value {
        let (full, mut waiting) = self.full_layout();
        self.hidden_addons.retain(|a| !crate::modules::has_type(layout, a));
        let (next, no_room) = match full.filter(|_| !layout.is_null()) {
            Some(full) => crate::modules::with_hidden(layout, &full, &self.hidden_addons),
            None => (layout.clone(), Vec::new()),
        };
        waiting.retain(|k| !crate::modules::is_back(&next, k));
        waiting.extend(no_room);
        for k in &mut waiting {
            k["wait"] = json!(true);
        }
        self.kept_tiles = waiting;
        next
    }
}

/// A known key (`name`, `host`, `port`) that did not parse stays as its raw JSON in `extra`, so a save writes
/// it back unchanged. Code that sets one of these fields must first remove the stale raw entry from `extra`,
/// or the saved object would carry the key twice.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Peer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `None` when the entry has no usable (string) host; such peers are kept but ignored by sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// SSH alias for "Continue" on this machine; `None` falls back to `host`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Peer {
    /// The name sync knows this peer by: its `name`, else its `host`.
    pub fn label(&self) -> Option<&str> {
        let host = self.host.as_deref().filter(|h| !h.is_empty())?;
        Some(self.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(host))
    }
}

/// A lowercase-named setting; `parse` is the only way in from text.
macro_rules! choice {
    ($name:ident { $first:ident = $first_s:literal, $($v:ident = $s:literal),+ }) => {
        #[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
        #[serde(rename_all = "lowercase")]
        pub enum $name {
            #[default]
            $first,
            $($v),+
        }
        impl $name {
            pub fn parse(s: &str) -> Option<$name> {
                match s {
                    $first_s => Some($name::$first),
                    $($s => Some($name::$v),)+
                    _ => None,
                }
            }
        }
    };
}
choice!(Mode { Terminal = "terminal", Editor = "editor" });
choice!(Term { Auto = "auto", Cmux = "cmux", Wmux = "wmux", Wt = "wt", Terminal = "terminal", Custom = "custom", Iterm = "iterm", Ghostty = "ghostty", Warp = "warp", Alacritty = "alacritty", Kitty = "kitty" });
choice!(Editor { Vscode = "vscode", Cursor = "cursor", Zed = "zed" });

/// How this machine opens another machine's session. A value that did not parse stays raw in
/// `extra` (the field holds the default), so a save writes it back unchanged.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Launch {
    pub mode: Mode,
    pub terminal: Term,
    /// Command template with `{cmd}` and optionally `{cwd}`.
    pub custom: String,
    pub editor: Editor,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Serialize for Launch {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = self.extra.clone();
        m.entry("mode").or_insert_with(|| json!(self.mode));
        m.entry("terminal").or_insert_with(|| json!(self.terminal));
        m.entry("custom").or_insert_with(|| json!(self.custom));
        m.entry("editor").or_insert_with(|| json!(self.editor));
        m.serialize(s)
    }
}

impl Launch {
    fn from_map(mut m: Map<String, Value>) -> Launch {
        fn take<T>(m: &mut Map<String, Value>, k: &str, parse: fn(&str) -> Option<T>) -> Option<T> {
            let v = m.get(k).and_then(Value::as_str).and_then(parse)?;
            m.remove(k);
            Some(v)
        }
        Launch {
            mode: take(&mut m, "mode", Mode::parse).unwrap_or_default(),
            terminal: take(&mut m, "terminal", Term::parse).unwrap_or_default(),
            custom: take(&mut m, "custom", |s| Some(s.to_string())).unwrap_or_default(),
            editor: take(&mut m, "editor", Editor::parse).unwrap_or_default(),
            extra: m,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct SyncCfg {
    pub machine: String,
    pub key: String,
    pub peers: Vec<Peer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dev_peer: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl fmt::Debug for SyncCfg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncCfg")
            .field("machine", &self.machine)
            .field("key", &"<hidden>")
            .field("peers", &self.peers)
            .field("listen", &self.listen)
            .field("dev_peer", &self.dev_peer)
            .field("extra", &self.extra)
            .finish()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Brain {
    pub folders: Vec<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// An override of the card for tools matching `tool` (`*` glob); see `perm_card`.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct CardRule {
    pub tool: String,
    pub kind: String,
    pub title: Option<String>,
    pub fields: Vec<String>,
}

/// An extra shell risk pattern (case-insensitive regex).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct RiskRule {
    pub pattern: String,
    pub label: String,
}

/// `cards` and `risky` are read-only views: a save writes back the raw values kept in `extra`,
/// so entries that did not parse are not lost.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Permissions {
    #[serde(skip_serializing)]
    pub cards: Vec<CardRule>,
    #[serde(skip_serializing)]
    pub risky: Vec<RiskRule>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The entries of a JSON array that parse; the others are skipped.
fn rules<T: serde::de::DeserializeOwned>(v: Option<&Value>) -> Vec<T> {
    let entries = v.and_then(Value::as_array).into_iter().flatten();
    entries
        .filter(|e| e.is_object())
        .filter_map(|e| serde_json::from_value(e.clone()).ok())
        .collect()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub budgets: Budgets,
    pub ui: Ui,
    pub sync: SyncCfg,
    pub brain: Brain,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub launch: Launch,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
    #[serde(skip)]
    unbacked_source: Option<PathBuf>,
    #[serde(skip)]
    written: Written,
}

/// The settings as they were when the file was last read or written, shared by all clones: a save writes what is
/// different now. `Null` when there was no file yet.
#[derive(Clone, Default)]
struct Written(Arc<Mutex<Value>>);

impl fmt::Debug for Written {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>") // the key is in it
    }
}

/// `now` without what `file` does not have, so that the next save adds it.
fn known(now: &Value, file: &Value) -> Value {
    match (now, file) {
        (Value::Object(now), Value::Object(file)) => now.iter().filter_map(|(k, v)| Some((k.clone(), known(v, file.get(k)?)))).collect(),
        _ => now.clone(),
    }
}

/// `file` with the changes from `old` to `new`. `depth` is 2: a file has sections, and those have settings, each one value.
/// shortcut: a list is one value too, so of two changes to `sync.peers` only ours stays; join them when somebody needs it.
fn patch(file: Value, old: &Value, new: &Value, depth: u8) -> Value {
    let (Value::Object(n), 1..) = (new, depth) else { return new.clone() };
    let mut f = match file {
        Value::Object(f) => f,
        _ => Map::new(),
    };
    f.retain(|k, _| n.contains_key(k) || old.get(k).is_none());
    for (k, v) in n.iter().filter(|(k, v)| old.get(k) != Some(v)) {
        let there = f.get_mut(k).map(Value::take).unwrap_or_default();
        f.insert(k.clone(), patch(there, &old[k], v, depth - 1));
    }
    Value::Object(f)
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: Config,
    pub from_file: bool,
    /// There was no file, and one was written.
    pub fresh: bool,
    pub backup: Option<PathBuf>,
}

fn parse_object(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Value>(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)) // some editors begin with that mark
        .ok()
        .filter(Value::is_object)
}

/// Resolve the final component even when a symlink points to a missing file.
fn config_target(path: &Path) -> io::Result<PathBuf> {
    let mut target = path.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&target) {
            Ok(m) if m.is_symlink() => target = target.with_file_name(fs::read_link(&target)?),
            Ok(_) => return Ok(target),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(target),
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many config symlinks"))
}

fn backup_broken(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    loop {
        let mut latest = 0_u64;
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(n) = name
                .to_str()
                .and_then(|s| s.strip_prefix("config.broken-"))
                .and_then(|s| s.strip_suffix(".json"))
                .filter(|s| !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse::<u64>().ok())
            else {
                continue;
            };
            latest = latest.max(n);
            let backup = path.with_file_name(name);
            if entry.file_type()?.is_file()
                && fs::read(&backup).is_ok_and(|existing| existing == bytes)
                && crate::platform::tighten(&backup).is_ok()
            {
                return Ok(backup);
            }
        }
        let n = latest
            .checked_add(1)
            .ok_or_else(|| io::Error::other("config backup numbers exhausted"))?;
        let backup = path.with_file_name(format!("config.broken-{n}.json"));
        match private_file::create(&backup, bytes) {
            Ok(()) => return Ok(backup),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_true(b: &bool) -> bool {
    *b
}
fn yes() -> bool {
    true
}

const WIDGET_SECTIONS: [&str; 5] = ["now", "next", "needs", "agents", "usage"];

fn default_sections() -> Vec<String> {
    WIDGET_SECTIONS.map(String::from).to_vec()
}

/// The known ids of a JSON array, first occurrence only; `None` when it is not an array.
fn sections_of(v: &Value) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for s in v.as_array()?.iter().filter_map(Value::as_str) {
        if WIDGET_SECTIONS.contains(&s) && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    Some(out)
}

const SECTIONS: [&str; 6] = ["budgets", "ui", "sync", "brain", "permissions", "launch"];

fn take_bool(m: &mut Map<String, Value>, k: &str, d: bool) -> bool {
    m.remove(k).and_then(|v| v.as_bool()).unwrap_or(d)
}
fn take_f64(m: &mut Map<String, Value>, k: &str, d: f64) -> f64 {
    m.remove(k).and_then(|v| v.as_f64()).unwrap_or(d)
}
fn take_string(m: &mut Map<String, Value>, k: &str, d: String) -> String {
    match m.remove(k) {
        Some(Value::String(s)) => s,
        _ => d,
    }
}
fn take_strings(m: &mut Map<String, Value>, k: &str, d: Vec<String>) -> Vec<String> {
    match m.remove(k) {
        Some(Value::Array(a)) if a.iter().all(Value::is_string) => {
            a.into_iter().filter_map(|v| v.as_str().map(String::from)).collect()
        }
        _ => d,
    }
}

fn section(root: &mut Map<String, Value>, k: &str) -> Map<String, Value> {
    match root.remove(k) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

impl Config {
    pub fn defaults() -> Config {
        let mut budget_extra = Map::new();
        budget_extra.insert(
            "_note".into(),
            json!("Estimates in weighted tokens (input + 5x output + 1.25x cache write + 0.1x cache read). Tune to your plan."),
        );
        Config {
            budgets: Budgets { five_hour: 15_000_000.0, week: 150_000_000.0, extra: budget_extra },
            ui: Ui {
                on_top: false,
                bg_opacity: 0.82,
                dash_opacity: 0.64,
                compact: false,
                buddies: true,
                effects: true,
                background: BACKGROUNDS[0].into(),
                view: "widget".into(),
                hidden: vec![],
                widget_pos: None,
                layout: None,
                layout_sync: true,
                kept_tiles: Vec::new(),
                hidden_addons: Vec::new(),
                widget_sections: default_sections(),
                stamps: BTreeMap::new(),
                extra: Map::new(),
            },
            sync: SyncCfg {
                machine: crate::machine::host_name(),
                key: String::new(),
                peers: vec![],
                listen: None,
                dev_peer: false,
                extra: Map::new(),
            },
            brain: Brain { folders: vec!["~/projects".into()], extra: Map::new() },
            permissions: Permissions::default(),
            launch: Launch::default(),
            extra: Map::new(),
            unbacked_source: None,
            written: Written::default(),
        }
    }

    /// Build from parsed JSON, field by field, keeping unknown keys.
    fn from_value(v: Value) -> Config {
        let mut c = Config::defaults();
        let Value::Object(mut root) = v else { return c };

        let mut b = section(&mut root, "budgets");
        c.budgets.five_hour = take_f64(&mut b, "five_hour", c.budgets.five_hour);
        c.budgets.week = take_f64(&mut b, "week", c.budgets.week);
        c.budgets.extra.extend(b);

        let mut u = section(&mut root, "ui");
        c.ui.on_top = take_bool(&mut u, "on_top", c.ui.on_top);
        c.ui.bg_opacity = take_f64(&mut u, "bg_opacity", c.ui.bg_opacity);
        c.ui.dash_opacity = take_f64(&mut u, "dash_opacity", c.ui.dash_opacity);
        c.ui.compact = take_bool(&mut u, "compact", c.ui.compact);
        c.ui.buddies = take_bool(&mut u, "buddies", c.ui.buddies);
        c.ui.effects = take_bool(&mut u, "effects", c.ui.effects);
        c.ui.background = take_string(&mut u, "background", c.ui.background);
        if !BACKGROUNDS.contains(&c.ui.background.as_str()) {
            c.ui.background = BACKGROUNDS[0].into();
        }
        c.ui.view = take_string(&mut u, "view", c.ui.view);
        c.ui.hidden = take_strings(&mut u, "hidden", c.ui.hidden);
        c.ui.bg_opacity = c.ui.bg_opacity.clamp(0.0, 1.0);
        c.ui.dash_opacity = c.ui.dash_opacity.clamp(0.0, 1.0);
        c.ui.hidden.truncate(500);
        c.ui.widget_pos = u.remove("widget_pos").as_ref().and_then(pos_of);
        if u.get("layout").is_some_and(valid_layout) {
            c.ui.layout = u.remove("layout");
        }
        c.ui.layout_sync = take_bool(&mut u, "layout_sync", true);
        if let Some(Value::Array(kept)) = u.remove("kept_tiles") {
            c.ui.kept_tiles = kept.into_iter().filter(Value::is_object).collect();
        }
        c.ui.hidden_addons = take_strings(&mut u, "hidden_addons", Vec::new());
        if let Some(s) = u.remove("widget_sections").as_ref().and_then(sections_of) {
            c.ui.widget_sections = s;
        }
        if let Some(Value::Object(st)) = u.remove("sync_stamps") {
            c.ui.stamps = st.into_iter().filter_map(|(k, v)| Some((k, stamp_of(&v)?))).collect();
        }
        c.ui.extra = u;

        let mut s = section(&mut root, "sync");
        c.sync.machine = take_string(&mut s, "machine", c.sync.machine);
        c.sync.key = take_string(&mut s, "key", c.sync.key);
        c.sync.dev_peer = take_bool(&mut s, "dev_peer", c.sync.dev_peer);
        if let Some(Value::String(l)) = s.remove("listen") {
            c.sync.listen = Some(l);
        }
        if let Some(Value::Array(peers)) = s.remove("peers") {
            c.sync.peers = peers
                .into_iter()
                .filter_map(|p| {
                    let o = p.as_object()?;
                    let mut extra = o.clone();
                    let host = o.get("host").and_then(Value::as_str).map(String::from);
                    if host.is_some() {
                        extra.remove("host");
                    }
                    // A known key that parses moves into its field; one that does not stays in `extra` so a save writes it back unchanged.
                    let name = o.get("name").and_then(Value::as_str).map(String::from);
                    let port = o.get("port").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok());
                    if name.is_some() {
                        extra.remove("name");
                    }
                    if port.is_some() {
                        extra.remove("port");
                    }
                    let ssh = o.get("ssh").and_then(Value::as_str).map(String::from);
                    if ssh.is_some() {
                        extra.remove("ssh");
                    }
                    Some(Peer { extra, host, name, port, ssh })
                })
                .collect();
        }
        c.sync.extra = s;

        let mut br = section(&mut root, "brain");
        c.brain.folders = take_strings(&mut br, "folders", c.brain.folders);
        c.brain.extra = br;

        let p = section(&mut root, "permissions");
        c.permissions.cards = rules(p.get("cards"));
        c.permissions.risky = rules(p.get("risky"));
        c.permissions.extra = p;

        c.launch = Launch::from_map(section(&mut root, "launch"));

        root.retain(|k, _| !SECTIONS.contains(&k.as_str()));
        c.extra = root;
        c
    }

    /// For a user who was not asked yet: nothing that sends Claude Code's sign-in away or loads from Spotify.
    fn unasked() -> Config {
        let mut c = Config::defaults();
        c.set_plan_limits(false);
        c.set_player("none");
        c
    }

    /// May the HUD ask Anthropic how much of the plan is used? It sends Claude Code's sign-in there. A file from before
    /// the setting existed means yes.
    pub fn plan_limits(&self) -> bool {
        self.extra.get("usage").and_then(|u| u.get("plan_limits")).is_none_or(|v| v == &Value::Bool(true))
    }

    pub fn set_plan_limits(&mut self, on: bool) {
        self.set_extra("usage", "plan_limits", on.into());
    }

    /// Does the user want to see this agent? Missing means yes.
    pub fn agent_on(&self, id: &str) -> bool {
        self.extra.get("agents").and_then(|a| a.get(id)?.get("on")).is_none_or(|v| v == &Value::Bool(true))
    }

    pub fn set_agent(&mut self, id: &str, on: bool) {
        let mut all = self.extra.get("agents").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
        if !all[id].is_object() {
            all[id] = json!({});
        }
        all[id]["on"] = on.into();
        self.extra.insert("agents".into(), all);
    }

    pub fn set_player(&mut self, player: &str) {
        self.set_extra("media", "player", player.into());
    }

    /// These are the settings in `file`, or those used because it could not be read (`Null`).
    fn read_from(self, file: &Value) -> Config {
        let now = serde_json::to_value(&self).unwrap_or_default();
        *self.written.0.lock().unwrap_or_else(|e| e.into_inner()) = known(&now, file);
        self
    }

    fn set_extra(&mut self, part: &str, key: &str, v: Value) {
        let part = self.extra.entry(part).or_insert_with(|| json!({}));
        if !part.is_object() {
            *part = json!({});
        }
        part[key] = v;
    }

    pub fn load(path: &Path) -> Loaded {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(parent) = parent {
            private_file::tighten(parent);
        }
        if path.file_name().is_some_and(|name| name == "config.json") {
            private_file::tighten(&path.with_extension("tmp"));
        }
        let fallback = |backup: Option<PathBuf>, broken: bool| Loaded {
            config: Config {
                unbacked_source: (broken && backup.is_none()).then(|| path.to_path_buf()),
                ..Config::unasked()
            }
            .read_from(&Value::Null),
            from_file: false,
            fresh: false,
            backup,
        };
        let Ok(target) = config_target(path) else {
            return fallback(None, true);
        };
        private_file::tighten(&target);
        match fs::read(&target) {
            Ok(bytes) => match parse_object(&bytes) {
                Some(value) => Loaded {
                    config: Config::from_value(value.clone()).read_from(&value),
                    from_file: true,
                    fresh: false,
                    backup: None,
                },
                None => fallback(backup_broken(path, &bytes).ok(), true),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut loaded = fallback(None, false);
                if let Ok(text) = serde_json::to_string_pretty(&loaded.config) {
                    loaded.fresh = private_file::create(&target, text.as_bytes()).is_ok();
                }
                if let Some(parent) = parent {
                    private_file::tighten(parent);
                }
                loaded
            }
            // A transient read error may still allow a byte-for-byte backup.
            Err(_) => fallback(
                fs::read(&target)
                    .ok()
                    .and_then(|bytes| backup_broken(path, &bytes).ok()),
                true,
            ),
        }
    }

    /// Write what changed here since the file was last read or written, atomically. All else in it stays: people edit it
    /// while the HUD runs. Any broken contents are preserved in a backup first.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let target = config_target(path)?;
        private_file::tighten(&target);
        let file = match fs::read(&target) {
            Ok(bytes) => match parse_object(&bytes) {
                None => {
                    backup_broken(path, &bytes)?;
                    None
                }
                Some(_) if self.unbacked_source.as_ref().is_some_and(|source| {
                    source == path || config_target(source).is_ok_and(|source_target| source_target == target)
                }) => {
                    return Err(io::Error::other("reload settings before saving after a failed config backup"));
                }
                file => file,
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let now = serde_json::to_value(self).map_err(io::Error::other)?;
        let mut written = self.written.0.lock().unwrap_or_else(|e| e.into_inner());
        let next = match file {
            Some(file) if !written.is_null() => patch(file, &written, &now, 2),
            _ => now.clone(),
        };
        let text = serde_json::to_string_pretty(&next).map_err(io::Error::other)?;
        private_file::write(&target, text.as_bytes())?;
        *written = now;
        Ok(())
    }

    /// Mirror of `Api.save_settings`: known `ui` keys only, converted to the default's type.
    pub fn apply_ui_changes(&mut self, changes: &Value) {
        let Some(m) = changes.as_object() else { return };
        let ui = &mut self.ui;
        let truthy = |v: &Value| match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        };
        let text = |v: &Value| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        for (k, v) in m {
            match k.as_str() {
                "on_top" => ui.on_top = truthy(v),
                "compact" => ui.compact = truthy(v),
                "buddies" => ui.buddies = truthy(v),
                "effects" => ui.effects = truthy(v),
                "bg_opacity" | "dash_opacity" => {
                    let n = match v {
                        Value::Number(n) => n.as_f64(),
                        Value::String(s) => s.trim().parse().ok(),
                        Value::Bool(b) => Some(f64::from(u8::from(*b))),
                        _ => None,
                    };
                    if let Some(n) = n.filter(|n| n.is_finite()) {
                        if k == "bg_opacity" {
                            ui.bg_opacity = n;
                        } else {
                            ui.dash_opacity = n;
                        }
                    }
                }
                "background" if BACKGROUNDS.contains(&text(v).as_str()) => ui.background = text(v),
                "view" => ui.view = text(v),
                "widget_pos" => ui.widget_pos = pos_of(v),
                "layout" if v.is_null() || valid_layout(v) => {
                    ui.extra.remove("layout");
                    ui.layout = (!v.is_null()).then(|| v.clone());
                }
                "layout_sync" => ui.layout_sync = truthy(v),
                "widget_sections" => {
                    if let Some(s) = sections_of(v) {
                        ui.widget_sections = s;
                    }
                }
                "hidden" => {
                    if let Value::Array(a) = v {
                        ui.hidden = a.iter().map(text).take(500).collect();
                    }
                }
                _ => {}
            }
        }
        ui.bg_opacity = ui.bg_opacity.clamp(0.0, 1.0);
        ui.dash_opacity = ui.dash_opacity.clamp(0.0, 1.0);
    }
}

/// `{"t": <finite number>, "by": <string>}`; anything else is `None`.
fn stamp_of(v: &Value) -> Option<Stamp> {
    let t = v.get("t")?.as_f64().filter(|t| t.is_finite())?;
    Some(Stamp { t, by: v.get("by")?.as_str()?.to_string(), keeps: v.get("keeps") == Some(&json!(true)) })
}

/// A two-number array of finite values, clamped to 0..=1; anything else is `None`.
fn pos_of(v: &Value) -> Option<[f64; 2]> {
    let [a, b] = v.as_array()?.as_slice() else { return None };
    let (a, b) = (a.as_f64()?, b.as_f64()?);
    (a.is_finite() && b.is_finite()).then(|| [a.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
}
