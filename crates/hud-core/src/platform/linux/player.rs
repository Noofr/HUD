//! What plays now, from the media players on the session bus (MPRIS). Only names that are on the bus are asked, so asking
//! never starts a player, and none may take longer than [`WAIT`] to answer.

use crate::features::media::{cover, Player};
use dbus::arg::{PropMap, RefArg};
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
use dbus::blocking::{Connection, Proxy};
use percent_encoding::percent_decode_str;
use serde_json::{json, Value};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(1);
const NAMES: &str = "org.mpris.MediaPlayer2.";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// The player whose name holds this (`media.player`); empty takes the one that fits best.
pub struct Mpris(pub String);

fn at<'a>(bus: &'a Connection, name: &'a str) -> Proxy<'a, &'a Connection> {
    bus.with_proxy(name, "/org/mpris/MediaPlayer2", WAIT)
}

/// Of the names on the bus the player to follow: the wanted one, else Spotify, else one that plays, else the first.
fn choose(mut names: Vec<String>, want: &str, plays: impl Fn(&str) -> bool) -> Option<String> {
    names.retain(|n| n.starts_with(NAMES));
    names.sort();
    let called = |what: &str| names.iter().find(|n| n[NAMES.len()..].to_lowercase().contains(what)).cloned();
    if !want.is_empty() {
        return called(want);
    }
    called("spotify").or_else(|| names.iter().find(|n| plays(n)).cloned()).or_else(|| names.first().cloned())
}

fn status(bus: &Connection, name: &str) -> String {
    at(bus, name).get(PLAYER, "PlaybackStatus").unwrap_or_default()
}

/// Microseconds as seconds with one decimal; players send them signed or not.
fn seconds(v: Option<&dyn RefArg>) -> f64 {
    let micros = v.and_then(|v| v.as_i64().or_else(|| i64::try_from(v.as_u64()?).ok())).unwrap_or(0);
    (micros.max(0) as f64 / 100_000.0).round() / 10.0
}

fn song(meta: &PropMap, status: &str, position: i64) -> Value {
    let text = |key: &str| meta.get(key).and_then(|v| v.0.as_str()).unwrap_or_default().to_string();
    let artists: Vec<&str> = meta.get("xesam:artist").and_then(|v| v.0.as_iter()).into_iter().flatten().filter_map(|a| a.as_str()).collect();
    json!({
        "ok": true,
        "open": true,
        "title": text("xesam:title"),
        "artist": artists.join(", "),
        "album": text("xesam:album"),
        "playing": status == "Playing",
        "position": seconds(Some(&position)),
        "duration": seconds(meta.get("mpris:length").map(|v| &*v.0)),
        "age": 0.0,
    })
}

/// A picture on this computer: players keep the covers of local files there.
fn picture(url: &str) -> Option<(String, Vec<u8>)> {
    let path: Vec<u8> = percent_decode_str(url.strip_prefix("file://")?).collect();
    let path = Path::new(std::ffi::OsStr::from_bytes(&path));
    if !path.is_absolute() || !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(cover::MOST as u64 + 1).read_to_end(&mut bytes).ok()?;
    let kind = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => return None,
    };
    (bytes.len() <= cover::MOST).then(|| (kind.into(), bytes))
}

impl Mpris {
    /// The bus and the player's name there; `None` without one or the other.
    fn find(&self) -> Option<(Connection, String)> {
        let bus = Connection::new_session().ok()?;
        let all = bus.with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", WAIT);
        let (names,): (Vec<String>,) = all.method_call("org.freedesktop.DBus", "ListNames", ()).ok()?;
        let name = choose(names, &self.0, |n| status(&bus, n) == "Playing")?;
        Some((bus, name))
    }
}

impl Player for Mpris {
    fn state(&self) -> Value {
        let Some((bus, name)) = self.find() else { return json!({"ok": true, "open": false}) };
        let player = at(&bus, &name);
        let meta: PropMap = match player.get(PLAYER, "Metadata") {
            Ok(m) => m,
            Err(e) => return json!({"ok": false, "error": format!("music: {}", e.message().unwrap_or("no answer"))}),
        };
        song(&meta, &status(&bus, &name), player.get(PLAYER, "Position").unwrap_or(0))
    }

    fn art(&self) -> Option<(String, Vec<u8>)> {
        let (bus, name) = self.find()?;
        let meta: PropMap = at(&bus, &name).get(PLAYER, "Metadata").ok()?;
        let url = meta.get("mpris:artUrl")?.0.as_str()?;
        picture(url).or_else(|| cover::fetch(url))
    }

    fn press(&self, what: &str) -> Value {
        let method = match what {
            "toggle" => "PlayPause",
            "next" => "Next",
            "prev" => "Previous",
            _ => return json!({"ok": false, "error": "unknown action"}),
        };
        let Some((bus, name)) = self.find() else { return json!({"ok": false, "error": "No player is open"}) };
        match at(&bus, &name).method_call::<(), _, _, _>(PLAYER, method, ()) {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "error": format!("music: {}", e.message().unwrap_or("no answer"))}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dbus::arg::Variant;

    fn on_bus(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| format!("{NAMES}{n}")).chain([":1.5".into(), "org.freedesktop.DBus".into()]).collect()
    }

