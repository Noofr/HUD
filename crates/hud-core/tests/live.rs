//! The live line: each topic once, then only what changed, for as long as somebody listens.
use async_trait::async_trait;
use hud_core::api::{new_token, router, AppState};
use hud_core::broker::Broker;
use hud_core::config::{Config, Paths};
use hud_core::features::{all, live_same, Ask, Feature, Parts, Reply, Topic};
use hud_core::tracker::Tracker;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// `count` answers `n` and is read every 20 ms; `slow` takes two seconds; `quiet` is not for the line or for modules.
#[derive(Default)]
struct Fake {
    n: AtomicI64,
    reads: AtomicUsize,
    news: watch::Sender<u64>,
}

#[async_trait]
impl Feature for Fake {
    fn topics(&self) -> &'static [Topic] {
        const {
            &[
                Topic { live: Some(Duration::from_millis(20)), told: Some(Duration::from_secs(9)), ..Topic::new("count", "fake/count", Duration::from_secs(9)) },
                Topic { live: Some(Duration::from_millis(20)), ..Topic::new("slow", "slow", Duration::from_secs(9)) },
                Topic::new("quiet", "quiet", Duration::from_secs(9)),
            ]
        }
    }
    async fn read(&self, topic: &str, ask: &Ask<'_>, _core: &Arc<AppState>) -> Reply {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if topic == "slow" {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        let n = self.n.load(Ordering::SeqCst);
        Reply::json(if n < 0 { 502 } else { 200 }, json!({"n": n, "now": ask.now, "from": ask.get("from")}))
    }
    fn news(&self, topic: &str, _ask: &Ask<'_>, _core: &AppState) -> Option<watch::Receiver<u64>> {
        (topic == "count").then(|| self.news.subscribe())
    }
}

struct Hud {
    _tmp: tempfile::TempDir,
    base: String,
    core: Arc<AppState>,
    fake: Arc<Fake>,
}

async fn hud() -> Hud {
    hud_with(Parts::default()).await
}

