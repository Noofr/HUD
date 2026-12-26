//! Sync between the computers of one user, over Tailscale. The peer server answers only loopback
//! and tailnet addresses carrying the shared pairing key; each side polls the other's
//! `/peer/state`.

use crate::agents::CLAUDE;
use crate::api::{PeerView, Peers};
use crate::broker::Broker;
use crate::config::SyncCfg;
use crate::features::media::{Media, ACTIONS};
use crate::settings_sync::SettingsStore;
use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::Router;
use futures_util::future::join_all;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PEER_PORT: u16 = 47822;
pub const POLL_S: f64 = 1.5;
pub const STALE_S: f64 = 8.0;
const HISTORY_REFRESH_S: f64 = 6.0;
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
const HISTORY_TIMEOUT: Duration = Duration::from_secs(4);
const MEDIA_TIMEOUT: Duration = Duration::from_secs(3);
const PRESS_TIMEOUT: Duration = Duration::from_secs(5);
const ART_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_ART: usize = 5 * 1024 * 1024;
const MAX_JSON: usize = 16 * 1024 * 1024;
/// How long a computer may take to send what it asks for: one that went away would hold its connection for good.
const BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// Cover types we pass on; SVG (scriptable) and anything else is refused.
const RASTER_ART: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
const MAX_DECIDE_BODY: usize = 100_000;
const HISTORY_ROWS: usize = 200;

type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

fn unmapped(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

/// An extra allowed range from `sync.allowed_cidrs`.
#[derive(Debug, Clone, Copy)]
pub struct Cidr {
    net: IpAddr,
    prefix: u8,
}

/// The address left-aligned in 128 bits, and its width.
fn bits(ip: IpAddr) -> (u128, u8) {
    match ip {
        IpAddr::V4(v4) => (u128::from(u32::from(v4)) << 96, 32),
        IpAddr::V6(v6) => (u128::from(v6), 128),
    }
}

impl Cidr {
    /// `address/prefix` with no host bits set; `/0` is refused so one typo cannot allow everything.
    fn parse(s: &str) -> Option<Cidr> {
        let (addr, prefix) = s.split_once('/')?;
        if !prefix.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let (net, prefix): (IpAddr, u8) = (addr.parse().ok()?, prefix.parse().ok()?);
        let (b, width) = bits(net);
        (prefix > 0 && prefix <= width && b & (u128::MAX << (128 - prefix)) == b).then_some(Cidr { net, prefix })
    }

    fn contains(&self, ip: IpAddr) -> bool {
        self.net.is_ipv4() == ip.is_ipv4() && bits(ip).0 & (u128::MAX << (128 - self.prefix)) == bits(self.net).0
    }
}

/// `sync.allowed_cidrs`: the ranges that parse, and the entries that do not (the caller logs them).
pub fn extra_cidrs(cfg: &SyncCfg) -> (Vec<Cidr>, Vec<String>) {
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    match cfg.extra.get("allowed_cidrs") {
        None => {}
        Some(Value::Array(a)) => {
            for v in a {
                match v.as_str().and_then(Cidr::parse) {
                    Some(c) => good.push(c),
                    None => bad.push(v.to_string()),
                }
            }
        }
        Some(v) => bad.push(v.to_string()),
    }
    (good, bad)
}

/// `allowed_source`, plus the configured extra ranges.
pub fn allowed_source_with(ip: IpAddr, extra: &[Cidr]) -> bool {
    allowed_source(ip) || extra.iter().any(|c| c.contains(unmapped(ip)))
}

/// Loopback or tailnet (100.64.0.0/10, fd7a:115c:a1e0::/48); IPv4-mapped IPv6 is unwrapped first.
pub fn allowed_source(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || (v4.octets()[0] == 100 && v4.octets()[1] & 0xC0 == 0x40),
        IpAddr::V6(v6) => v6.is_loopback() || v6.segments()[..3] == Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0).segments()[..3],
    }
}

