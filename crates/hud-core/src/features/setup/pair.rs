//! Pairing two computers: each shows a code with its name, address and the common key, and takes the other one's.

use super::Done;
use crate::api::{new_token, save_ui, AppState};
use crate::config::{Config, Peer};
use crate::runtime::tailscale_ip;
use crate::sync::{allowed_source_with, extra_cidrs};
use serde_json::{json, Map, Value};
use std::net::IpAddr;

const MARK: &str = "claude-hud"; // older HUDs know no other
/// Shorter keys can be guessed.
const SHORTEST: usize = 16;
/// The end of a code: is its computer paired already?
const PAIRED: &str = "paired";
const NEW: &str = "new";

fn name(c: &Config) -> String {
    let n = Some(c.sync.machine.clone()).filter(|n| !n.is_empty()).unwrap_or_else(crate::machine::host_name);
    n.replace('|', "-")
}

/// Where the other computer reaches this one: `sync.listen` where that is one address, else Tailscale's.
fn address(c: &Config) -> Option<String> {
    match c.sync.listen.as_deref().filter(|l| !l.is_empty()) {
        Some(l) => match l.parse::<IpAddr>() {
            Ok(ip) if ip.is_loopback() => None,
            Ok(ip) if ip.is_unspecified() => tailscale_ip().map(|ip| ip.to_string()),
            _ => Some(l.to_string()),
        },
        None => tailscale_ip().map(|ip| ip.to_string()),
    }
}

fn paired(c: &Config) -> bool {
    c.sync.peers.iter().any(|p| p.label().is_some())
}

/// Never the key: only a click on "show the code" gets that.
pub fn look(c: &Config) -> Value {
    let others: Vec<Value> = c.sync.peers.iter().filter_map(|p| Some(json!({"name": p.label()?, "host": p.host}))).collect();
    json!({"name": name(c), "address": address(c), "on": !c.sync.key.is_empty() && !others.is_empty(), "others": others})
}

/// The HUD answers only computers in its own networks, and asks no others.
fn ours(address: &str, c: &Config) -> Result<(), String> {
    match address.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() || !allowed_source_with(ip, &extra_cidrs(&c.sync).0) => {
            Err(format!("The HUD turns away computers in the network of {address}. Add it to `sync.allowed_cidrs` in config.json on both, then start the HUD again."))
        }
        Ok(_) => Ok(()),
        Err(_) => Err(format!("{address} is not an address in numbers. Set `sync.listen` in config.json to one, then start the HUD again.")),
    }
}

/// This computer's code. Makes the key when there is none.
pub fn code(core: &AppState) -> Done {
    let c = core.cfg().clone();
    let address = address(&c).ok_or("This computer has no address that the other one could reach. Start Tailscale on both, or set `sync.listen` in config.json, then start the HUD again.")?;
    // both computers are in the same network, so what is turned away here is turned away there
    ours(&address, &c)?;
    let mut key = c.sync.key;
    if key.is_empty() {
        let new = new_token() + &new_token();
        save_ui(core, |c| {
            if c.sync.key.is_empty() {
                c.sync.key = new;
            }
            key = c.sync.key.clone();
            Ok(())
        })?;
    }
    if key.len() < SHORTEST {
        return Err("The key in config.json (`sync.key`) is too short. Remove it there to get a new one, then start the HUD again.".into());
    }
    // last, so that a code that was cut off anywhere lacks it
    let state = if paired(&core.cfg()) { PAIRED } else { NEW };
    let code = [MARK, &name(&core.cfg()), &address, &core.paths.peer_port.to_string(), &key, state].join("|");
    Ok(Map::from_iter([("code".into(), code.into())]))
}

/// `{"code": "…"}` adds the other computer, `{"forget": "<name>"}` removes it.
pub fn pair(body: &Map<String, Value>, core: &AppState) -> Done {
    if let Some(v) = body.get("forget") {
        let gone = v.as_str().ok_or("Unknown computer")?.to_string();
        let mut last = false;
        save_ui(core, |c| {
            let before = c.sync.peers.len();
            c.sync.peers.retain(|p| p.label() != Some(&gone));
            if c.sync.peers.len() == before {
                return Err("Unknown computer");
            }
            last = c.sync.peers.iter().all(|p| p.label().is_none());
            if last {
                c.sync.key.clear();
            }
            Ok(())
        })?;
        // the running HUD still has the old key, and asks and answers with it
        if let (true, Some(peers)) = (last, &core.peers) {
            peers.off();
        }
        return Ok(Map::new());
    }
    let text = body.get("code").and_then(Value::as_str).unwrap_or_default();
    let (other, port, key, theirs_paired) = read(text).ok_or("This is not a pairing code. Copy the whole code from the other computer.")?;
    let (label, host) = (other.name.clone().unwrap_or_default(), other.host.clone().unwrap_or_default());
    ours(&host, &core.cfg())?;
    save_ui(core, |c| {
        if Some(&host) == address(c).as_ref() {
            return Err("This is this computer's own code. Use the one from the other computer.");
        }
        if label == name(c) {
            return Err("Both computers have the same name. Change `sync.machine` in config.json on one, then start its HUD again.");
        }
        if c.sync.key.is_empty() {
            c.sync.key = key;
        } else if c.sync.key != key {
            if paired(c) {
                return Err("Paste this computer's code into the new one first, then the new one's code here.");
            }
            // The key that others use already is the one. Else both made a key before they saw the other's, and both
            // take the same one of the two.
            c.sync.key = if theirs_paired { key } else { key.min(c.sync.key.clone()) };
        }
        match c.sync.peers.iter_mut().find(|p| p.label() == Some(&label) || p.host.as_deref() == Some(&host)) {
            Some(p) => {
                (p.name, p.host, p.port) = (other.name, other.host, Some(port));
                // values that this version could not read
                p.extra.retain(|k, _| !["name", "host", "port"].contains(&k.as_str()));
            }
            None => c.sync.peers.push(other),
        }
        Ok(())
    })?;
    Ok(Map::new())
}

/// The other computer, its port, the key, and whether it is paired already.
fn read(code: &str) -> Option<(Peer, u16, String, bool)> {
    let (rest, state) = code.trim().rsplit_once('|')?;
    let theirs_paired = match state {
        PAIRED => true,
        NEW => false,
        _ => return None,
    };
    let parts: Vec<&str> = rest.splitn(5, '|').collect();
    let [MARK, name, host, port, key] = parts[..] else { return None };
    let port = port.parse().ok().filter(|p| *p > 0)?;
    let plain = |s: &str, most: usize| !s.is_empty() && s.len() <= most && !s.chars().any(char::is_control);
    let fine = plain(name, 64) && host.parse::<IpAddr>().is_ok() && plain(key, 256) && key.len() >= SHORTEST;
    let peer = Peer { name: Some(name.into()), host: Some(host.into()), port: Some(port), ssh: None, extra: Map::new() };
    fine.then(|| (peer, port, key.to_string(), theirs_paired))
}
