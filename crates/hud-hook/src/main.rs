//! The program an agent calls when it is about to ask the user. Forwards the request to the
//! HUD and waits for the click. When the HUD is not running, errors, or nobody answers in time it prints nothing, so the
//! agent shows its normal prompt. Always exits 0. `--agent <id>` says which agent calls; without it, it is Claude Code.

#[path = "../../hud-core/src/data_folder.rs"]
mod data_folder;

use data_folder::data_folder;
use serde_json::{json, Value};
use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_WAIT_S: f64 = 110.0;

fn home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os("HUD_HOME").or_else(|| std::env::var_os(var)).map(PathBuf::from)
}

struct Hud {
    agent: ureq::Agent,
    base: String,
    token: String,
}

impl Hud {
    /// ureq panics when it cannot put its stream away, as on a Mac when the HUD has hung up: that is no answer either.
    fn call(&self, method: &str, path: &str, body: Option<&Value>, timeout: f64) -> Result<Value, ()> {
        std::panic::catch_unwind(AssertUnwindSafe(|| self.send(method, path, body, timeout))).unwrap_or(Err(()))
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>, timeout: f64) -> Result<Value, ()> {
        let req = self
            .agent
            .request(method, &format!("{}{path}", self.base))
            .set("X-HUD-Token", &self.token)
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs_f64(timeout));
        let resp = match body {
            Some(b) => req.send_string(&b.to_string()),
            None => req.call(),
        }
        .map_err(|_| ())?;
        let text = resp.into_string().map_err(|_| ())?;
        if text.trim().is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&text).map_err(|_| ())
    }
}

/// Whether no HUD runs, though one that was ended may have left its `server.json`: any program may listen on that port
/// now. A HUD that runs holds the lock. Where that cannot be told, as with a HUD from before the lock, it may run.
fn nobody_home(data: &Path) -> bool {
    std::fs::File::open(data.join("hud.lock")).is_ok_and(|lock| lock.try_lock_shared().is_ok())
}

/// The HUD's answer: the wait response, which carries `decision` and, from newer HUDs,
/// `updated_input` and `updated_permissions` (allow) or `message` (deny).
fn decision(agent: Option<&str>) -> Option<Value> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).ok()?;
    let mut payload: Value = if input.trim().is_empty() { json!({}) } else { serde_json::from_str(&input).ok()? };
    // who calls is what this program was started with, whatever the request says
    let fields = payload.as_object_mut()?;
    fields.retain(|k, _| !k.starts_with("hud_agent"));
    if let Some(agent) = agent {
        fields.insert("hud_agent".into(), agent.into());
    }
    let data = data_folder(&home()?, false);
    if nobody_home(&data) {
        return None;
    }
    let info: Value = serde_json::from_str(&std::fs::read_to_string(data.join("server.json")).ok()?).ok()?;
    let start = Instant::now(); // the 110 s budget includes the first POST
    let hud = Hud {
        agent: ureq::AgentBuilder::new().build(), // no proxy unless asked for
        base: format!("http://127.0.0.1:{}", info.get("port")?.as_u64()?),
        token: info.get("token")?.as_str()?.to_string(),
    };
    let rid = hud.call("POST", "/api/permission", Some(&payload), 5.0).ok()?.get("id")?.as_str()?.to_string();

    let ask = |slice: f64| hud.call("GET", &format!("/api/permission/{rid}/wait?timeout={slice:.0}"), None, slice + 2.0);
    let decision = wait(ask, || start.elapsed().as_secs_f64());
    if decision.is_none() {
        let _ = hud.call("POST", &format!("/api/permission/{rid}/cancel"), Some(&json!({})), 5.0);
    }
    decision
}

/// Asks, a slice of the time at once, until there is an answer. `now`: seconds since the start.
fn wait(ask: impl Fn(f64) -> Result<Value, ()>, now: impl Fn() -> f64) -> Option<Value> {
    loop {
        let asked = now();
        let slice = (MAX_WAIT_S - asked).min(20.0);
        if slice < 1.0 {
            return None;   // the HUD is asked for whole seconds
        }
        let v = ask(slice).ok()?;
        if v.get("decision").and_then(Value::as_str).is_some_and(|d| !d.is_empty()) {
            return Some(v);
        }
        // Without an answer well before its time: the HUD no longer has the request.
        if now() - asked < slice - 1.0 {
            return None;
        }
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| ())); // the agent shows its user what this program says
    let mut args = std::env::args().skip(1);
    let agent = args.find(|a| a == "--agent").map(|_| args.next().unwrap_or_default()).filter(|a| a != "claude");
    let Some(v) = decision(agent.as_deref()) else { return };
    let out = match v.get("decision").and_then(Value::as_str) {
        Some("allow") => {
            let mut d = json!({"behavior": "allow"});
            let more = |k: &str| v.get(k).filter(|_| agent.is_none()); // the others refuse an answer that says more
            if let Some(u) = more("updated_input").filter(|u| u.is_object()) {
                d["updatedInput"] = u.clone();
            }
            if let Some(p) = more("updated_permissions").filter(|p| p.is_array()) {
                d["updatedPermissions"] = p.clone();
            }
            d
        }
        Some("deny") => {
            let msg = v.get("message").and_then(Value::as_str).filter(|m| !m.is_empty()).unwrap_or("Denied from the HUD.");
            json!({"behavior": "deny", "message": msg})
        }
        _ => return,
    };
    println!("{}", plain(&json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": out}})));
}

/// The JSON with nothing in it but ASCII: PowerShell, which some agents start the hook with, passes on no other letters unharmed.
fn plain(v: &Value) -> String {
    let mut out = String::new();
    for c in v.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            out.extend(c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("\\u{u:04x}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn says_everything_in_ascii() {
        let v = json!({"message": "não – 😀 \"x\""});
        let said = plain(&v);
        assert!(said.is_ascii(), "{said}");
        assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), v);
    }

    #[test]
    fn a_request_handed_back_ends_the_wait_whenever_that_happens() {
        for gone in (0..1200).map(|tenths| f64::from(tenths) / 10.0) {
            let (clock, asked) = (Cell::new(0.02), Cell::new(0));
            // a HUD that waits for as long as it is asked to or until the request is gone, a millisecond away
            let ask = |slice: f64| {
                asked.set(asked.get() + 1);
                clock.set((clock.get() + slice.round()).min(gone.max(clock.get())) + 0.001);
                Ok(json!({"decision": null}))
            };
            assert_eq!(wait(ask, || clock.get()), None);
            assert!(asked.get() <= 7, "gone after {gone} s: asked {} times", asked.get());
            assert!(clock.get() < gone + 0.1, "gone after {gone} s: ended after {} s", clock.get());
        }
    }
}
