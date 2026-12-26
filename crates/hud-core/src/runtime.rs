//! Wires the core together and runs it: local server, tracker polling, peer sync, helpers.
//! The window is in `hud-app`.

use crate::agents::{Agents, Reader};
use crate::api::{new_token, router, AppState};
use crate::broker::Broker;
use crate::config::{prepare_dev_config, Config, Paths};
use crate::features::brain::graph::Graph;
use crate::features::launch::SystemLauncher;
use crate::features::media::{player_pref, Media};
use crate::features::setup::Host;
use crate::features::system::SystemSampler;
use crate::features::usage::limits;
use crate::features::{self, Parts};
use crate::settings_sync::SettingsStore;
use crate::sync::{peer_router, PeerSync};
use crate::tracker::Tracker;
use crate::{logs, procs, server_info};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{File, TryLockError};
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Tailscale often connects after the HUD has started, at sign-in above all: so long until its address is asked for again.
const PEER_RETRY: Duration = Duration::from_secs(3);

/// The port for the other machines, on `sync.listen` or this machine's Tailscale address, never on every interface.
async fn peer_port(listen: Option<&str>, port: u16) -> std::io::Result<TcpListener> {
    let host = match listen {
        Some(host) => host.to_owned(),
        None => tailscale_ip().ok_or_else(|| std::io::Error::other("no Tailscale address yet"))?.to_string(),
    };
    TcpListener::bind((host.as_str(), port)).await
}

pub(crate) fn tailscale_ip() -> Option<std::net::Ipv4Addr> {
    // Connecting a UDP socket sends nothing; it only asks the OS which local address routes to
    // Tailscale's DNS address.
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("100.100.100.100:53").ok()?;
    match s.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if is_tailscale(ip) => Some(ip),
        _ => None,
    }
}

/// Tailscale hands out addresses in 100.64.0.0/10.
fn is_tailscale(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (b & 0xC0) == 64
}

pub struct RunOptions {
    pub dev: bool,
    /// The user's home folder; the settings folder (`data_folder.rs`) and `.claude/projects` live under it.
    pub home: PathBuf,
    pub ui_dir: PathBuf,
    /// The app around the server; `None` for a server alone.
    pub host: Option<Arc<dyn Host>>,
}

pub struct RunHandle {
    /// Nobody used the HUD here before: there was no `config.json`.
    pub fresh: bool,
    pub port: u16,
    pub token: String,
    pub paths: Paths,
    pub config: Arc<RwLock<Config>>,
    /// Permission requests waiting for an answer (the updater does not install while any is).
    pub broker: Arc<Broker>,
    /// The music player here, for an app that hears its announcements.
    pub player: Option<Arc<Media>>,
    stop: watch::Sender<bool>,
    cancel: Arc<AtomicBool>,
    tasks: Vec<JoinHandle<()>>,
    _lock: Option<File>,
}

#[allow(clippy::large_enum_variant)] // the handle is returned once, by value
pub enum Started {
    Running(RunHandle),
    AlreadyRunning,
}

impl RunHandle {
    /// Stop the servers and loops; in live mode remove our `server.json`.
    pub async fn shutdown(mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        let _ = self.stop.send(true);
        let end = tokio::time::Instant::now() + Duration::from_secs(3);
        for mut t in std::mem::take(&mut self.tasks) {
            if tokio::time::timeout_at(end, &mut t).await.is_err() {
                t.abort(); // a long-poll that will not finish
            }
        }
        if !self.paths.dev {
            server_info::remove_if_ours(&self.paths.server_info, &self.token);
        }
    }
}

impl Drop for RunHandle {
    /// Dropping without `shutdown` still stops the loops.
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.cancel.store(true, Ordering::SeqCst);
    }
}

fn wall_clock() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// How long a start waits for a lock whose holder does not answer: that HUD is ending, or still starting.
const LOCK_WAIT: Duration = Duration::from_secs(3);

