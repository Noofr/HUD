//! Local HTTP API, static pages and permission broker routes.
//! One fallback handler does the dispatch, so that a caller without the token always gets 403, never 404.

use crate::agents::plan::Plan;
use crate::agents::{Agents, Means, Reader, CLAUDE, NAME_OF, SENT_BY};
use crate::broker::Broker;
use crate::config::{Config, Paths};
use crate::features::{Body, Feature, Reply};
use crate::settings_sync;
use crate::tracker::{list_dirs, HistoryRow, Tracker, TrackerSnap};
use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::Router;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

const MAX_BODY: usize = 1_000_000;

/// Sent with every page outside `/modules/`.
const PAGE_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; connect-src 'self' blob: data: ipc: http://ipc.localhost; frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'";

/// Module files run sandboxed even when opened directly, and cannot fetch anything.
fn module_csp(port: u16) -> String {
    let m = format!("http://127.0.0.1:{port}/modules/");
    format!("sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' {m}; style-src 'unsafe-inline' {m}; img-src data: blob: {m}; font-src {m}; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'")
}

#[derive(Debug, Clone)]
pub struct PeerView {
    pub name: String,
    pub online: bool,
    pub state: Option<Value>,
    pub error: Option<String>,
}

#[async_trait]
pub trait Peers: Send + Sync {
    fn machine(&self) -> String;
    /// The last computer was removed: serve and ask the others no more, without a restart.
    fn off(&self) {}
    fn is_off(&self) -> bool {
        false
    }
    fn views(&self) -> Vec<PeerView>;
    async fn histories(&self) -> BTreeMap<String, Vec<Value>>;
    /// `answers`, `always` and `reason` travel unchanged to the owning machine (additive fields
    /// old peers ignore).
    async fn remote_decide(
        &self,
        machine: &str,
        rid: &str,
        decision: &str,
        answers: Option<&Value>,
        always: Option<&Value>,
        reason: Option<&Value>,
    ) -> bool;
    /// Drop a request on the owning machine so its terminal dialog is the place to answer.
    /// A peer without the route answers 404, which reads as false.
    async fn remote_cancel(&self, _machine: &str, _rid: &str) -> bool {
        false
    }
    /// The agent (`None` when it does not say, as older ones) and the folder of the named peer's session, from its history.
    /// `agent`: only that one's.
    async fn session(&self, _machine: &str, _agent: Option<&str>, _id: &str) -> Option<(Option<String>, String)> {
        None
    }
    /// The named peer's player state; `None` when unknown, offline or failed.
    async fn media(&self, _machine: &str) -> Option<Value> {
        None
    }
    /// The named peer's cover art as (content type, bytes).
    async fn media_art(&self, _machine: &str) -> Option<(String, Vec<u8>)> {
        None
    }
    /// Press `what` on the named peer's player (its own guarded `Media::press`).
    async fn media_press(&self, _machine: &str, _what: &str) -> Option<Value> {
        None
    }
}

pub struct AppState {
    pub tracker: Mutex<Tracker>,
    pub broker: Arc<Broker>,
    pub agents: Arc<Agents>,
    pub config: Arc<RwLock<Config>>,
    pub peers: Option<Arc<dyn Peers>>,
    pub features: Vec<Arc<dyn Feature>>,
    pub token: String,
    pub paths: Paths,
    pub ui_dir: PathBuf,
    pub clock: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// The desktop wallpaper's brightness (0..1), kept fresh by the runtime; shown as `wallpaper_luma`.
    pub wallpaper: crate::features::wallpaper::Luma,
    /// The account's real plan usage, kept fresh by the runtime; shown as `limits`.
    pub limits: crate::features::usage::limits::Limits,
    /// Turns true when the HUD stops, which ends the live lines.
    pub stop: tokio::sync::watch::Sender<bool>,
}

