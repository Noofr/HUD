//! The current player through Windows' media controls (the service behind the volume flyout and media keys).
//! One worker thread owns every WinRT object; callers send it a
//! request and wait at most 5 s for the answer. With `media.player` set, only a session whose app
//! id contains it is read or pressed; otherwise Windows' current session is used.

use crate::features::media::Player;
use ::windows::core::{Error, HSTRING};
use ::windows::Foundation::{DateTime, TimeSpan};
use ::windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use ::windows::Storage::Streams::DataReader;
use ::windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use serde_json::{json, Value};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

const WAIT: Duration = Duration::from_secs(5);
const TIMED_OUT: &str = "music timed out";
/// 100 ns ticks between 1601-01-01 (WinRT `DateTime`) and 1970-01-01 (Unix).
const EPOCH_1601_TICKS: i64 = 116_444_736_000_000_000;

type Art = Option<(String, Vec<u8>)>;

enum Kind {
    State,
    Art,
    Press(String),
}

enum Answer {
    Json(Value),
    Art(Art),
}

struct Request {
    kind: Kind,
    deadline: Instant,
    reply: Sender<Answer>,
}

pub struct WinPlayer {
    tx: Mutex<Sender<Request>>,
    /// Lower-case app id substring; empty is any app.
    want: String,
}

impl WinPlayer {
    pub fn start() -> WinPlayer {
        WinPlayer::start_for("")
    }

    pub fn start_for(want: &str) -> WinPlayer {
        WinPlayer {
            tx: Mutex::new(spawn_worker(want.to_string())),
            want: want.to_string(),
        }
    }

    /// Sends one request (restarting the worker if it died) and waits up to 5 s.
    fn ask(&self, kind: Kind) -> Result<Answer, String> {
        let (reply, answer) = mpsc::channel();
        let req = Request {
            kind,
            deadline: Instant::now() + WAIT,
            reply,
        };
        {
            let mut tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(mpsc::SendError(req)) = tx.send(req) {
                *tx = spawn_worker(self.want.clone());
                tx.send(req)
                    .map_err(|_| "music worker stopped".to_string())?;
            }
        }
        match answer.recv_timeout(WAIT) {
            Ok(a) => Ok(a),
            Err(RecvTimeoutError::Timeout) => Err(TIMED_OUT.into()),
            Err(RecvTimeoutError::Disconnected) => Err("music worker stopped".into()),
        }
    }
}

impl Player for WinPlayer {
    fn state(&self) -> Value {
        match self.ask(Kind::State) {
            Ok(Answer::Json(v)) => v,
            Ok(Answer::Art(_)) => fail("music worker mixed up answers"),
            Err(e) => fail(&e),
        }
    }

    fn art(&self) -> Option<(String, Vec<u8>)> {
        match self.ask(Kind::Art) {
            Ok(Answer::Art(a)) => a,
            _ => None,
        }
    }

    fn press(&self, what: &str) -> Value {
        match self.ask(Kind::Press(what.to_string())) {
            Ok(Answer::Json(v)) => v,
            Ok(Answer::Art(_)) => fail("music worker mixed up answers"),
            Err(e) => fail(&e),
        }
    }
}

fn fail(msg: &str) -> Value {
    json!({"ok": false, "error": msg})
}

fn message(e: &Error) -> String {
    let m = e.message();
    if m.trim().is_empty() {
        e.to_string()
    } else {
        m.trim().to_string()
    }
}

/// Starts the `hud-media` thread. If the spawn fails the receiver is dropped with the closure, so
/// the caller's send fails and it answers an error instead of hanging.
fn spawn_worker(want: String) -> Sender<Request> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("hud-media".into())
        .spawn(move || worker(rx, want));
    tx
}

fn worker(rx: Receiver<Request>, want: String) {
    // SAFETY: called once at the start of this thread, before any WinRT use on it. S_FALSE (already
    // initialised) and RPC_E_CHANGED_MODE are harmless here, so the result is ignored.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut manager: Option<Manager> = None;
    for req in rx {
        if Instant::now() >= req.deadline {
            continue; // the caller has already answered "timed out"
        }
        let answer = match &req.kind {
            Kind::Art => Answer::Art(
                session(&mut manager, &want, req.deadline)
                    .ok()
                    .flatten()
                    .and_then(|s| read_art(&s, req.deadline).ok().flatten()),
            ),
            Kind::State => Answer::Json(
                session(&mut manager, &want, req.deadline)
                    .and_then(|s| read_state(s.as_ref(), req.deadline))
                    .unwrap_or_else(|e| fail(&e)),
            ),
            Kind::Press(what) => Answer::Json(
                session(&mut manager, &want, req.deadline)
                    .and_then(|s| send_press(s.as_ref(), what, req.deadline))
                    .unwrap_or_else(|e| fail(&e)),
            ),
        };
        let _ = req.reply.send(answer);
    }
}

