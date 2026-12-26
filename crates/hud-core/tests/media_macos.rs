//! Spotify on the Mac: parsing what the `osascript` scripts print and the errors they fail with,
//! the cover URL check, and that an unknown press never runs a script. Nothing here starts
//! `osascript` or touches Spotify.
#![cfg(target_os = "macos")]

use hud_core::features::media::cover::allowed;
use hud_core::platform::player::{
    parse_press, parse_state, script_error, AUTOMATION_REASON, SEP,
};
use serde_json::json;

fn line(fields: &[&str]) -> String {
    fields.join(&SEP.to_string()) + "\n"
}

#[test]
fn not_running_is_closed() {
    assert_eq!(parse_state("closed\n"), json!({"ok": true, "open": false}));
}

#[test]
fn paused_song() {
    let out = line(&["Song", "Artist", "Album", "paused", "12.5", "215000"]);
    assert_eq!(
        parse_state(&out),
        json!({"ok": true, "open": true, "title": "Song", "artist": "Artist", "album": "Album",
               "playing": false, "position": 12.5, "duration": 215.0, "age": 0.0})
    );
}

#[test]
fn playing_song_rounds_to_tenths_and_ms_become_seconds() {
    let out = line(&["Song", "Artist", "Album", "playing", "61.2345", "183456"]);
    let v = parse_state(&out);
    assert_eq!(v["playing"], json!(true));
    assert_eq!(v["position"], json!(61.2));
    assert_eq!(v["duration"], json!(183.5));
    assert_eq!(v["age"], json!(0.0));
}

#[test]
fn decimal_comma_locale() {
    let out = line(&["S", "A", "B", "playing", "7,25", "1000"]);
    let v = parse_state(&out);
    assert_eq!(v["position"], json!(7.3));
    assert_eq!(v["duration"], json!(1.0));
}

#[test]
fn titles_with_commas_quotes_and_spaces_survive() {
    let title = r#"Hello, "World" (feat. O'Neil), Pt. 2 "#;
    let out = line(&[title, "A, B & C", "\"Q\"", "playing", "0", "0"]);
    let v = parse_state(&out);
    assert_eq!(v["title"], json!(title));
    assert_eq!(v["artist"], json!("A, B & C"));
    assert_eq!(v["album"], json!("\"Q\""));
}

#[test]
fn stopped_with_no_track() {
    let out = line(&["", "", "", "stopped", "0", "0"]);
    assert_eq!(
        parse_state(&out),
        json!({"ok": true, "open": true, "title": "", "artist": "", "album": "",
               "playing": false, "position": 0.0, "duration": 0.0, "age": 0.0})
    );
}

#[test]
fn garbage_is_an_error() {
    for bad in [
        "",
        "\n",
        "a\u{1f}b",
        "S\u{1f}A\u{1f}B\u{1f}playing\u{1f}x\u{1f}1",
    ] {
        let v = parse_state(bad);
        assert_eq!(v["ok"], json!(false), "{bad:?}");
        assert!(v["error"].is_string());
    }
}

#[test]
fn press_answers() {
    assert_eq!(parse_press("ok\n"), json!({"ok": true}));
    assert_eq!(
        parse_press("closed\n"),
        json!({"ok": false, "error": "Spotify is not open"})
    );
    assert_eq!(parse_press("huh")["ok"], json!(false));
}

#[test]
fn only_spotify_cdn_art_is_fetched() {
    assert!(allowed(
        "https://i.scdn.co/image/ab67616d0000b273abc"
    ));
    assert!(!allowed("http://i.scdn.co/image/x"));
    assert!(!allowed("https://i.scdn.co.evil.com/image/x"));
    assert!(!allowed("https://evil.com/https://i.scdn.co/"));
    assert!(!allowed(""));
}

#[test]
fn unknown_press_never_runs() {
    use hud_core::{features::media::Player, platform::player::MacPlayer};
    assert_eq!(
        MacPlayer.press("eject"),
        json!({"ok": false, "error": "unknown action"})
    );
}

#[test]
fn automation_refusal_has_a_reason() {
    for err in [
        "music: 0:120: execution error: Not authorized to send Apple events to Spotify. (-1743)",
        "music: execution error: (-1743)",
        "music: Not authorized to send Apple events to Spotify.",
    ] {
        let v = script_error(err);
        assert_eq!(v["ok"], json!(false), "{err:?}");
        assert_eq!(v["error"], json!(err));
        assert_eq!(v["reason"], json!(AUTOMATION_REASON));
    }
}

#[test]
fn other_script_errors_have_no_reason() {
    for err in [
        "music timed out",
        "music: osascript failed",
        "music: execution error: Spotify got an error (-600)",
    ] {
        let v = script_error(err);
        assert_eq!(v, json!({"ok": false, "error": err}), "{err:?}");
    }
}
