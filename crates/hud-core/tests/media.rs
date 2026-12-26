use hud_core::features::media::{Media, Player};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Fake {
    state: Mutex<Value>,
    art: Mutex<Option<(String, Vec<u8>)>>,
    press: Mutex<Value>,
    state_calls: AtomicUsize,
    art_calls: AtomicUsize,
    press_calls: AtomicUsize,
}

impl Fake {
    fn new(state: Value) -> Arc<Fake> {
        Arc::new(Fake {
            state: Mutex::new(state),
            art: Mutex::new(Some(("image/png".into(), vec![1, 2, 3]))),
            press: Mutex::new(json!({"ok": true})),
            state_calls: AtomicUsize::new(0),
            art_calls: AtomicUsize::new(0),
            press_calls: AtomicUsize::new(0),
        })
    }
}

impl Player for Fake {
    fn state(&self) -> Value {
        self.state_calls.fetch_add(1, Ordering::SeqCst);
        self.state.lock().unwrap().clone()
    }
    fn art(&self) -> Option<(String, Vec<u8>)> {
        self.art_calls.fetch_add(1, Ordering::SeqCst);
        self.art.lock().unwrap().clone()
    }
    fn press(&self, _what: &str) -> Value {
        self.press_calls.fetch_add(1, Ordering::SeqCst);
        self.press.lock().unwrap().clone()
    }
}

fn media(f: &Arc<Fake>) -> Media {
    Media::with_timing(f.clone(), Duration::from_secs(60), Duration::ZERO)
}

fn song(title: &str) -> Value {
    json!({"ok": true, "open": true, "title": title, "artist": "A"})
}

#[test]
fn state_is_cached_for_max_age() {
    let f = Fake::new(song("t"));
    let m = media(&f);
    m.now(false);
    m.now(false);
    assert_eq!(f.state_calls.load(Ordering::SeqCst), 1);
    m.now(true);
    assert_eq!(f.state_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn art_rereads_only_when_song_changes() {
    let f = Fake::new(song("one"));
    let m = Media::with_timing(f.clone(), Duration::ZERO, Duration::ZERO);
    assert_eq!(m.cover().unwrap().1, vec![1, 2, 3]);
    m.cover();
    assert_eq!(f.art_calls.load(Ordering::SeqCst), 1);
    *f.state.lock().unwrap() = song("two");
    m.cover();
    assert_eq!(f.art_calls.load(Ordering::SeqCst), 2);

    let f = Fake::new(song("one"));
    *f.art.lock().unwrap() = None;
    let m = Media::with_timing(f.clone(), Duration::ZERO, Duration::ZERO);
    assert!(m.cover().is_none());
    assert!(m.cover().is_none());
    assert_eq!(f.art_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn press_unknown_action() {
    let f = Fake::new(song("t"));
    let m = media(&f);
    assert_eq!(
        m.press("eject"),
        json!({"ok": false, "error": "unknown action"})
    );
    assert_eq!(f.press_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn press_returns_fresh_state() {
    let f = Fake::new(song("t"));
    let m = media(&f);
    m.now(false);
    *f.state.lock().unwrap() = song("next");
    assert_eq!(m.press("next"), json!({"ok": true, "state": song("next")}));
    assert_eq!(f.state_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn press_when_closed() {
    let f = Fake::new(json!({"ok": true, "open": false}));
    *f.press.lock().unwrap() = json!({"ok": false, "error": "Spotify is not open"});
    let m = media(&f);
    assert_eq!(
        m.press("toggle"),
        json!({"ok": false, "state": {"ok": true, "open": false}})
    );
}

#[test]
fn an_announced_change_is_read_at_once() {
    let f = Fake::new(song("old"));
    let m = media(&f);
    m.now(false);
    *f.state.lock().unwrap() = song("new");
    assert_eq!(m.now(false)["title"], "old", "from the cache");
    m.announced();
    assert_eq!(m.now(false)["title"], "new");
}

/// The player answered just before it announced the next song.
#[test]
fn an_answer_from_before_the_announcement_is_not_kept() {
    struct Slow(Mutex<Option<Arc<Media>>>, AtomicUsize);
    impl Player for Slow {
        fn state(&self) -> Value {
            let n = self.1.fetch_add(1, Ordering::SeqCst);
            if let Some(m) = self.0.lock().unwrap().take() {
                m.announced();
            }
            json!({"n": n})
        }
        fn art(&self) -> Option<(String, Vec<u8>)> {
            None
        }
        fn press(&self, _what: &str) -> Value {
            Value::Null
        }
    }
    let p = Arc::new(Slow(Mutex::new(None), AtomicUsize::new(0)));
    let m = Arc::new(Media::with_timing(p.clone(), Duration::from_secs(60), Duration::ZERO));
    *p.0.lock().unwrap() = Some(m.clone());
    m.now(false);
    assert_eq!(m.now(false)["n"], 1);
    assert_eq!(m.now(false)["n"], 1);
}