/// A whole answer, unless it is larger than any that a HUD gives.
async fn up_to(max: usize, mut resp: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| kind(&e))? {
        if body.len() + chunk.len() > max {
            return Err("size".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

struct Entry {
    state: Option<Value>,
    ts: f64,
    error: Option<String>,
    history: Option<Vec<Value>>,
    history_ts: f64,
    /// The peer's `settings_rev` we last merged successfully, and whether its layout was taken then.
    settings_seen: Option<(f64, bool)>,
}

impl Entry {
    fn empty() -> Entry {
        Entry { state: None, ts: 0.0, error: None, history: None, history_ts: 0.0, settings_seen: None }
    }
}

struct PeerAddr {
    name: String,
    host: String,
    port: u16,
}

pub struct PeerSync {
    machine: String,
    key: String,
    peers: Vec<PeerAddr>,
    /// The key and the peers are copied when the HUD starts. This ends their use before it starts again.
    off: AtomicBool,
    allowed: Vec<Cidr>,
    cache: Mutex<HashMap<String, Entry>>,
    client: reqwest::Client,
    clock: Clock,
    settings: Option<Arc<SettingsStore>>,
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn wall_clock() -> Clock {
    Arc::new(|| SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0))
}

/// Short error kind; never includes URLs, headers or the key.
fn kind(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "timeout".into()
    } else if e.is_decode() {
        "decode".into()
    } else {
        "connect".into()
    }
}

impl PeerSync {
    pub fn new(cfg: &SyncCfg) -> PeerSync {
        Self::with_clock(cfg, wall_clock())
    }

    pub fn with_clock(cfg: &SyncCfg, clock: Clock) -> PeerSync {
        let machine = if cfg.machine.is_empty() {
            std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_else(|_| "local".into())
        } else {
            cfg.machine.clone()
        };
        let peers = cfg
            .peers
            .iter()
            .filter_map(|p| {
                let host = p.host.clone().filter(|h| !h.is_empty())?;
                Some(PeerAddr {
                    name: p.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| host.clone()),
                    host,
                    port: p.port.unwrap_or(PEER_PORT),
                })
            })
            .collect();
        // the key is for the paired computers, not for where one of them points
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build().unwrap_or_default();
        let allowed = extra_cidrs(cfg).0;
        PeerSync { machine, key: cfg.key.clone(), peers, off: AtomicBool::new(false), allowed,cache: Mutex::new(HashMap::new()), client, clock, settings: None }
    }

    /// Serve `/peer/settings` and `settings_rev` from `store`, and pull peers' settings into it.
    pub fn with_settings(self, store: Arc<SettingsStore>) -> PeerSync {
        PeerSync { settings: Some(store), ..self }
    }

    pub fn enabled(&self) -> bool {
        !self.key.is_empty() && !self.peers.is_empty()
    }

    /// The computers that are asked and shown.
    fn peers(&self) -> &[PeerAddr] {
        if self.is_off() { &[] } else { &self.peers }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn url(p: &PeerAddr, path: &str) -> String {
        let host = if p.host.contains(':') && !p.host.starts_with('[') { format!("[{}]", p.host) } else { p.host.clone() };
        format!("http://{host}:{}{path}", p.port)
    }

    /// One request; returns (status, parsed JSON body) or a short error kind.
    async fn call(&self, p: &PeerAddr, post: Option<Value>, path: &str, timeout: Duration) -> Result<(u16, Value), String> {
        let url = Self::url(p, path);
        let req = match post {
            Some(b) => self.client.post(url).json(&b),
            None => self.client.get(url),
        };
        let resp = req.header("X-HUD-Peer", &self.key).timeout(timeout).send().await.map_err(|e| kind(&e))?;
        let code = resp.status().as_u16();
        let bytes = up_to(MAX_JSON, resp).await?;
        let v = if bytes.is_empty() { json!({}) } else { serde_json::from_slice(&bytes).map_err(|_| "decode".to_string())? };
        Ok((code, v))
    }

    /// GET raw bytes; only a 2xx raster-image (`RASTER_ART`) answer of at most `MAX_ART` bytes is accepted.
    async fn call_bytes(&self, p: &PeerAddr, path: &str, timeout: Duration) -> Result<(String, Vec<u8>), String> {
        let resp =
            self.client.get(Self::url(p, path)).header("X-HUD-Peer", &self.key).timeout(timeout).send().await.map_err(|e| kind(&e))?;
        let code = resp.status().as_u16();
        if !(200..300).contains(&code) {
            return Err(format!("status {code}"));
        }
        let ctype = resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let mime = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        if !RASTER_ART.contains(&mime.as_str()) {
            return Err("type".into());
        }
        Ok((ctype, up_to(MAX_ART, resp).await?))
    }

    fn peer(&self, machine: &str) -> Option<&PeerAddr> {
        self.peers().iter().find(|p| p.name == machine)
    }

    async fn call_ok(&self, p: &PeerAddr, path: &str, timeout: Duration) -> Result<Value, String> {
        match self.call(p, None, path, timeout).await? {
            (c, v) if (200..300).contains(&c) => Ok(v),
            (c, _) => Err(format!("status {c}")),
        }
    }

    pub async fn poll_once(&self) {
        // all at once: a peer that never answers costs its own timeout, not everyone's
        join_all(self.peers().iter().map(|p| self.poll_peer(p))).await;
    }

    /// One peer's history: asked again when it is old and the peer is online, else the last answer.
    async fn history(&self, p: &PeerAddr) -> Option<Vec<Value>> {
        let (online, hist, at, skew, open) = {
            let g = self.lock();
            let e = g.get(&p.name)?;
            let state = e.state.as_ref();
            let skew = state.and_then(|s| s.get("now")?.as_f64()).map_or(0.0, |theirs| e.ts - theirs);
            let sessions = state.and_then(|s| s.get("sessions")?.as_array()).into_iter().flatten();
            let open: HashSet<String> = sessions.filter_map(|s| Some(s.get("id")?.as_str()?.to_owned())).collect();
            (self.fresh(e, (self.clock)()), e.history.clone(), e.history_ts, skew, open)
        };
        if !online {
            // nobody can tell what runs on a computer that is away, so none of its sessions shows as running
            let mut hist = hist?;
            for row in hist.iter_mut().filter_map(Value::as_object_mut) {
                row.insert("live".into(), false.into());
            }
            return Some(hist);
        }
        if hist.is_some() && ((self.clock)() - at).abs() <= HISTORY_REFRESH_S {
            return hist;
        }
        let hist = match self.call_ok(p, "/peer/history", HISTORY_TIMEOUT).await {
            Ok(mut v) => {
                let mut rows = v.get_mut("sessions").and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default();
                for row in &mut rows {
                    if let Some(t) = row.get("last_ts").and_then(Value::as_f64) {
                        row["last_ts"] = json!(t + skew); // by our clock, as all others in the list
                    }
                }
                rows
            }
            Err(_) => {
                let mut old = hist.unwrap_or_default();
                for row in old.iter_mut().filter_map(Value::as_object_mut) {
                    if !row.get("id").and_then(Value::as_str).is_some_and(|id| open.contains(id)) {
                        row.insert("live".into(), false.into()); // it ended since
                    }
                }
                old
            }
        };
        let now = (self.clock)();
        let mut g = self.lock();
        let e = g.entry(p.name.clone()).or_insert_with(Entry::empty);
        e.history = Some(hist.clone());
        e.history_ts = now;
        Some(hist)
    }

    async fn poll_peer(&self, p: &PeerAddr) {
        let r = self.call_ok(p, "/peer/state", CALL_TIMEOUT).await;
        let rev = r.as_ref().ok().and_then(|st| st.get("settings_rev")).and_then(Value::as_f64);
        let now = (self.clock)();
        {
            let mut g = self.lock();
            let e = g.entry(p.name.clone()).or_insert_with(Entry::empty);
            match r {
                Ok(state) => {
                    e.state = Some(state);
                    e.ts = now;
                    e.error = None;
                }
                Err(k) => e.error = Some(k),
            }
        }
        if let Some(rev) = rev {
            self.pull_settings(p, rev).await;
        }
    }

    /// Fetch and merge the peer's settings when its `settings_rev` moved since the last good merge.
    async fn pull_settings(&self, p: &PeerAddr, rev: f64) {
        let Some(store) = &self.settings else { return };
        let now = (rev, store.layout_shared());
        if self.lock().get(&p.name).and_then(|e| e.settings_seen) == Some(now) {
            return;
        }
        let Ok(remote) = self.call_ok(p, "/peer/settings", CALL_TIMEOUT).await else { return };
        // removed while the answer was under way
        if self.is_off() {
            return;
        }
        if store.merge_remote(&remote).is_err() {
            return; // the disk is full, say: asked for again
        }
        if let Some(e) = self.lock().get_mut(&p.name) {
            e.settings_seen = Some(now);
        }
    }

    /// Asks every peer again and again, each at its own pace: a slow one would make the others look away.
    pub async fn keep_polling(&self) {
        join_all(self.peers.iter().map(|p| async move {
            loop {
                if !self.is_off() {
                    self.poll_peer(p).await;
                }
                tokio::time::sleep(Duration::from_secs_f64(POLL_S)).await;
            }
        }))
        .await;
    }

    /// POST `/peer/permission/<rid>/<action>` to the named peer; true on a 2xx `{"ok": true}`.
    async fn remote_permission(&self, machine: &str, rid: &str, action: &str, body: Value) -> bool {
        let Some(p) = self.peer(machine) else { return false };
        let rid = percent_encoding::utf8_percent_encode(rid, percent_encoding::NON_ALPHANUMERIC);
        let path = format!("/peer/permission/{rid}/{action}");
        match self.call(p, Some(body), &path, CALL_TIMEOUT).await {
            Ok((c, v)) => (200..300).contains(&c) && v.get("ok").is_some_and(truthy),
            Err(_) => false,
        }
    }

    fn fresh(&self, e: &Entry, now: f64) -> bool {
        e.state.as_ref().is_some_and(truthy) && (now - e.ts).abs() < STALE_S
    }
}

#[async_trait]
impl Peers for PeerSync {
    fn machine(&self) -> String {
        self.machine.clone()
    }

    fn off(&self) {
        self.off.store(true, Ordering::SeqCst);
    }

    fn is_off(&self) -> bool {
        self.off.load(Ordering::SeqCst)
    }

    fn views(&self) -> Vec<PeerView> {
        let now = (self.clock)();
        let g = self.lock();
        self.peers()
            .iter()
            .map(|p| {
                let e = g.get(&p.name);
                let online = e.is_some_and(|e| self.fresh(e, now));
                let state = e.filter(|_| online).and_then(|e| {
                    let mut state = e.state.clone()?;
                    // what its clock says by now: its times are put into ours with this
                    if let Some(theirs) = state.get("now").and_then(Value::as_f64) {
                        state["now"] = json!(theirs + now - e.ts);
                    }
                    Some(state)
                });
                PeerView {
                    name: p.name.clone(),
                    online,
                    state,
                    error: e.and_then(|e| e.error.clone()),
                }
            })
            .collect()
    }

    async fn histories(&self) -> BTreeMap<String, Vec<Value>> {
        let all = join_all(self.peers().iter().map(|p| async { (p.name.clone(), self.history(p).await) })).await;
        all.into_iter().filter_map(|(name, h)| Some((name, h.filter(|h| !h.is_empty())?))).collect()
    }

    async fn session(&self, machine: &str, agent: Option<&str>, id: &str) -> Option<(Option<String>, String)> {
        self.peer(machine)?;
        let of = |row: &Value| row.get("agent").and_then(Value::as_str).unwrap_or(CLAUDE).to_owned();
        let find = |rows: &[Value]| {
            let row = rows.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id) && agent.is_none_or(|a| a == of(r)))?;
            let cwd = row.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty())?;
            Some((row.get("agent").and_then(Value::as_str).map(String::from), cwd.to_owned()))
        };
        let cached = self.lock().get(machine).and_then(|e| find(e.history.as_deref()?));
        match cached {
            Some(c) => Some(c),
            // not synced yet, or newer than the cache
            None => find(self.histories().await.get(machine)?),
        }
    }

    async fn remote_decide(&self, machine: &str, rid: &str, decision: &str, answers: Option<&Value>, always: Option<&Value>, reason: Option<&Value>) -> bool {
        let mut body = json!({"decision": decision});
        for (k, v) in [("answers", answers), ("always", always), ("reason", reason)] {
            if let Some(v) = v {
                body[k] = v.clone();
            }
        }
        self.remote_permission(machine, rid, "decide", body).await
    }

    async fn remote_cancel(&self, machine: &str, rid: &str) -> bool {
        self.remote_permission(machine, rid, "cancel", json!({})).await
    }

    async fn media(&self, machine: &str) -> Option<Value> {
        self.call_ok(self.peer(machine)?, "/peer/media", MEDIA_TIMEOUT).await.ok()
    }

    async fn media_art(&self, machine: &str) -> Option<(String, Vec<u8>)> {
        self.call_bytes(self.peer(machine)?, "/peer/media/art", ART_TIMEOUT).await.ok()
    }

    async fn media_press(&self, machine: &str, what: &str) -> Option<Value> {
        if !ACTIONS.contains(&what) {
            return None;
        }
        let p = self.peer(machine)?;
        match self.call(p, Some(json!({})), &format!("/peer/media/{what}"), PRESS_TIMEOUT).await {
            Ok((c, v)) if (200..300).contains(&c) => Some(v),
            _ => None,
        }
    }
}