impl AppState {
    pub fn lock_tracker(&self) -> std::sync::MutexGuard<'_, Tracker> {
        self.tracker.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The sessions shown at `now`. Listing the running processes can be slow, so that is done before the tracker is locked.
    pub fn snapshot(&self, now: f64) -> TrackerSnap {
        let list = self.lock_tracker().open_dirs();
        let dirs = list_dirs(list);
        let mut snap = self.lock_tracker().snapshot_with(now, dirs.as_deref());
        snap.sessions.extend(self.agents.sessions(now));
        snap
    }
    /// Every session of the last days, with the processes listed the same way.
    pub fn history(&self, now: f64) -> Vec<HistoryRow> {
        let list = self.lock_tracker().open_dirs();
        let dirs = list_dirs(list);
        self.lock_tracker().history_with(now, dirs.as_deref())
    }
    /// The agent of a session on this machine, and the folder it ran in. Without `agent`, any agent's.
    pub fn session(&self, agent: Option<&str>, id: &str) -> Option<(String, Option<String>)> {
        let tracker = self.lock_tracker();
        let read = tracker.transcripts().find(|s| !s.sub && s.id == id && agent.is_none_or(|a| a == s.reader.id())).map(|s| (s.reader.id().to_owned(), s.cwd.clone()));
        read.or_else(|| self.agents.session(agent, id))
    }
    /// How much of their plans the agents used here, as far as they say; Claude's is `limits`.
    pub fn plans(&self, now: f64) -> Vec<Plan> {
        let codex = self.lock_tracker().plan(Reader::Codex).map(|(at, windows)| Plan {
            agent: Reader::Codex.id().into(),
            name: Reader::Codex.name().into(),
            of: None,
            at: *at,
            windows: windows.as_array().cloned().unwrap_or_default(),
        });
        let on = |p: &Plan| self.cfg().agent_on(&p.agent);
        // those of the others were asked for, which the user can switch off
        let asked = if self.cfg().plan_limits() { self.agents.plans() } else { Vec::new() };
        codex.into_iter().chain(asked).filter(on).filter_map(|p| p.as_of(now)).collect()
    }
    /// Shows the agents that the user wants to see, and hands back what the others still ask.
    pub fn choose_agents(&self) {
        // one at a time, or an older choice could be the last one carried out
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = self.cfg().clone();
        for reader in Reader::ALL {
            self.lock_tracker().set_on(reader, cfg.agent_on(reader.id()));
        }
        let off = self.agents.all().filter(|a| !cfg.agent_on(&a.id)).map(|a| a.id.clone());
        let off: std::collections::HashSet<String> = off.inspect(|id| self.agents.forget(id)).collect();
        self.broker.switch_off(off);
    }
    pub fn cfg(&self) -> std::sync::RwLockReadGuard<'_, Config> {
        self.config.read().unwrap_or_else(|e| e.into_inner())
    }
    /// This machine's name.
    pub fn machine(&self) -> String {
        self.peers.as_ref().map_or_else(|| "local".to_string(), |p| p.machine())
    }
    /// `asked` when it names another machine; empty or our own name means here.
    pub fn elsewhere(&self, asked: Option<&str>) -> Option<String> {
        asked.filter(|m| !m.is_empty() && *m != self.machine()).map(str::to_string)
    }
}

pub fn new_token() -> String {
    use rand::Rng;
    let b: [u8; 16] = rand::thread_rng().gen();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new().fallback(handle).with_state(state)
}

pub(crate) fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

// ---- responses ----

fn bytes_resp(code: u16, ctype: &str, cache: &str, body: Vec<u8>) -> Response {
    Response::builder()
        .status(StatusCode::from_u16(code).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, ctype)
        .header(header::CACHE_CONTROL, cache)
        .body(axum::body::Body::from(body))
        .unwrap_or_default()
}

pub(crate) fn json_resp(code: u16, v: Value) -> Response {
    bytes_resp(
        code,
        "application/json",
        "no-store",
        v.to_string().into_bytes(),
    )
}

fn reply_resp(r: Reply) -> Response {
    match r.body {
        Body::Json(v) => json_resp(r.status, v),
        Body::Bytes(ctype, bytes) => {
            let mut resp = bytes_resp(r.status, &ctype, "no-store", bytes);
            resp.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
            resp
        }
    }
}

pub(crate) fn not_found() -> Response {
    json_resp(404, json!({"error": "not found"}))
}

// ---- request parsing ----

fn decode(s: &str) -> String {
    percent_encoding::percent_decode_str(&s.replace('+', " "))
        .decode_utf8_lossy()
        .into_owned()
}

pub(crate) fn query_all<'a>(query: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    query.split('&').filter_map(|kv| kv.split_once('=')).filter(move |(k, _)| decode(k) == key).map(|(_, v)| decode(v))
}

pub(crate) fn query_get(query: &str, key: &str) -> Option<String> {
    query_all(query, key).next()
}

/// `None`: too large, or not a JSON object.
fn body_json(bytes: &Bytes) -> Option<Map<String, Value>> {
    if bytes.len() > MAX_BODY {
        return None;
    }
    serde_json::from_slice(if bytes.is_empty() { b"{}" } else { bytes }).ok()
}