async fn hud_with(parts: Parts) -> Hud {
    let tmp = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let mut features = all(parts);
    features.push(fake.clone());
    let started = Instant::now();
    let core = Arc::new(AppState {
        tracker: Mutex::new(Tracker::new(tmp.path().join("t"), None)),
        broker: Arc::new(Broker::new()),
        agents: Default::default(),
        config: Arc::new(RwLock::new(Config::defaults())),
        peers: None,
        features,
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: new_token(),
        paths: Paths::dev(tmp.path()),
        ui_dir: tmp.path().join("ui"),
        clock: Arc::new(move || 1000.0 + started.elapsed().as_secs_f64()),
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let app = router(core.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    Hud { _tmp: tmp, base, core, fake }
}

struct Line {
    r: reqwest::Response,
    rest: String,
}

impl Hud {
    async fn ask(&self, query: &str) -> reqwest::Response {
        reqwest::Client::new().get(format!("{}/api/live{query}", self.base)).header("x-hud-token", &self.core.token).send().await.unwrap()
    }
    async fn listen(&self, query: &str) -> Line {
        let r = self.ask(query).await;
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "application/x-ndjson");
        assert_eq!((&r.headers()["cache-control"], &r.headers()["x-content-type-options"]), (&"no-store".parse().unwrap(), &"nosniff".parse().unwrap()));
        Line { r, rest: String::new() }
    }
}

impl Hud {
    /// Waits until the topic has been read more than three times. A busy computer takes longer than the 20 ms each.
    async fn read_often(&self) {
        let mut left = 3000;
        while self.fake.reads.load(Ordering::SeqCst) <= 3 {
            left -= 1;
            assert!(left > 0, "it is not read again");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

impl Line {
    /// The next line, or `None` once the server has ended the answer.
    async fn text(&mut self) -> Option<String> {
        loop {
            if let Some((line, rest)) = self.rest.split_once('\n') {
                let line = line.to_string();
                self.rest = rest.to_string();
                return Some(line);
            }
            self.rest += std::str::from_utf8(&self.r.chunk().await.unwrap()?).unwrap();
        }
    }
    async fn next(&mut self) -> Value {
        let text = tokio::time::timeout(Duration::from_secs(60), self.text()).await.expect("nothing came").expect("ended");
        serde_json::from_str(&text).unwrap()
    }
    async fn silent_for(&mut self, ms: u64) -> bool {
        tokio::time::timeout(Duration::from_millis(ms), self.text()).await.is_err()
    }
}

#[tokio::test]
async fn sends_each_topic_once_then_only_changes() {
    let hud = hud().await;
    let mut line = hud.listen("?topic=fake/count%3Ffrom%3DP%2520C").await;
    let first = line.next().await;
    assert_eq!((&first["t"], &first["v"]["n"], &first["v"]["from"]), (&json!("fake/count?from=P%20C"), &json!(0), &json!("P C")));
    assert!(first.get("s").is_none());
    assert!(line.silent_for(200).await, "only the clock moved");
    hud.read_often().await;
    hud.fake.n.store(7, Ordering::SeqCst);
    assert_eq!(line.next().await["v"]["n"], 7);
    hud.fake.n.store(-1, Ordering::SeqCst);
    let failed = line.next().await;
    assert_eq!((&failed["s"], &failed["v"]["n"]), (&json!(502), &json!(-1)));
}


#[tokio::test]
async fn what_tells_of_its_changes_is_asked_less_often() {
    let hud = hud().await;
    let mut line = hud.listen("?topic=fake/count").await;
    line.next().await;
    assert!(line.silent_for(200).await);
    hud.read_often().await; // it has not shown yet that it tells
    for n in [7, 8] {
        hud.fake.n.store(n, Ordering::SeqCst);
        hud.fake.news.send_modify(|n| *n += 1);
        assert_eq!(line.next().await["v"]["n"], n);
        let before = hud.fake.reads.load(Ordering::SeqCst);
        assert!(line.silent_for(200).await);
        assert_eq!(hud.fake.reads.load(Ordering::SeqCst), before);
    }
    let mut late = hud.listen("?topic=fake/count").await;
    late.next().await;
    let before = hud.fake.reads.load(Ordering::SeqCst);
    assert!(late.silent_for(200).await);
    assert_eq!(hud.fake.reads.load(Ordering::SeqCst), before, "who comes later knows it too");
}

#[tokio::test]
async fn a_request_arrives_at_once_and_its_answer_too() {
    let hud = hud().await;
    let mut line = hud.listen("?topic=state&topic=state%3Ffor%3Dmodule").await;
    let (a, b) = (line.next().await, line.next().await);
    let (own, module) = if a["t"] == "state" { (a, b) } else { (b, a) };
    assert!(own["v"].get("settings_rev").is_some() && module["v"].get("settings_rev").is_none());
    tokio::time::sleep(Duration::from_millis(50)).await; // well before the next read
    let at = Instant::now();
    let id = hud.core.broker.add(json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "/w/p", "session_id": "s"}));
    for _ in 0..2 {
        let got = line.next().await;
        let one = &got["v"]["permissions"][0];
        assert_eq!(one["tool"], "Bash");
        assert_eq!(one.get("id"), (got["t"] == "state").then(|| json!(id)).as_ref());
    }
    assert!(hud.core.broker.decide(&id, "allow"));
    for _ in 0..2 {
        assert_eq!(line.next().await["v"]["permissions"], json!([]));
    }
    let id = hud.core.broker.add(json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}));
    line.next().await;
    line.next().await;
    hud.core.broker.cancel(&id);
    line.next().await;
    assert!(at.elapsed() < Duration::from_secs(3), "{:?}", at.elapsed()); // read once a second, the four changes would take longer
}

#[tokio::test(start_paused = true)]
async fn an_empty_line_when_nothing_happens_for_ten_seconds() {
    let hud = hud().await;
    let from = tokio::time::Instant::now(); // before the server starts to count
    let mut line = hud.listen("?topic=git").await;
    // no limit on the wait either: the paused clock runs ahead of what is on its way
    while !line.text().await.expect("ended").is_empty() {}
    // no upper limit: the paused clock runs ahead while the line is on its way, further on a busy computer
    assert!(from.elapsed() >= Duration::from_secs(10), "{:?}", from.elapsed());
}

#[tokio::test]
async fn refuses_what_is_not_on_the_line() {
    let hud = hud().await;
    let many: String = (0..41).map(|i| format!("&topic=state%3Fx%3D{i}")).collect();
    for (query, status) in [
        ("", 404),
        ("?topic=", 404),
        ("?topic=nope", 404),
        ("?topic=state&topic=nope", 404),
        ("?topic=quiet", 404),
        ("?topic=graph", 404),
        ("?topic=launch", 404),
        ("?topic=media/art", 404),
        ("?topic=layout", 404),
        ("?topic=fake/count%3Ffor%3Dmodule", 403),
        ("?topic=setup%3Ffor%3Dmodule", 403),
        ("?topic=state&for=module", 403),
        (&format!("?topic=state{many}"), 400),
    ] {
        assert_eq!(hud.ask(query).await.status(), status, "{query:.60}");
    }
    let r = reqwest::Client::new().get(format!("{}/api/live?topic=state", hud.base)).send().await.unwrap();
    assert_eq!(r.status(), 403, "without the token");
}

#[tokio::test]
async fn reading_stops_when_nobody_listens() {
    let hud = hud().await;
    let mut line = hud.listen("?topic=fake/count").await;
    line.next().await;
    drop(line);
    // the task that reads holds the only listener for the topic's news
    let mut left = 3000;
    while hud.fake.news.receiver_count() > 0 {
        left -= 1;
        assert!(left > 0, "it is still read for nobody");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let reads = hud.fake.reads.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(hud.fake.reads.load(Ordering::SeqCst), reads);
}

#[tokio::test]
async fn a_slow_topic_does_not_hold_the_others() {
    let hud = hud().await;
    let mut line = hud.listen("?topic=slow&topic=fake/count&topic=state").await;
    let got = [line.next().await["t"].clone(), line.next().await["t"].clone()];
    assert!(!got.contains(&json!("slow")), "{got:?}");
    assert_eq!(line.next().await["t"], "slow");
}

#[tokio::test]
async fn ends_when_the_hud_stops() {
    let hud = hud().await;
    let mut line = hud.listen("?topic=slow&topic=state").await;
    assert_eq!(line.next().await["t"], "state");
    hud.core.stop.send_replace(true);
    // a line that goes on would say something at the latest after ten quiet seconds
    let next = tokio::time::timeout(Duration::from_secs(60), line.text()).await;
    assert_eq!(next.expect("goes on"), None);
}

#[test]
fn a_time_that_only_wobbled_is_the_same() {
    let state = |now: f64, last: f64, phase: &str| json!({"now": now, "sessions": [{"id": "a", "last_ts": last, "phase": phase, "agents": [{"started": last}]}]});
    let old = state(10.0, 5.0, "working");
    assert!(live_same(&old, &state(90.0, 6.9, "working"), 80.0));
    assert!(!live_same(&old, &state(11.0, 7.1, "working"), 1.0));
    assert!(!live_same(&old, &state(11.0, 5.0, "idle"), 1.0));
    assert!(!live_same(&old, &json!({"now": 10.0}), 1.0));
    assert!(!live_same(&json!({"pct": 1.0}), &json!({"pct": 1.5}), 1.0), "only times may wobble");
    assert!(!live_same(&json!({"last_ts": 1.0}), &json!({"last_ts": null}), 1.0));
}

#[test]
fn a_song_that_plays_on_and_an_age_that_grows_are_the_same() {
    let list = all(Parts::default());
    let same = |name: &str| list.iter().flat_map(|f| f.topics()).find(|t| t.name == name).unwrap().same;
    let song = |title: &str, playing: bool, pos: f64, age: f64| json!({"ok": true, "title": title, "playing": playing, "position": pos, "age": age});
    let media = same("media");
    assert!(media(&song("A", true, 10.0, 0.5), &song("A", true, 41.0, 0.0), 30.0));
    assert!(!media(&song("A", true, 10.0, 0.0), &song("A", true, 10.0, 0.0), 30.0), "it stopped moving");
    assert!(!media(&song("A", true, 10.0, 0.0), &song("A", true, 80.0, 0.0), 1.5), "somebody jumped ahead");
    assert!(media(&song("A", false, 10.0, 1.0), &song("A", false, 10.0, 31.0), 30.0), "paused");
    assert!(!media(&song("A", false, 10.0, 1.0), &song("A", false, 10.3, 0.0), 30.0), "moved while paused");
    assert!(!media(&song("A", true, 10.0, 0.0), &song("B", true, 11.5, 0.0), 1.5));
    assert!(!media(&song("A", true, 10.0, 0.0), &song("A", false, 10.0, 0.0), 0.1));
    assert!(media(&json!({"ok": true, "open": false}), &json!({"ok": true, "open": false}), 5.0));
}
