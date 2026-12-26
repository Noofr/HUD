//! Spotify (and Apple Music) on the Mac through `osascript`; what follows holds for both apps. Every script checks `application "Spotify" is running`
//! first and only then talks to Spotify (compiled late through `run script`, so even a missing
//! Spotify.app is never looked up), so reading or pressing never launches it. Each `osascript`
//! run is killed after 3 s; the cover is fetched from Spotify's CDN with a 5 s timeout.

use crate::features::media::{cover, Player};
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Joins the fields of the state line (ASCII unit separator, never in a song title).
pub const SEP: char = '\u{1f}';
const OSASCRIPT: &str = "/usr/bin/osascript";
const SCRIPT_WAIT: Duration = Duration::from_secs(3);
const NOT_OPEN: &str = "Spotify is not open";
/// What the dashboard shows when macOS refuses to let the HUD script Spotify.
/// "title: how to fix it", short because the music module is narrow (Privacy & Security is in System Settings).
pub const AUTOMATION_REASON: &str = "Spotify needs permission: Privacy & Security → Automation";

/// Prints `closed`, or title, artist, album, player state, position (s) and duration (ms) joined
/// by [`SEP`].
const STATE_INNER: &str = r#"set sep to character id 31
tell application "Spotify"
	set playerState to player state as text
	try
		set t to current track
		set out to (name of t) & sep & (artist of t) & sep & (album of t) & sep & playerState & sep & (player position as text) & sep & ((duration of t) as text)
	on error
		set out to "" & sep & "" & sep & "" & sep & playerState & sep & "0" & sep & "0"
	end try
end tell
return out"#;

/// The same line from Music, whose durations are seconds (sent as ms, like Spotify's).
const MUSIC_STATE_INNER: &str = r#"set sep to character id 31
tell application "Music"
	set playerState to player state as text
	try
		set t to current track
		set pos to 0
		set dur to 0
		try
			set pos to player position + 0
		end try
		try
			set dur to (duration of t) * 1000
		end try
		set out to (name of t) & sep & (artist of t) & sep & (album of t) & sep & playerState & sep & (pos as text) & sep & (dur as text)
	on error
		set out to "" & sep & "" & sep & "" & sep & playerState & sep & "0" & sep & "0"
	end try
end tell
return out"#;

const ART_INNER: &str = r#"tell application "Spotify"
	try
		return artwork url of current track
	on error
		return ""
	end try
end tell"#;

/// The press script's inner part for an action, `None` for an unknown one.
fn press_inner(what: &str) -> Option<&'static str> {
    Some(match what {
        "toggle" => "tell application \"Spotify\" to playpause\nreturn \"ok\"",
        "next" => "tell application \"Spotify\" to next track\nreturn \"ok\"",
        "prev" => "tell application \"Spotify\" to previous track\nreturn \"ok\"",
        _ => return None,
    })
}

/// Wraps `inner` so it only runs while `app` is already running; otherwise prints `closed`.
fn guarded(app: &str, inner: &str) -> String {
    let quoted = inner.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "if application \"{app}\" is running then\n\treturn run script \"{quoted}\"\nelse\n\treturn \"closed\"\nend if"
    )
}

pub struct MacPlayer;

impl Player for MacPlayer {
    fn state(&self) -> Value {
        match osascript(&guarded("Spotify", STATE_INNER)) {
            Ok(out) => parse_state(&out),
            Err(e) => script_error(&e),
        }
    }

    fn art(&self) -> Option<(String, Vec<u8>)> {
        let out = osascript(&guarded("Spotify", ART_INNER)).ok()?;
        cover::fetch(out.trim())
    }

    fn press(&self, what: &str) -> Value {
        let Some(inner) = press_inner(what) else {
            return fail("unknown action");
        };
        match osascript(&guarded("Spotify", inner)) {
            Ok(out) => parse_press(&out),
            Err(e) => script_error(&e),
        }
    }
}

/// Apple's Music app. Artwork is not read.
pub struct MusicPlayer;

impl Player for MusicPlayer {
    fn state(&self) -> Value {
        as_music(match osascript(&guarded("Music", MUSIC_STATE_INNER)) {
            Ok(out) => parse_state(&out),
            Err(e) => script_error(&e),
        })
    }

    fn art(&self) -> Option<(String, Vec<u8>)> {
        None
    }

