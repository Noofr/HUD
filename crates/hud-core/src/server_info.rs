//! `server.json`: how the permission hook and a second HUD instance find this server.

use crate::private_file;
use serde_json::{json, Value};
use std::io;
use std::path::Path;
use std::time::Duration;

pub fn write(path: &Path, port: u16, token: &str) -> io::Result<()> {
    private_file::write(
        path,
        json!({"port": port, "token": token}).to_string().as_bytes(),
    )
}

fn read(path: &Path) -> Option<Value> {
    private_file::tighten(path);
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Delete the file only if it still holds our token (another instance may have replaced it).
pub fn remove_if_ours(path: &Path, token: &str) {
    if read(path).is_some_and(|v| v.get("token").and_then(Value::as_str) == Some(token)) {
        let _ = std::fs::remove_file(path);
    }
}

/// True when the server named in the file answers `/api/state` with that token.
pub async fn already_running(path: &Path) -> bool {
    ask(path, "state", None).await.is_some_and(|r| r.status().is_success())
}

/// Asks the server named in the file to do something. `Err` is its answer, or that there is none.
pub async fn act(path: &Path, action: &str, body: Value) -> Result<(), String> {
    let Some(r) = ask(path, action, Some(body)).await else { return Err("The HUD does not answer".into()) };
    if r.status().is_success() {
        return Ok(());
    }
    let status = r.status();
    let said = r.json::<Value>().await.ok().and_then(|v| Some(v.get("error")?.as_str()?.to_string()));
    Err(said.unwrap_or_else(|| format!("The HUD answered {status}")))
}

/// `GET`, or `POST` with a body.
async fn ask(path: &Path, what: &str, body: Option<Value>) -> Option<reqwest::Response> {
    let info = read(path)?;
    let url = format!("http://127.0.0.1:{}/api/{what}", info.get("port")?.as_u64()?);
    let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(2)).build().ok()?;
    let r = match body {
        None => client.get(url),
        Some(b) => client.post(url).json(&b),
    };
    r.header("X-HUD-Token", info.get("token")?.as_str()?).send().await.ok()
}
