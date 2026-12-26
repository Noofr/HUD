//! A module's own numbers, read from a program on this computer (loopback only).

use super::{whole, Ask, Feature, Reply, Topic};
use crate::api::AppState;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const MAX_FEED: usize = 256 * 1024;
/// The HUD's live, dev and helper ports, refused by the feed whatever this instance listens on.
const HUD_PORTS: [u16; 5] = [47821, 47822, 47823, 47831, 47832];

/// Plain http to a literal loopback name on a port that is not the HUD's. Checked on the raw text,
/// because URL parsers rewrite other IP spellings (`2130706433`, `0x7f.1`) into `127.0.0.1`.
pub fn feed_url_ok(url: &str, own_ports: &[u16]) -> bool {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let Some(port) = ["127.0.0.1", "localhost", "[::1]"].iter().find_map(|h| authority.strip_prefix(h)) else {
        return false;
    };
    let port = match port.strip_prefix(':') {
        Some(p) if p.bytes().all(|b| b.is_ascii_digit()) => p.parse().ok(),
        Some(_) => None,
        None => port.is_empty().then_some(80),
    };
    port.is_some_and(|p: u16| p != 0 && !HUD_PORTS.contains(&p) && !own_ports.contains(&p))
}

/// The saved `opts.url` of the `feed` instance `id`.
pub fn feed_url(layout: &Value, id: &str) -> Option<String> {
    let mut mods = layout["cols"].as_array()?.iter().filter_map(|c| c["mods"].as_array()).flatten();
    let m = mods.find(|m| m["id"] == id && m["type"] == "feed")?;
    m["opts"]["url"].as_str().map(String::from)
}

async fn get_capped(url: &str) -> Result<(u16, Vec<u8>), &'static str> {
    // No proxy: an `HTTP_PROXY` must not carry a loopback request off the machine.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| "request failed")?;
    let why = |e: reqwest::Error| if e.is_timeout() { "timed out" } else { "request failed" };
    let mut resp = client.get(url).send().await.map_err(why)?;
    let status = resp.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(why)? {
        if body.len() + chunk.len() > MAX_FEED {
            return Err("response too large");
        }
        body.extend_from_slice(&chunk);
    }
    Ok((status, body))
}

/// The `/api/feed` answer for a saved URL (`None`: no such feed instance, or no URL set).
pub async fn fetch_feed(url: Option<String>, own_ports: &[u16]) -> Value {
    let got = match url {
        None => Err("no feed url"),
        Some(u) if !feed_url_ok(&u, own_ports) => Err("url not allowed"),
        Some(u) => get_capped(&u).await,
    };
    match got {
        Ok((status, body)) => {
            json!({"ok": true, "status": status, "json": serde_json::from_slice::<Value>(&body).ok()})
        }
        Err(error) => json!({"ok": false, "error": error}),
    }
}

pub struct Feed;

#[async_trait]
impl Feature for Feed {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic { for_modules: whole("the numbers of a program on this computer that you name"), ..Topic::new("feed", "feed", Duration::from_secs(10)) }] }
    }

    async fn read(&self, _topic: &str, ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let id = ask.get("id").unwrap_or_default();
        let url = core.cfg().ui.layout.as_ref().and_then(|l| feed_url(l, &id));
        Reply::json(200, fetch_feed(url, &[core.paths.local_port, core.paths.peer_port]).await)
    }
}