/// The lock a running HUD holds in its data folder for as long as its process lives: two started shortly after one
/// another would both find no `server.json`. `None`: another HUD holds it. `Some(None)`: the folder cannot be locked, so
/// only `server.json` tells.
async fn take_lock(paths: &Paths) -> Option<Option<File>> {
    let open = || {
        std::fs::create_dir_all(&paths.data)?;
        File::options().write(true).create(true).truncate(false).open(paths.data.join("hud.lock"))
    };
    let Ok(file) = open() else { return Some(None) };
    let end = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Some(Some(file)),
            Err(TryLockError::Error(_)) => return Some(None),
            Err(TryLockError::WouldBlock) => {}
        }
        if server_info::already_running(&paths.server_info).await {
            return None;
        }
        if Instant::now() >= end {
            logs::append_capped(&paths.hud_log, "start: another HUD holds hud.lock but does not answer");
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// How long a start waits for the usual port: a HUD that ends takes its `server.json` away a moment before it lets go of it.
const PORT_WAIT: Duration = Duration::from_secs(2);

/// Listens on `port`, or on any other when that one stays taken.
async fn listen(port: u16, wait: Duration) -> std::io::Result<TcpListener> {
    let end = Instant::now() + wait;
    loop {
        match TcpListener::bind(("127.0.0.1", port)).await {
            Err(_) if Instant::now() < end => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(_) => return TcpListener::bind(("127.0.0.1", 0)).await,
            listening => return listening,
        }
    }
}

pub(crate) async fn stopped(mut rx: watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

/// So often the transcripts are looked at again while the unread ones are being read, which can take long.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// Brings the tracker up to date. New transcripts are read one by one without its lock, so the pages
/// get answers meanwhile; `go_on` is asked before each of them.
pub fn follow(tracker: &Mutex<Tracker>, now: f64, mut go_on: impl FnMut() -> bool) {
    let lock = || tracker.lock().unwrap_or_else(|e| e.into_inner());
    let started = Instant::now();
    let mut unread = lock().scan(now).into_iter();
    let (mut looked, mut read) = (started, HashSet::new());
    while let Some(u) = unread.next() {
        if !go_on() {
            return;
        }
        read.insert(u.path().to_owned());
        let done = u.read();
        lock().add(done);
        if looked.elapsed() >= LOOK_AGAIN {
            // the running sessions move on; no file is taken twice, so this ends
            let mut next = lock().scan(now + started.elapsed().as_secs_f64());
            next.retain(|u| !read.contains(u.path()));
            unread = next.into_iter();
            looked = Instant::now();
        }
    }
}

/// One poller tick: run `poll` on the tracker; a panic is logged to `hud.log` instead of killing the poller.
#[doc(hidden)]
pub fn poll_tick(state: &AppState, poll: impl FnOnce(&Mutex<Tracker>)) {
    if let Err(p) = catch_unwind(AssertUnwindSafe(|| poll(&state.tracker))) {
        logs::append_capped(
            &state.paths.hud_log,
            &format!("poll error: {}", panic_text(p.as_ref())),
        );
    }
}

fn spawn_poller(state: Arc<AppState>, cancel: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        while !cancel.load(Ordering::SeqCst) {
            state.choose_agents();
            poll_tick(&state, |t| follow(t, wall_clock(), || !cancel.load(Ordering::SeqCst)));
            for _ in 0..4 {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    });
}

pub async fn run(opts: RunOptions) -> anyhow::Result<Started> {
    let RunOptions { dev, home, ui_dir, host } = opts;
    let mut paths = if dev {
        Paths::dev(&home)
    } else {
        Paths::live(&home)
    };
    let Some(lock) = take_lock(&paths).await else {
        return Ok(Started::AlreadyRunning);
    };
    if dev {
        prepare_dev_config(&home)?;
    }
    // a HUD from before the lock holds none
    if server_info::already_running(&paths.server_info).await {
        return Ok(Started::AlreadyRunning);
    }
    // left by one that was ended: whoever listens there by now is no HUD, and the hook program would ask it
    let _ = std::fs::remove_file(&paths.server_info);
    crate::private_file::clear_leftovers(&paths.data);
    let loaded = Config::load(&paths.config);
    if let Some(copy) = &loaded.backup {
        let line = format!("settings: config.json could not be read, so the defaults are used; it is kept as {}", copy.display());
        logs::append_capped(&paths.hud_log, &line);
    }
    let (fresh, config) = (loaded.fresh, loaded.config);

    let listener = listen(paths.local_port, PORT_WAIT).await?;
    let port = listener.local_addr()?.port();
    paths.local_port = port; // the usual one may be taken; module pages name the port they are served from

    let sampler =
        tokio::task::spawn_blocking(|| SystemSampler::start(Duration::from_secs(2))).await?;
    let folders = config.brain.folders.iter().map(PathBuf::from).collect();
    if let Some(dir) = config.brain.extra.get("status_dir").and_then(Value::as_str) {
        crate::features::brain::graph::set_status_dir(dir, &home);
    }
    let mut graph = Graph::with_home(folders, home.clone());
    let watching = match crate::platform::WATCHES_TREES.then(|| graph.watch()) {
        Some(Ok(())) => "brain: watching the projects folders for changes".to_owned(),
        Some(Err(e)) => format!("brain: live updates missing (file watcher: {e})"),
        None => "brain: no file watcher on Linux; the projects folders are read once a minute".to_owned(),
    };
    logs::append_capped(&paths.hud_log, &watching);
    let player = crate::platform::player(&player_pref(&config.extra)).map(|p| Arc::new(Media::new(p)));
    let sync = PeerSync::new(&config.sync);
    let (peer_on, listen) = (
        sync.enabled() && (!dev || config.sync.dev_peer),
        config.sync.listen.clone(),
    );
    for p in crate::perm_card::bad_patterns(&config.permissions) {
        logs::append_capped(
            &paths.hud_log,
            &format!("permissions.risky: invalid pattern skipped: {p}"),
        );
    }
    for v in crate::sync::extra_cidrs(&config.sync).1 {
        logs::append_capped(
            &paths.hud_log,
            &format!("sync.allowed_cidrs: invalid range skipped: {v}"),
        );
    }
    let (agents, refused) = Agents::with_described(&paths.agents());
    for r in refused {
        logs::append_capped(&paths.hud_log, &format!("agents: not taken: {r}"));
    }
    let permissions = config.permissions.clone();
    let config = Arc::new(RwLock::new(config));
    let launcher = Arc::new(SystemLauncher);
    let store = SettingsStore::new(config.clone(), paths.config.clone());
    let sync = Arc::new(sync.with_settings(Arc::new(store)));
    let token = new_token();
    let broker = Arc::new(Broker::new().with_permissions(permissions));
    let claude_sessions = home.join(".claude").join("sessions");
    let (stop, rx) = watch::channel(false);
    let state = Arc::new(AppState {
        tracker: std::sync::Mutex::new(
            Tracker::new(Reader::Claude.root(&home), Some(Arc::new(move || procs::agent_dirs(&claude_sessions))))
                .with(Reader::Codex, Reader::Codex.root(&home))
                .with(Reader::Antigravity, Reader::Antigravity.root(&home)),
        ),
        broker: broker.clone(),
        agents: Arc::new(agents),
        config: config.clone(),
        peers: Some(sync.clone()),
        features: features::all(Parts {
            home: home.clone(),
            player: player.clone(),
            sampler: Some(sampler),
            graph: Some(graph),
            launcher: Some(launcher.clone()),
            limits: Some(limits::anthropic(&home)),
            antigravity: Some(limits::antigravity(launcher)),
            host,
        }),
        token: token.clone(),
        paths: paths.clone(),
        ui_dir,
        clock: Arc::new(wall_clock),
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: stop.clone(),
    });

    server_info::write(&paths.server_info, port, &token)?;

    let cancel = Arc::new(AtomicBool::new(false));
    let mut tasks = Vec::new();

    let app = router(state.clone());
    let r = rx.clone();
    tasks.push(tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(stopped(r))
            .await;
    }));

    spawn_poller(state.clone(), cancel.clone());
    for f in &state.features {
        tasks.extend(f.start(&state, &rx));
    }

    if peer_on {
        let (s1, s2) = (state.clone(), state.clone());
        let local: Arc<dyn Fn() -> Value + Send + Sync> = Arc::new(move || {
            let snap = s1.snapshot((s1.clock)());
            let mut v = serde_json::to_value(&snap).unwrap_or(json!({}));
            v["permissions"] = json!(s1.broker.pending());
            v["plans"] = json!(s1.plans(snap.now));
            v["limits"] = s1.limits.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or(Value::Null);
            v
        });
        let history: Arc<dyn Fn() -> Vec<Value> + Send + Sync> = Arc::new(move || {
            let rows = s2.history((s2.clock)());
            rows.iter()
                .filter_map(|r| serde_json::to_value(r).ok())
                .collect()
        });
        let app = peer_router(
            sync.clone(),
            local,
            history,
            state.broker.clone(),
            player.clone(),
        );
        let (port, log, r) = (paths.peer_port, paths.hud_log.clone(), rx.clone());
        let mut open = peer_port(listen.as_deref(), port).await;
        if let Err(e) = &open {
            logs::append_capped(&log, &format!("peer server waits: {e}"));
        }
        tasks.push(tokio::spawn(async move {
            let l = loop {
                if let Ok(l) = open {
                    break l;
                }
                tokio::select! {
                    _ = stopped(r.clone()) => return,
                    _ = tokio::time::sleep(PEER_RETRY) => {}
                }
                open = peer_port(listen.as_deref(), port).await;
                if open.is_ok() {
                    logs::append_capped(&log, "peer server runs now");
                }
            };
            let svc = app.into_make_service_with_connect_info::<SocketAddr>();
            let _ = axum::serve(l, svc).with_graceful_shutdown(stopped(r)).await;
        }));
        let r = rx.clone();
        tasks.push(tokio::spawn(async move {
            tokio::select! {
                _ = stopped(r) => {}
                _ = sync.keep_polling() => {}
            }
        }));
    }

    Ok(Started::Running(RunHandle {
        fresh,
        port,
        token,
        paths,
        config,
        broker,
        player,
        stop,
        cancel,
        tasks,
        _lock: lock,
    }))
}