/// Waits for a WinRT operation until `deadline`; past it the operation is cancelled.
fn wait<T: ::windows::core::RuntimeType + 'static>(
    op: IAsyncOperation<T>,
    deadline: Instant,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    op.SetCompleted(&AsyncOperationCompletedHandler::new(
        move |_, status: AsyncStatus| {
            let _ = tx.send(status);
            Ok(())
        },
    ))
    .map_err(|e| message(&e))?;
    let left = deadline.saturating_duration_since(Instant::now());
    match rx.recv_timeout(left) {
        Ok(_) => op.GetResults().map_err(|e| message(&e)),
        Err(_) => {
            let _ = op.Cancel();
            Err(TIMED_OUT.into())
        }
    }
}

/// The session to use, `None` when there is none. A missing or broken manager is requested
/// again on the next call.
fn session(
    manager: &mut Option<Manager>,
    want: &str,
    deadline: Instant,
) -> Result<Option<Session>, String> {
    if manager.is_none() {
        let op = Manager::RequestAsync().map_err(|e| message(&e))?;
        *manager = Some(wait(op, deadline)?);
    }
    let found = manager
        .as_ref()
        .map(|m| find_session(m, want))
        .unwrap_or(Ok(None));
    if found.is_err() {
        *manager = None;
    }
    found.map_err(|e| message(&e))
}

/// Windows' current session if it matches `want`, else the first that does.
fn find_session(manager: &Manager, want: &str) -> ::windows::core::Result<Option<Session>> {
    let matches = |s: &Session| {
        let id = s.SourceAppUserModelId().unwrap_or_default();
        id.to_string_lossy().to_lowercase().contains(want)
    };
    let sessions = manager.GetSessions()?;
    // shortcut: "no current session" arrives as an error, so any error here reads as none; GetSessions
    // above still reports a broken manager.
    if let Some(s) = manager.GetCurrentSession().ok().filter(|s| matches(s)) {
        return Ok(Some(s));
    }
    if want.is_empty() {
        return Ok(None);
    }
    for i in 0..sessions.Size()? {
        let s = sessions.GetAt(i)?;
        if matches(&s) {
            return Ok(Some(s));
        }
    }
    Ok(None)
}

fn text(h: ::windows::core::Result<HSTRING>) -> String {
    h.map(|h| h.to_string_lossy()).unwrap_or_default()
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn secs(t: TimeSpan) -> f64 {
    round1(t.Duration as f64 / 1e7)
}

/// Seconds from `t` to now.
fn age(t: DateTime) -> f64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_nanos() / 100) as i64)
        .unwrap_or(0)
        + EPOCH_1601_TICKS;
    round1((now - t.UniversalTime) as f64 / 1e7)
}

fn read_state(s: Option<&Session>, deadline: Instant) -> Result<Value, String> {
    let Some(s) = s else {
        return Ok(json!({"ok": true, "open": false}));
    };
    let e = |e: Error| message(&e);
    let p = wait(s.TryGetMediaPropertiesAsync().map_err(e)?, deadline)?;
    let tl = s.GetTimelineProperties().map_err(e)?;
    let playing = s
        .GetPlaybackInfo()
        .and_then(|i| i.PlaybackStatus())
        .map_err(e)?
        == Status::Playing;
    Ok(json!({
        "ok": true,
        "open": true,
        "title": text(p.Title()),
        "artist": text(p.Artist()),
        "album": text(p.AlbumTitle()),
        "playing": playing,
        "position": secs(tl.Position().map_err(e)?),
        "duration": secs(tl.EndTime().map_err(e)?),
        "age": age(tl.LastUpdatedTime().map_err(e)?),
    }))
}

fn read_art(s: &Session, deadline: Instant) -> Result<Art, String> {
    let e = |e: Error| message(&e);
    let p = wait(s.TryGetMediaPropertiesAsync().map_err(e)?, deadline)?;
    let Ok(thumb) = p.Thumbnail() else {
        return Ok(None); // no cover for this song
    };
    let stream = wait(thumb.OpenReadAsync().map_err(e)?, deadline)?;
    let size =
        u32::try_from(stream.Size().map_err(e)?).map_err(|_| "cover too large".to_string())?;
    if size == 0 {
        return Ok(None);
    }
    let reader = DataReader::CreateDataReader(&stream).map_err(e)?;
    let got = wait(reader.LoadAsync(size).map_err(e)?, deadline)?;
    let mut bytes = vec![0u8; got as usize];
    reader.ReadBytes(&mut bytes).map_err(e)?;
    let mut kind = text(stream.ContentType());
    if kind.is_empty() {
        kind = "image/jpeg".into();
    }
    Ok(Some((kind, bytes)))
}

fn send_press(s: Option<&Session>, what: &str, deadline: Instant) -> Result<Value, String> {
    let Some(s) = s else {
        return Ok(fail("No music player is open"));
    };
    let op = match what {
        "toggle" => s.TryTogglePlayPauseAsync(),
        "next" => s.TrySkipNextAsync(),
        "prev" => s.TrySkipPreviousAsync(),
        _ => return Ok(fail("unknown action")),
    }
    .map_err(|e| message(&e))?;
    Ok(json!({"ok": wait(op, deadline)?}))
}