fn authed(state: &AppState, headers: &HeaderMap, path: &str, query: &str) -> bool {
    let mut given = headers
        .get("x-hud-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if given.is_empty() && path == "/api/media/art" {
        given = query_get(query, "t").unwrap_or_default();
    }
    constant_time_eq::constant_time_eq(given.as_bytes(), state.token.as_bytes())
}

/// A browser says which page a request comes from: only our own may act. The hook and the app say nothing.
fn own_page(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else { return true };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).filter(|h| h.starts_with("127.0.0.1:"));
    host.is_some_and(|h| origin.as_bytes() == format!("http://{h}").as_bytes())
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

pub(crate) fn custom_modules_dir(state: &AppState) -> PathBuf {
    let cfg = state.config.read().unwrap_or_else(|e| e.into_inner());
    let dir = cfg.extra.get("modules").and_then(|m| m.get("dir")).and_then(Value::as_str);
    crate::modules::custom_dir(dir, &state.paths.data)
}

/// Change the settings, then stamp and save them, all under one write lock. Returns the layout's rev before and after:
/// a page may only move on to the new one when the old one is what it shows.
pub(crate) fn save_ui(state: &AppState, change: impl FnOnce(&mut Config) -> Result<(), &'static str>) -> Result<(f64, f64), &'static str> {
    let mut cfg = state.config.write().unwrap_or_else(|e| e.into_inner());
    let was = settings_sync::layout_rev(&cfg.ui);
    let mut next = cfg.clone();
    change(&mut next)?;
    settings_sync::stamp_local(&mut next, &cfg.ui, (state.clock)());
    if let Err(e) = next.save(&state.paths.config) {
        crate::logs::append_capped(&state.paths.ui_log, &format!("layout: save failed: {e}"));
        return Err("Could not save");
    }
    *cfg = next;
    Ok((was, settings_sync::layout_rev(&cfg.ui)))
}

/// The layout changed since the page read it.
const LAYOUT_CHANGED: &str = "changed";

fn save_layout(state: &AppState, body: &Map<String, Value>) -> Result<(f64, f64), &'static str> {
    save_ui(state, |cfg| {
        let mut body = body.clone();
        let layout = body.get("layout");
        if layout.is_some_and(|l| !l.is_null() && !crate::modules::valid_layout(l)) {
            return Err("invalid layout");
        }
        if let Some(l) = layout {
            if body.get("base").and_then(Value::as_f64).is_some_and(|base| base != settings_sync::layout_rev(&cfg.ui)) {
                return Err(LAYOUT_CHANGED);
            }
            let l = cfg.ui.take_layout(l);
            body.insert("layout".into(), l);
        }
        let mut changes = Map::new();
        for (from, to) in [("layout", "layout"), ("sync", "layout_sync"), ("widget_sections", "widget_sections")] {
            if let Some(v) = body.get(from) {
                changes.insert(to.into(), v.clone());
            }
        }
        cfg.apply_ui_changes(&Value::Object(changes));
        Ok(())
    })
}

fn save_module_data(state: &AppState, body: &Map<String, Value>) -> Result<(f64, f64), &'static str> {
    const WHY: &str = "unknown id or data too big";
    save_ui(state, |cfg| {
        let id = str_of(body.get("id"));
        let data = body.get("data").unwrap_or(&Value::Null);
        let shared = cfg.ui.layout.as_ref().filter(|l| crate::modules::has_id(l, &id));
        if let Some(l) = shared {
            let l = crate::modules::with_data(l, &id, data).ok_or(WHY)?;
            cfg.apply_ui_changes(&json!({ "layout": l }));
        } else {
            let kept = cfg.ui.kept_tiles.iter_mut().find(|k| k["tile"]["id"] == *id).ok_or(WHY)?;
            *kept = crate::modules::kept_with_data(kept, data).ok_or(WHY)?;
        }
        Ok(())
    })
}

// ---- static files ----

fn static_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "wasm" => "application/wasm",
        "woff2" => "font/woff2",
        "hdr" => "application/octet-stream",
        _ => return None,
    })
}