    fn press(&self, what: &str) -> Value {
        let Some(inner) = press_inner(what) else {
            return fail("unknown action");
        };
        let inner = inner.replace("Spotify", "Music");
        as_music(match osascript(&guarded("Music", &inner)) {
            Ok(out) => parse_press(&out),
            Err(e) => script_error(&e),
        })
    }
}

/// The shared parsers word their errors for Spotify; say Music instead.
fn as_music(mut v: Value) -> Value {
    for k in ["error", "reason"] {
        if let Some(s) = v.get(k).and_then(Value::as_str) {
            v[k] = json!(s.replace("Spotify", "Music"));
        }
    }
    v
}

/// Spotify while it is running, else Music.
pub struct AutoPlayer;

impl Player for AutoPlayer {
    fn state(&self) -> Value {
        let spotify = MacPlayer.state();
        if spotify["open"] == json!(false) {
            MusicPlayer.state()
        } else {
            spotify
        }
    }

    fn art(&self) -> Option<(String, Vec<u8>)> {
        MacPlayer.art()
    }

    fn press(&self, what: &str) -> Value {
        let spotify = MacPlayer.press(what);
        if spotify["error"] != json!(NOT_OPEN) {
            return spotify;
        }
        let music = MusicPlayer.press(what);
        if music["ok"] == json!(true) {
            music
        } else {
            spotify
        }
    }
}

fn fail(msg: &str) -> Value {
    json!({"ok": false, "error": msg})
}

/// A failed `osascript` run as the HUD's media JSON. macOS's Automation refusal (error -1743,
/// "Not authorized to send Apple events") also carries a `reason` the page shows instead of
/// "Music is off".
pub fn script_error(err: &str) -> Value {
    let mut v = fail(err);
    if err.contains("-1743") || err.contains("Not authorized to send Apple events") {
        v["reason"] = json!(AUTOMATION_REASON);
    }
    v
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// A number as AppleScript prints it (a decimal comma in some locales).
fn number(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}

/// The state script's output as the HUD's media JSON (the shape of `windows.rs::read_state`).
pub fn parse_state(stdout: &str) -> Value {
    let out = stdout.strip_suffix('\n').unwrap_or(stdout);
    if out == "closed" {
        return json!({"ok": true, "open": false});
    }
    let f: Vec<&str> = out.split(SEP).collect();
    let [title, artist, album, st, pos, dur] = f[..] else {
        return fail("music: unexpected answer from Spotify");
    };
    let (Some(pos), Some(dur)) = (number(pos), number(dur)) else {
        return fail("music: unexpected answer from Spotify");
    };
    json!({
        "ok": true,
        "open": true,
        "title": title,
        "artist": artist,
        "album": album,
        "playing": st.trim() == "playing",
        "position": round1(pos),
        "duration": round1(dur / 1000.0),
        "age": 0.0,
    })
}

/// The press script's output as `{"ok": ...}`.
pub fn parse_press(stdout: &str) -> Value {
    match stdout.trim() {
        "ok" => json!({"ok": true}),
        "closed" => fail(NOT_OPEN),
        _ => fail("music: unexpected answer from Spotify"),
    }
}

/// Runs one AppleScript, killing it after 3 s. Stdout on success, a short error otherwise.
fn osascript(script: &str) -> Result<String, String> {
    let mut child = Command::new(OSASCRIPT)
        .arg("-e")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("music: osascript failed to start: {e}"))?;
    let deadline = Instant::now() + SCRIPT_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("music timed out".into());
            }
            Err(e) => return Err(format!("music: {e}")),
        }
    };
    // The outputs are a line or two, far below the pipe buffer, so reading after exit cannot block.
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    if status.success() {
        Ok(out)
    } else {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        let err = err.trim();
        Err(if err.is_empty() {
            "music: osascript failed".into()
        } else {
            format!("music: {err}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_scripts_and_errors_name_music() {
        let s = guarded("Music", MUSIC_STATE_INNER);
        assert!(s.starts_with("if application \"Music\" is running then") && !s.contains("Spotify"));
        let v = as_music(script_error("music: (-1743)"));
        assert_eq!(v["reason"], json!("Music needs permission: Privacy & Security → Automation"));
        assert_eq!(as_music(parse_press("closed"))["error"], json!("Music is not open"));
    }
}