    #[test]
    fn follows_spotify_then_what_plays_then_the_first() {
        let pick = |names: &[&str], want: &str, playing: &str| choose(on_bus(names), want, |n| n.ends_with(playing)).map(|n| n[NAMES.len()..].to_string());
        assert_eq!(pick(&["vlc", "spotify", "firefox.instance1"], "", "vlc").as_deref(), Some("spotify"));
        assert_eq!(pick(&["vlc", "firefox.instance1"], "", "vlc").as_deref(), Some("vlc"));
        assert_eq!(pick(&["vlc", "firefox.instance1"], "", "none").as_deref(), Some("firefox.instance1"));
        assert_eq!(pick(&["VLC", "spotify"], "vlc", "none").as_deref(), Some("VLC"));
        assert_eq!((pick(&["spotify"], "vlc", "none"), pick(&[], "", "none")), (None, None));
    }

    #[test]
    fn reads_a_song_whatever_way_its_length_is_sent() {
        let of = |length: Box<dyn RefArg>| {
            let mut m = PropMap::new();
            m.insert("xesam:title".into(), Variant(Box::new("Song".to_string())));
            m.insert("xesam:artist".into(), Variant(Box::new(vec!["A".to_string(), "B".to_string()])));
            m.insert("mpris:length".into(), Variant(length));
            m
        };
        let want = json!({"ok": true, "open": true, "title": "Song", "artist": "A, B", "album": "", "playing": true, "position": 12.3, "duration": 200.0, "age": 0.0});
        assert_eq!(song(&of(Box::new(200_000_000_i64)), "Playing", 12_340_000), want);
        assert_eq!(song(&of(Box::new(200_000_000_u64)), "Playing", 12_340_000), want);
        // nonsense is no song, and no panic
        let odd = song(&of(Box::new("long".to_string())), "Paused", -5);
        assert_eq!((&odd["duration"], &odd["position"], &odd["playing"]), (&json!(0.0), &json!(0.0), &json!(false)));
        assert_eq!(song(&PropMap::new(), "", 0)["title"], "");
    }

    #[test]
    fn a_cover_on_this_computer_is_a_picture_or_none() {
        let t = tempfile::tempdir().unwrap();
        let put = |name: &str, bytes: &[u8]| {
            std::fs::write(t.path().join(name), bytes).unwrap();
            format!("file://{}/{}", t.path().display(), name.replace(' ', "%20"))
        };
        assert_eq!(picture(&put("a b", b"\x89PNG....")).map(|(kind, bytes)| (kind, bytes.len())), Some(("image/png".into(), 8)));
        assert_eq!(picture(&put("c", b"RIFF0000WEBP")).unwrap().0, "image/webp");
        for none in [put("key", b"-----BEGIN"), put("empty", b""), format!("file://{}", t.path().display()), "file://relative".into(), "https://i.scdn.co/x".into()] {
            assert_eq!(picture(&none), None, "{none}");
        }
        let mut big = b"\xff\xd8\xff".to_vec();
        big.resize(cover::MOST + 1, 0);
        assert_eq!(picture(&put("big", &big)), None);
    }

    /// With a player of its own on a real bus: `dbus-run-session -- cargo test -p hud-core --lib mpris -- --ignored`.
    #[test]
    #[ignore = "needs a session bus"]
    fn mpris_on_a_real_bus() {
        use dbus::channel::{MatchingReceiver, Sender};
        use dbus::message::MatchRule;
        let hud = Mpris(String::new());
        assert_eq!(hud.state(), json!({"ok": true, "open": false}));
        let pressed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (heard, (ready, up)) = (pressed.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            let bus = Connection::new_session().unwrap();
            bus.request_name(format!("{NAMES}test"), false, true, false).unwrap();
            bus.start_receive(MatchRule::new_method_call(), Box::new(move |msg, bus: &Connection| {
                let reply = msg.method_return();
                let reply = match (&*msg.member().unwrap(), msg.read2::<&str, &str>()) {
                    ("Get", Ok((_, "PlaybackStatus"))) => reply.append1(Variant("Playing".to_string())),
                    ("Get", Ok((_, "Position"))) => reply.append1(Variant(1_500_000_i64)),
                    ("Get", Ok(_)) => {
                        let mut m = PropMap::new();
                        m.insert("xesam:title".into(), Variant(Box::new("Song".to_string())));
                        m.insert("xesam:artist".into(), Variant(Box::new(vec!["A".to_string()])));
                        m.insert("mpris:length".into(), Variant(Box::new(60_000_000_i64)));
                        reply.append1(Variant(m))
                    }
                    (press, _) => {
                        heard.lock().unwrap().push(press.to_string());
                        reply
                    }
                };
                bus.send(reply).unwrap();
                true
            }));
            ready.send(()).unwrap();
            while bus.process(WAIT).is_ok() {}
        });
        up.recv().unwrap();
        let now = hud.state();
        assert_eq!((&now["title"], &now["artist"], &now["position"], &now["duration"], &now["playing"]), (&json!("Song"), &json!("A"), &json!(1.5), &json!(60.0), &json!(true)));
        assert_eq!((hud.press("toggle"), hud.press("prev"), hud.art()), (json!({"ok": true}), json!({"ok": true}), None));
        assert_eq!(*pressed.lock().unwrap(), ["PlayPause", "Previous"]);
    }
}