async fn static_file(state: &AppState, url_path: &str) -> Response {
    let decoded = percent_encoding::percent_decode_str(url_path)
        .decode_utf8_lossy()
        .into_owned();
    let rel = decoded.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let (base, target) = match rel.strip_prefix("modules/custom/") {
        // Each custom module is its own root: its folder may be a symlink, but no file leaves it.
        Some(rest) => {
            let Some((id, file)) = rest.split_once('/').filter(|(id, _)| crate::modules::valid_id(id)) else {
                return not_found();
            };
            let base = custom_modules_dir(state).join(id);
            let target = base.join(file);
            (base, target)
        }
        None => (state.ui_dir.clone(), state.ui_dir.join(rel)),
    };
    // Judged on the URL and on the file it resolves to, so no other spelling gets the page policy.
    let module_url = rel.starts_with("modules/");
    let found = blocking(move || {
        let root = dunce::canonicalize(&base).ok()?;
        let target = dunce::canonicalize(target).ok()?;
        if !target.starts_with(&root) || !target.is_file() {
            return None;
        }
        let ext = target.extension()?.to_str()?.to_lowercase();
        let ctype = static_type(&ext)?;
        let first = target.strip_prefix(&root).ok()?.components().next()?;
        let module = module_url || first.as_os_str().eq_ignore_ascii_case("modules");
        Some((std::fs::read(&target).ok()?, ctype, module))
    })
    .await
    .flatten();
    match found {
        Some((body, ctype, module)) => {
            let cache = if url_path.contains("/vendor/") {
                "max-age=86400"
            } else {
                "no-store"
            };
            let mut resp = bytes_resp(200, ctype, cache, body);
            let csp = if module {
                header::HeaderValue::from_str(&module_csp(state.paths.local_port)).ok()
            } else {
                ctype.starts_with("text/html").then(|| header::HeaderValue::from_static(PAGE_CSP))
            };
            if let Some(csp) = csp {
                resp.headers_mut().insert(header::CONTENT_SECURITY_POLICY, csp);
            }
            resp
        }
        None => not_found(),
    }
}

// ---- dispatch ----

async fn handle(State(state): State<Arc<AppState>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let path = parts.uri.path().to_string();
    let query = parts.uri.query().unwrap_or("").to_string();
    if parts.method == Method::GET && !path.starts_with("/api/") {
        return static_file(&state, &path).await;
    }
    if parts.method != Method::GET && parts.method != Method::POST {
        return not_found();
    }
    if !authed(&state, &parts.headers, &path, &query) {
        return json_resp(403, json!({"error": "forbidden"}));
    }
    if parts.method == Method::GET {
        return get(&state, &path, &query).await;
    }
    if !own_page(&parts.headers) {
        return json_resp(403, json!({"error": "forbidden"}));
    }
    let bytes = axum::body::to_bytes(body, 16 * 1024 * 1024).await;
    post(&state, &path, bytes.ok().and_then(|b| body_json(&b))).await
}

async fn get(state: &Arc<AppState>, path: &str, query: &str) -> Response {
    let Ok(source) = crate::features::find(&state.features, path.trim_start_matches("/api/"), query) else {
        return json_resp(403, json!({"error": "forbidden"}));
    };
    match path {
        "/api/live" => crate::live::open(state, query),
        "/api/layout" => {
            let cfg = state.config.read().unwrap_or_else(|e| e.into_inner());
            let ui = &cfg.ui;
            let (layout, waiting) = ui.shown_layout();
            let waiting: Vec<&Value> = waiting.iter().map(|k| &k["tile"]).collect();
            json_resp(200, json!({"layout": layout, "sync": ui.layout_sync, "widget_sections": ui.widget_sections, "rev": settings_sync::layout_rev(ui), "waiting": waiting}))
        }
        p if p.starts_with("/api/permission/") && p.ends_with("/wait") => {
            let rid = p.split('/').nth(3).unwrap_or("");
            let t = query_get(query, "timeout")
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|t| !t.is_nan())
                .unwrap_or(20.0);
            let secs = t.clamp(0.0, 20.0); // stay below broker::HOOK_GONE_S (25 s)
                                           // Dropped with the connection when the hook is killed: the broker then cancels at once.
            let mut stop = state.stop.subscribe();
            let o = tokio::select! {
                biased;
                o = state.broker.wait_outcome(rid, Duration::from_secs_f64(secs)) => o,
                () = async { let _ = stop.wait_for(|ends| *ends).await; } => None,
            };
            let mut out = json!({"decision": o.as_ref().map(|o| o.decision.clone())});
            if let Some(o) = o {
                if let Some(u) = o.updated_input {
                    out["updated_input"] = u;
                }
                if let Some(p) = o.updated_permissions {
                    out["updated_permissions"] = p;
                }
                if let Some(m) = o.message {
                    out["message"] = json!(m);
                }
            }
            json_resp(200, out)
        }
        _ => {
            let Some(source) = source else { return not_found() };
            reply_resp(source.read(state).await)
        }
    }
}

