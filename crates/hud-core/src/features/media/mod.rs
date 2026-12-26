//! What the music player is playing, with the 0.8 s state cache, the per-song cover cache and the press flow.
//! The platform player (Windows' media controls; Spotify's or Music's AppleScript on the Mac) sits behind
//! [`Player`] so this logic runs anywhere.

pub mod cover;

use super::{Ask, Body, Feature, Reply, Topic};
use crate::api::{blocking, AppState};
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;

pub const MAX_AGE: Duration = Duration::from_millis(800);
pub const SETTLE: Duration = Duration::from_millis(250);
pub const ACTIONS: [&str; 3] = ["toggle", "next", "prev"];

/// A source of media state.
pub trait Player: Send + Sync {
    fn state(&self) -> Value;
    fn art(&self) -> Option<(String, Vec<u8>)>;
    fn press(&self, what: &str) -> Value;
}

/// `media.player` from the config root, lower-cased; empty for `auto` or unset.
pub fn player_pref(root: &serde_json::Map<String, Value>) -> String {
    let v = root.get("media").and_then(|m| m.get("player")).and_then(Value::as_str);
    let v = v.unwrap_or_default().trim().to_lowercase();
    if v == "auto" {
        String::new()
    } else {
        v
    }
}

#[derive(Default)]
struct Cache {
    state: Option<(Value, Instant)>,
    art_key: Option<String>,
    art: Option<(String, Vec<u8>)>,
}

pub struct Media {
    player: Arc<dyn Player>,
    max_age: Duration,
    settle: Duration,
    cache: Mutex<Cache>,
    /// How often the player has announced a change.
    news: watch::Sender<u64>,
}

impl Media {
    pub fn new(player: Arc<dyn Player>) -> Media {
        Media::with_timing(player, MAX_AGE, SETTLE)
    }

    pub fn with_timing(player: Arc<dyn Player>, max_age: Duration, settle: Duration) -> Media {
        Media {
            player,
            max_age,
            settle,
            cache: Mutex::new(Cache::default()),
            news: watch::Sender::default(),
        }
    }

    // The lock is never held while the player runs, so a slow player cannot block cache readers.
    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn now(&self, fresh: bool) -> Value {
        if !fresh {
            if let Some((v, at)) = &self.lock().state {
                if at.elapsed() < self.max_age {
                    return v.clone();
                }
            }
        }
        let before = *self.news.borrow();
        let v = self.player.state();
        let mut c = self.lock();
        if *self.news.borrow() == before {
            c.state = Some((v.clone(), Instant::now()));
        }
        v
    }

    /// The player says that something changed.
    pub fn announced(&self) {
        let mut c = self.lock();
        self.news.send_modify(|n| *n += 1);
        c.state = None;
    }

    /// (content type, bytes) of the current album cover, or `None`.
    pub fn cover(&self) -> Option<(String, Vec<u8>)> {
        let s = self.now(false);
        let part = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let key = format!("{}|{}", part("title"), part("artist"));
        {
            let c = self.lock();
            if c.art_key.as_deref() == Some(&key) {
                if let Some(a) = &c.art {
                    return Some(a.clone());
                }
            }
        }
        let art = self.player.art()?;
        let mut c = self.lock();
        c.art_key = Some(key);
        c.art = Some(art.clone());
        Some(art)
    }

    pub fn press(&self, what: &str) -> Value {
        if !ACTIONS.contains(&what) {
            return json!({"ok": false, "error": "unknown action"});
        }
        let res = self.player.press(what);
        std::thread::sleep(self.settle);
        let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
        json!({"ok": ok, "state": self.now(true)})
    }
}

/// The same song, and it went on by as much as the clock.
fn plays_on(old: &Value, new: &Value, secs: f64) -> bool {
    let secs_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let playing = new.get("playing") == Some(&Value::Bool(true));
    let at = |v: &Value| secs_of(v, "position") + if playing { secs_of(v, "age") } else { 0.0 };
    let went = at(new) - at(old) - if playing { secs } else { 0.0 };
    // players report their place in steps while they play; a paused one stands still
    went.abs() < if playing { 2.5 } else { 0.05 } && super::same_but(old, new, &["position", "age"])
}

/// The player of this machine, or of a paired one when a request names it.
pub struct Music(pub Option<Arc<Media>>);

#[async_trait]
impl Feature for Music {
    fn topics(&self) -> &'static [Topic] {
        const { &[
            Topic { live: Some(Duration::from_millis(1500)), told: Some(Duration::from_secs(5)), same: plays_on, ..Topic::new("media", "media", Duration::from_millis(1500)) },
            Topic::new("media_art", "media/art", Duration::from_millis(1500)),
        ] }
    }

    async fn read(&self, topic: &str, ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let from = core.elsewhere(ask.get("from").as_deref());
        let player = self.0.clone();
        if topic == "media_art" {
            let art = match (from, &core.peers) {
                (Some(m), Some(p)) => p.media_art(&m).await,
                (Some(_), None) => None,
                (None, _) => blocking(move || player?.cover()).await.flatten(),
            };
            let (status, (ctype, bytes)) = art.map_or_else(|| (404, ("text/plain".into(), Vec::new())), |a| (200, a));
            return Reply { status, body: Body::Bytes(ctype, bytes) };
        }
        let (state, machine) = match from {
            Some(m) => {
                let state = match &core.peers {
                    Some(p) => p.media(&m).await,
                    None => None,
                };
                if !state.as_ref().is_some_and(Value::is_object) {
                    return Reply::json(502, json!({"error": "peer"}));
                }
                (state, m)
            }
            None => (blocking(move || Some(player?.now(false))).await.flatten(), core.machine()),
        };
        Reply::found(state.map(|mut v| {
            if let Value::Object(o) = &mut v {
                o.insert("machine".into(), json!(machine));
            }
            v
        }))
    }

    /// Only this machine's player tells; one elsewhere is asked as before.
    fn news(&self, topic: &str, ask: &Ask<'_>, core: &AppState) -> Option<watch::Receiver<u64>> {
        let here = topic == "media" && core.elsewhere(ask.get("from").as_deref()).is_none();
        self.0.as_ref().filter(|_| here).map(|p| p.news.subscribe())
    }

    fn actions(&self) -> &'static [&'static str] {
        &["media/toggle", "media/next", "media/prev"]
    }

    async fn act(&self, action: &str, body: &Map<String, Value>, core: &Arc<AppState>) -> Reply {
        let what = action.trim_start_matches("media/").to_string();
        if let Some(m) = core.elsewhere(body.get("machine").and_then(Value::as_str)) {
            let v = match &core.peers {
                Some(p) => p.media_press(&m, &what).await,
                None => None,
            };
            return v.map_or_else(|| Reply::json(502, json!({"ok": false, "error": "peer"})), |v| Reply::json(200, v));
        }
        let player = self.0.clone();
        Reply::found(blocking(move || Some(player?.press(&what))).await.flatten())
    }
}