// ---- serving peers ----

struct Served {
    sync: Arc<PeerSync>,
    local: Arc<dyn Fn() -> Value + Send + Sync>,
    history: Arc<dyn Fn() -> Vec<Value> + Send + Sync>,
    broker: Arc<Broker>,
    player: Option<Arc<Media>>,
}

/// `player` answers `/peer/media*`: the same one (and its guards) as the local dashboard.
pub fn peer_router(
    sync: Arc<PeerSync>,
    local: Arc<dyn Fn() -> Value + Send + Sync>,
    history: Arc<dyn Fn() -> Vec<Value> + Send + Sync>,
    broker: Arc<Broker>,
    player: Option<Arc<Media>>,
) -> Router {
    Router::new()
        .fallback(handle)
        .with_state(Arc::new(Served { sync, local, history, broker, player }))
        .layer(axum::middleware::map_response(close_after))
}

/// A computer that sleeps never hears that the one asking gave up. It would keep each such connection open for good, until
/// it may open no more files.
async fn close_after(mut r: Response) -> Response {
    r.headers_mut().insert(header::CONNECTION, header::HeaderValue::from_static("close"));
    r
}

fn json_resp(code: u16, v: Value) -> Response {
    Response::builder()
        .status(StatusCode::from_u16(code).unwrap_or(StatusCode::OK))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(v.to_string()))
        .unwrap_or_default()
}