pub(crate) fn str_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(o) => o.to_string(),
    }
}

/// What an agent asks, as the broker takes it. `None`: this is not for the HUD to answer.
fn request(state: &AppState, body: Map<String, Value>) -> Option<Value> {
    let mut body = body;
    for k in ["cwd", "session_id"] {
        if body.get(k).is_some_and(|v| !v.is_string()) {
            body.remove(k); // the pages take them for text
        }
    }
    let mut payload = Value::Object(body);
    let (agent, means) = state.agents.sender(&payload)?;
    if !state.cfg().agent_on(&agent.id) {
        return None;
    }
    state.agents.hear(agent, means, &payload, (state.clock)());
    if means != Means::Ask {
        return None;
    }
    if agent.id == CLAUDE {
        // one that says its name is no different from one that does not
        for k in [SENT_BY, NAME_OF] {
            payload.as_object_mut().and_then(|p| p.remove(k));
        }
        if payload.get("hook_event_name").is_some_and(|e| e != "PermissionRequest") {
            return None;
        }
    } else {
        if let Some(same) = payload["tool_name"].as_str().and_then(|t| agent.tools.get(t)) {
            payload["tool_name"] = json!(same);
        }
        // their answer needs more than a yes, and only Claude Code takes that from a hook
        if matches!(payload["tool_name"].as_str(), None | Some("AskUserQuestion" | "ExitPlanMode")) {
            return None;
        }
        payload[NAME_OF] = json!(agent.name);
    }
    // its card would have an Allow button and not say for what
    payload["tool_name"].as_str().is_some_and(|t| !t.is_empty()).then_some(payload)
}

async fn post(state: &Arc<AppState>, path: &str, body: Option<Map<String, Value>>) -> Response {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    // Nothing is done with half of what was said. A hook that gets no id says nothing, so its agent asks by itself.
    let Some(body) = body else { return json_resp(413, json!({"error": "too large, or not JSON"})) };
    match parts.as_slice() {
        ["api", "permission"] => match request(state, body) {
            Some(payload) => json_resp(200, json!({"id": state.broker.add(payload)})),
            // without an id the hook says nothing, and the agent asks by itself
            None => json_resp(409, json!({"error": "not answered here"})),
        },
        ["api", "permission", rid, "decide"] => {
            let decision = body.get("decision").and_then(Value::as_str).unwrap_or("");
            let machine = body
                .get("machine")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty());
            let given = |k: &str| body.get(k).filter(|v| !v.is_null());
            let ok = match (&state.peers, machine) {
                (Some(p), Some(m)) if m != p.machine() => {
                    p.remote_decide(
                        m,
                        rid,
                        decision,
                        given("answers"),
                        given("always"),
                        given("reason"),
                    )
                    .await
                }
                _ => state.broker.decide_body(rid, &Value::Object(body.clone())),
            };
            json_resp(if ok { 200 } else { 409 }, json!({"ok": ok}))
        }
        ["api", "permission", rid, "cancel"] => {
            let machine = body
                .get("machine")
                .and_then(Value::as_str)
                .filter(|m| !m.is_empty());
            let ok = match (&state.peers, machine) {
                (Some(p), Some(m)) if m != p.machine() => p.remote_cancel(m, rid).await,
                _ => state.broker.cancel(rid),
            };
            json_resp(200, json!({"ok": ok}))
        }
        ["api", "log"] => {
            crate::logs::append_capped(&state.paths.ui_log, &str_of(body.get("msg")));
            json_resp(200, json!({"ok": true}))
        }
        ["api", "layout"] | ["api", "layout", "data"] => {
            let (st, data) = (state.clone(), parts.len() == 3);
            let saved = blocking(move || if data { save_module_data(&st, &body) } else { save_layout(&st, &body) });
            match saved.await {
                None => not_found(),
                Some(Ok((was, rev))) => json_resp(200, json!({"ok": true, "was": was, "rev": rev})),
                Some(Err(LAYOUT_CHANGED)) => json_resp(409, json!({"ok": false, "error": LAYOUT_CHANGED})),
                Some(Err(msg)) => json_resp(400, json!({"error": msg})),
            }
        }
        ["api", action @ ..] => {
            let action = action.join("/");
            let Some(f) = state.features.iter().find(|f| f.actions().contains(&action.as_str())) else {
                return not_found();
            };
            reply_resp(f.act(&action, &body, state).await)
        }
        _ => not_found(),
    }
}
