//! The real Windows media controls. Every answer here is the closed one, so each test skips
//! when a player is open: a press would play or pause the music of whoever is there.
#![cfg(windows)]

use hud_core::{features::media::Player, platform::player::WinPlayer};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// True (after a skip note) when a player is open, so the test must not run.
fn spotify_open(test: &str) -> bool {
    let open = WinPlayer::start().state()["open"] == json!(true);
    if open {
        println!("skip {test}: a player is open on this machine");
    }
    open
}

/// Whether the answer is the closed one. Another one is no failure when a player was opened while the test ran.
fn closed<T: PartialEq + std::fmt::Debug>(test: &str, got: T, want: T) {
    if got != want && !spotify_open(test) {
        assert_eq!(got, want);
    }
}

#[test]
fn state_without_spotify_is_closed() {
    if spotify_open("state_without_spotify_is_closed") {
        return;
    }
    closed(
        "state_without_spotify_is_closed",
        WinPlayer::start().state(),
        json!({"ok": true, "open": false}),
    );
}

#[test]
fn press_without_spotify() {
    if spotify_open("press_without_spotify") {
        return;
    }
    closed(
        "press_without_spotify",
        WinPlayer::start().press("toggle"),
        json!({"ok": false, "error": "No music player is open"}),
    );
}

#[test]
fn art_without_spotify_is_none() {
    if spotify_open("art_without_spotify_is_none") {
        return;
    }
    closed("art_without_spotify_is_none", WinPlayer::start().art(), None);
}

#[test]
fn many_calls_from_threads() {
    if spotify_open("many_calls_from_threads") {
        return;
    }
    let p = Arc::new(WinPlayer::start());
    let t0 = Instant::now();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let p = p.clone();
            std::thread::spawn(move || (0..5).map(|_| p.state()).collect::<Vec<_>>())
        })
        .collect();
    for h in handles {
        for v in h.join().unwrap() {
            closed(
                "many_calls_from_threads",
                v,
                json!({"ok": true, "open": false}),
            );
        }
    }
    assert!(
        t0.elapsed() < Duration::from_secs(60),
        "took {:?}",
        t0.elapsed()
    );
}

#[test]
fn platform_player_is_present() {
    if spotify_open("platform_player_is_present") {
        return;
    }
    let p = hud_core::platform::player("").expect("a player on Windows");
    closed(
        "platform_player_is_present",
        p.state(),
        json!({"ok": true, "open": false}),
    );
}