/// The folder holding the dashboard pages: `HUD_UI` if set, else `ui/` next to the executable,
/// else, only when the exe sits inside a directory named `target` (a dev build), `ui/` of the nearest
/// ancestor whose `Cargo.toml` declares a `[workspace]`.
/// Never looks above that workspace root, so a planted `ui/` higher up cannot be served.
pub fn find_ui_dir(exe: &Path) -> Option<PathBuf> {
    let has_index = |p: &Path| p.join("index.html").is_file();
    if let Some(p) = std::env::var_os("HUD_UI")
        .map(PathBuf::from)
        .filter(|p| has_index(p))
    {
        return Some(p);
    }
    let dir = exe.parent()?;
    let beside = dir.join("ui");
    if has_index(&beside) {
        return Some(beside);
    }
    if !dir
        .ancestors()
        .any(|d| d.file_name().is_some_and(|n| n == "target"))
    {
        return None;
    }
    let root = dir.ancestors().find(|d| {
        std::fs::read_to_string(d.join("Cargo.toml"))
            .is_ok_and(|t| t.lines().any(|l| l.trim() == "[workspace]"))
    })?;
    Some(root.join("ui")).filter(|u| has_index(u))
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_stop_waits_three_seconds_in_all() {
        let tmp = tempfile::tempdir().unwrap();
        let stuck = || tokio::spawn(std::future::pending::<()>());
        let handle = RunHandle {
            fresh: false,
            port: 0,
            token: String::new(),
            paths: Paths::dev(tmp.path()),
            config: Arc::new(RwLock::new(Config::defaults())),
            broker: Arc::new(Broker::new()),
            player: None,
            stop: watch::channel(false).0,
            cancel: Default::default(),
            tasks: vec![stuck(), stuck(), stuck()],
            _lock: None,
        };
        let from = tokio::time::Instant::now();
        handle.shutdown().await;
        assert_eq!(from.elapsed().as_secs(), 3);
    }
}