fn authorized(s: &Served, addr: SocketAddr, headers: &HeaderMap) -> bool {
    let given = headers.get("x-hud-peer").and_then(|v| v.to_str().ok()).unwrap_or("");
    !s.sync.is_off()
        && !s.sync.key.is_empty()
        && allowed_source_with(addr.ip(), &s.sync.allowed)
        && constant_time_eq::constant_time_eq(given.as_bytes(), s.sync.key.as_bytes())
}

async fn handle(State(s): State<Arc<Served>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    if !authorized(&s, addr, &parts.headers) {
        return json_resp(403, json!({"error": "forbidden"}));
    }
    let path = parts.uri.path().to_string();
    if parts.method == Method::GET {
        match path.as_str() {
            "/peer/history" => {
                let f = s.history.clone();
                let rows = tokio::task::spawn_blocking(move || f()).await.unwrap_or_default();
                let rows: Vec<Value> = rows.into_iter().take(HISTORY_ROWS).collect();
                return json_resp(200, json!({"sessions": rows}));
            }
            "/peer/state" => {
                let f = s.local.clone();
                let Ok(mut snap) = tokio::task::spawn_blocking(move || f()).await else {
                    return json_resp(500, json!({"error": "internal"}));
                };
                if let Value::Object(o) = &mut snap {
                    o.insert("machine".into(), json!(s.sync.machine));
                    if let Some(store) = &s.sync.settings {
                        o.insert("settings_rev".into(), json!(store.rev()));
                    }
                }
                return json_resp(200, snap);
            }
            "/peer/settings" => {
                if let Some(store) = &s.sync.settings {
                    return json_resp(200, store.export());
                }
            }
            "/peer/media" => {
                let p = s.player.clone();
                if let Ok(Some(v)) = tokio::task::spawn_blocking(move || Some(p?.now(false))).await {
                    return json_resp(200, v);
                }
            }
            "/peer/media/art" => {
                let p = s.player.clone();
                if let Ok(Some((ctype, body))) = tokio::task::spawn_blocking(move || p?.cover()).await {
                    return Response::builder()
                        .header(header::CONTENT_TYPE, ctype)
                        .header(header::CACHE_CONTROL, "no-store")
                        .body(Body::from(body))
                        .unwrap_or_default();
                }
            }
            _ => {}
        }
    } else if parts.method == Method::POST {
        let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
        if let ["peer", "permission", rid, "decide"] = segs.as_slice() {
            let read = tokio::time::timeout(BODY_TIMEOUT, axum::body::to_bytes(body, 1_000_000)).await;
            let bytes: Bytes = read.ok().and_then(Result::ok).unwrap_or_default();
            // removed while the answer was under way
            if !authorized(&s, addr, &parts.headers) {
                return json_resp(403, json!({"error": "forbidden"}));
            }
            let bytes = &bytes[..bytes.len().min(MAX_DECIDE_BODY)];
            let body: Value = if bytes.is_empty() { json!({}) } else { serde_json::from_slice(bytes).unwrap_or(json!({})) };
            let rid = percent_encoding::percent_decode_str(rid).decode_utf8_lossy().into_owned();
            let ok = s.broker.decide_body(&rid, &body);
            return json_resp(if ok { 200 } else { 409 }, json!({"ok": ok}));
        }
        if let ["peer", "media", what] = segs.as_slice() {
            // Allow-list first: an unknown action never reaches the player.
            if ACTIONS.contains(what) {
                let (p, what) = (s.player.clone(), what.to_string());
                if let Ok(Some(v)) = tokio::task::spawn_blocking(move || Some(p?.press(&what))).await {
                    return json_resp(200, v);
                }
            }
            return json_resp(404, json!({"error": "not found"}));
        }
        if let ["peer", "permission", rid, "cancel"] = segs.as_slice() {
            let rid = percent_encoding::percent_decode_str(rid).decode_utf8_lossy().into_owned();
            return json_resp(200, json!({"ok": s.broker.cancel(&rid)}));
        }
    }
    json_resp(404, json!({"error": "not found"}))
}
