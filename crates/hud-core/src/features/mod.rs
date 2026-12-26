//! What the HUD shows and does, one folder per feature. A new one is its folder, its `pub mod` and its line in [`all`].

pub mod activity;
pub mod brain;
pub mod feed;
pub mod git;
pub mod launch;
pub mod media;
pub mod projects;
pub mod sessions;
pub mod setup;
pub mod system;
pub mod usage;
pub mod wallpaper;

use crate::api::AppState;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// One thing a feature can send to the pages, answered at `/api/<path>`.
pub struct Topic {
    pub name: &'static str,
    pub path: &'static str,
    /// How often a module gets it.
    pub every: Duration,
    /// What a module gets of it (`?for=module`). `None`: only the HUD's own pages may have it.
    pub for_modules: Option<Form>,
    /// What a module gets that names websites (`?for=web`), since it could send it there. Never a prompt, title, task
    /// text, path or command.
    pub for_web: Option<Form>,
    /// Time between two reads for the live line (`live.rs`). `None`: not sent there.
    pub live: Option<Duration>,
    /// The same once its feature has told of a change by itself ([`Feature::news`]). `None`: as before.
    pub told: Option<Duration>,
    /// Is the second value, read so many seconds after the first, no news?
    pub same: fn(&Value, &Value, f64) -> bool,
}

impl Topic {
    pub const fn new(name: &'static str, path: &'static str, every: Duration) -> Topic {
        Topic { name, path, every, for_modules: None, for_web: None, live: None, told: None, same: live_same }
    }
}

/// Equal, leaving out the clock. A paired machine's times wobble with the network, so one that moved by less than two
/// seconds is the same time.
pub fn live_same(old: &Value, new: &Value, _secs: f64) -> bool {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            let same = |k: &str, x: &Value, y: &Value| match (k, x.as_f64(), y.as_f64()) {
                ("now", ..) => true,
                ("last_ts" | "started" | "created", Some(x), Some(y)) => (x - y).abs() < 2.0,
                _ => live_same(x, y, 0.0),
            };
            a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| same(k, x, y)))
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| live_same(x, y, 0.0)),
        _ => old == new,
    }
}

/// Two objects that differ in `keys` at most.
fn same_but(old: &Value, new: &Value, keys: &[&str]) -> bool {
    let (Some(a), Some(b)) = (old.as_object(), new.as_object()) else { return old == new };
    a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| x == y || keys.contains(&k.as_str())))
}

/// The part of a topic that modules get, and what the install screen calls it: "Can see …".
pub struct Form {
    pub about: &'static str,
    pub reduce: fn(Value) -> Value,
}

/// A topic that modules may have as it is.
const fn whole(about: &'static str) -> Option<Form> {
    const fn same(v: Value) -> Value {
        v
    }
    Some(Form { about, reduce: same })
}

/// What may leave of a value: all of it, or the fields named, also of each item of a list. What a feature adds later
/// stays out until it is named.
enum Keep {
    Whole,
    Only(&'static [(&'static str, Keep)]),
}

impl Keep {
    fn of(&self, v: &Value) -> Value {
        match (self, v) {
            (Keep::Whole, v) => v.clone(),
            (Keep::Only(_), Value::Array(a)) => a.iter().map(|v| self.of(v)).collect(),
            (Keep::Only(names), Value::Object(o)) => {
                names.iter().filter_map(|(name, keep)| Some((name.to_string(), keep.of(o.get(*name)?)))).collect::<Map<_, _>>().into()
            }
            _ => Value::Null,
        }
    }
}

/// What came with a request for a topic.
pub struct Ask<'a> {
    pub query: &'a str,
    pub now: f64,
}

impl Ask<'_> {
    pub fn get(&self, key: &str) -> Option<String> {
        crate::api::query_get(self.query, key)
    }
}

#[derive(Debug)]
pub enum Body {
    Json(Value),
    /// Content type and bytes.
    Bytes(String, Vec<u8>),
}

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Body,
}

impl Reply {
    pub fn json(status: u16, v: Value) -> Reply {
        Reply { status, body: Body::Json(v) }
    }
    pub fn not_found() -> Reply {
        Reply::json(404, json!({"error": "not found"}))
    }
    /// 200 with the value; 404 when this machine has none.
    pub fn found(v: Option<Value>) -> Reply {
        v.map_or_else(Reply::not_found, |v| Reply::json(200, v))
    }
}

/// Turns true when the HUD stops.
pub type Stop = watch::Receiver<bool>;