#[cfg(test)]
mod listen_tests {
    use super::*;

    #[test]
    fn only_tailscale_range_counts_as_tailscale() {
        assert!(is_tailscale("100.101.102.103".parse().unwrap()));
        assert!(is_tailscale("100.64.0.1".parse().unwrap()));
        assert!(is_tailscale("100.127.255.254".parse().unwrap()));
        assert!(!is_tailscale("100.128.0.1".parse().unwrap()));
        assert!(!is_tailscale("100.63.255.255".parse().unwrap()));
        assert!(!is_tailscale("192.168.1.10".parse().unwrap()));
    }

    #[tokio::test]
    async fn without_an_address_of_its_own_it_never_takes_every_interface() {
        if let Ok(l) = peer_port(None, 0).await {
            assert!(matches!(l.local_addr().unwrap().ip(), std::net::IpAddr::V4(ip) if is_tailscale(ip)));
        }
    }

    #[tokio::test]
    async fn the_usual_port_is_taken_once_the_hud_before_lets_go_of_it() {
        let before = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = before.local_addr().unwrap().port();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(before);
        });
        assert_eq!(listen(port, Duration::from_secs(20)).await.unwrap().local_addr().unwrap().port(), port);
    }

    #[tokio::test]
    async fn another_port_serves_when_the_usual_one_stays_taken() {
        let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = other.local_addr().unwrap().port();
        assert_ne!(listen(port, Duration::from_millis(200)).await.unwrap().local_addr().unwrap().port(), port);
    }
}