#[async_trait]
pub trait Feature: Send + Sync {
    fn topics(&self) -> &'static [Topic] {
        &[]
    }
    async fn read(&self, _topic: &str, _ask: &Ask<'_>, _core: &Arc<AppState>) -> Reply {
        Reply::not_found()
    }
    /// Moves when `topic` may have changed, where something can tell. The live line then reads it at once.
    fn news(&self, _topic: &str, _ask: &Ask<'_>, _core: &AppState) -> Option<watch::Receiver<u64>> {
        None
    }
    /// What the HUD's own pages may ask it to do: `POST /api/<action>`. Modules cannot reach these.
    fn actions(&self) -> &'static [&'static str] {
        &[]
    }
    async fn act(&self, _action: &str, _body: &Map<String, Value>, _core: &Arc<AppState>) -> Reply {
        Reply::not_found()
    }
    /// Starts the background work, which ends when `stop` turns true.
    fn start(&self, _core: &Arc<AppState>, _stop: &Stop) -> Vec<JoinHandle<()>> {
        Vec::new()
    }
}

/// Where an answer comes from: `path` is what follows `/api/`.
pub(crate) struct Source {
    pub topic: &'static Topic,
    feature: Arc<dyn Feature>,
    query: String,
    form: Option<fn(Value) -> Value>,
}

pub(crate) struct Forbidden;

/// `?for=module` and `?for=web` reach only what such a module may have; any other `for` reaches nothing.
pub(crate) fn find(features: &[Arc<dyn Feature>], path: &str, query: &str) -> Result<Option<Source>, Forbidden> {
    let found = features.iter().find_map(|f| f.topics().iter().find(|t| t.path == path).map(|t| (f, t)));
    let asked: Vec<String> = crate::api::query_all(query, "for").collect();
    let form = match (asked.as_slice(), found) {
        ([], _) => None,
        ([one], Some((_, t))) if one == "module" => t.for_modules.as_ref(),
        ([one], Some((_, t))) if one == "web" => t.for_web.as_ref(),
        _ => None,
    };
    if !asked.is_empty() && form.is_none() {
        return Err(Forbidden);
    }
    let form = form.map(|f| f.reduce);
    Ok(found.map(|(f, topic)| Source { topic, feature: f.clone(), query: query.to_string(), form }))
}

impl Source {
    pub fn news(&self, core: &AppState) -> Option<watch::Receiver<u64>> {
        self.feature.news(self.topic.name, &Ask { query: &self.query, now: (core.clock)() }, core)
    }

    pub async fn read(&self, core: &Arc<AppState>) -> Reply {
        let ask = Ask { query: &self.query, now: (core.clock)() };
        let mut reply = self.feature.read(self.topic.name, &ask, core).await;
        if let (200, Body::Json(v), Some(form)) = (reply.status, &mut reply.body, self.form) {
            *v = form(v.take());
        }
        reply
    }
}

/// The topics a module may ask for in its manifest.
pub fn module_topics(features: &[Arc<dyn Feature>]) -> Vec<&'static Topic> {
    features.iter().flat_map(|f| f.topics()).filter(|t| t.for_modules.is_some()).collect()
}

/// What features need from this machine. A missing part answers 404.
#[derive(Default)]
pub struct Parts {
    pub home: PathBuf,
    pub player: Option<Arc<media::Media>>,
    pub sampler: Option<Arc<system::SystemSampler>>,
    pub graph: Option<brain::graph::Graph>,
    pub launcher: Option<Arc<dyn launch::Launcher>>,
    /// Where the account's plan limits come from.
    pub limits: Option<usage::limits::Source>,
    /// And Antigravity's.
    pub antigravity: Option<usage::limits::Source>,
    /// The app around the server, for what only it can do.
    pub host: Option<Arc<dyn setup::Host>>,
}

/// Every feature.
pub fn all(parts: Parts) -> Vec<Arc<dyn Feature>> {
    vec![
        Arc::new(sessions::Sessions),
        Arc::new(usage::Usage { ask: parts.limits, antigravity: parts.antigravity }),
        Arc::new(activity::Activity),
        Arc::new(git::Git::default()),
        Arc::new(system::Load(parts.sampler)),
        Arc::new(media::Music(parts.player)),
        Arc::new(projects::Projects),
        Arc::new(brain::Brain(parts.graph.map(|g| Arc::new(Mutex::new(g))))),
        Arc::new(setup::Setup::new(parts.home.clone(), parts.launcher.clone(), parts.host)),
        Arc::new(launch::Programs(parts.launcher)),
        Arc::new(feed::Feed),
        Arc::new(wallpaper::Wallpaper { home: parts.home }),
        Arc::new(crate::addons::Addons::default()),
    ]
}
