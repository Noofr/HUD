//! The account's real plan usage (5-hour and weekly windows), the numbers Claude Code's `/usage`
//! shows. Asked of Anthropic with Claude Code's own sign-in token, which is only read, never
//! refreshed, so Claude Code's login is never disturbed. `None` means unknown: the UI then falls
//! back to its estimate from local logs.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde_json::{json, Value};

use crate::features::launch::Launcher;

/// `{"five_hour": {"pct", "resets_at"}, "week": {...}}`, or `None` while unknown.
pub type Limits = Arc<RwLock<Option<Value>>>;
/// Asks once.
pub type Source = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Value, Refused>> + Send>> + Send + Sync>;

/// Why there is no answer, in words for the log, and how long not to ask again when Anthropic wants less of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub why: String,
    pub wait: Option<Duration>,
}

impl<T: Into<String>> From<T> for Refused {
    fn from(why: T) -> Self {
        Refused { why: why.into(), wait: None }
    }
}

/// The pause after "too many requests": what `Retry-After` says in seconds, within reason. Without it so long that the
/// last answer still stands when the next one comes.
fn pause(retry_after: Option<&str>) -> Duration {
    let said = retry_after.and_then(|s| s.trim().parse().ok()).map(Duration::from_secs);
    said.unwrap_or(Duration::from_secs(10 * 60)).clamp(REFRESH, Duration::from_secs(60 * 60))
}
pub const REFRESH: Duration = Duration::from_secs(120);
/// Antigravity's own program answers, which costs more than a question over the network.
pub const REFRESH_ANTIGRAVITY: Duration = Duration::from_secs(10 * 60);
/// A value this old with every refresh failing (signed out, offline) is dropped.
pub const STALE: Duration = Duration::from_secs(15 * 60);
const URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// The access token from Claude Code's stored credentials JSON; `None` once it has expired.
pub fn parse_token(raw: &str, now_ms: f64) -> Option<String> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let o = v.get("claudeAiOauth")?;
    if o.get("expiresAt").and_then(Value::as_f64).is_some_and(|e| e <= now_ms) {
        return None;
    }
    o.get("accessToken")?.as_str().filter(|t| !t.is_empty()).map(str::to_owned)
}

/// The two windows from the endpoint's answer; `None` when it has neither.
pub fn parse_usage(v: &Value) -> Option<Value> {
    let win = |k: &str| {
        let w = v.get(k)?;
        let pct = ["utilization_precise", "utilization"].iter().find_map(|k| w.get(*k)?.as_f64())?;
        Some(json!({"pct": pct, "resets_at": w.get("resets_at").cloned().unwrap_or(Value::Null)}))
    };
    let (five, week) = (win("five_hour"), win("seven_day"));
    (five.is_some() || week.is_some()).then(|| json!({"five_hour": five, "week": week}))
}

/// Claude Code's credentials: from the system's store where it keeps them there (the Mac's Keychain), else
/// `~/.claude/.credentials.json`.
fn credentials(home: &Path) -> Option<String> {
    crate::platform::stored_sign_in().or_else(|| std::fs::read_to_string(home.join(".claude").join(".credentials.json")).ok())
}

/// Anthropic itself, with the sign-in found under `home`.
pub fn anthropic(home: &Path) -> Source {
    let home = home.to_owned();
    Arc::new(move || {
        let home = home.clone();
        Box::pin(async move { fetch(&home).await })
    })
}

/// Antigravity's program, when it is installed: `agy usage --json`.
pub fn antigravity(l: Arc<dyn Launcher>) -> Source {
    Arc::new(move || {
        let l = l.clone();
        Box::pin(async move {
            let ask = move || {
                let mut cmd = std::process::Command::new(l.which("agy")?);
                cmd.args(["usage", "--json"]);
                serde_json::from_str(&crate::procs::output_within(cmd, Duration::from_secs(30))?).ok()
            };
            tokio::task::spawn_blocking(ask).await.ok().flatten().ok_or_else(|| "agy did not answer".into())
        })
    })
}

/// One refresh.
pub async fn fetch(home: &Path) -> Result<Value, Refused> {
    let home = home.to_owned();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64);
    let token = tokio::task::spawn_blocking(move || parse_token(&credentials(&home)?, now_ms))
        .await
        .ok()
        .flatten()
        .ok_or("no valid sign-in of Claude Code on this computer")?;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let answer = client
        .get(URL)
        .bearer_auth(token)
        .header("anthropic-beta", "oauth-2025-04-20")
        .send()
        .await
        .map_err(|e| format!("Anthropic cannot be reached: {e}"))?;
    let status = answer.status();
    if !status.is_success() {
        let after = answer.headers().get("retry-after").and_then(|v| v.to_str().ok());
        let wait = (status == reqwest::StatusCode::TOO_MANY_REQUESTS).then(|| pause(after));
        return Err(Refused { why: format!("Anthropic answered {status}"), wait });
    }
    let v: Value = answer.json().await.map_err(|e| format!("Anthropic's answer cannot be read: {e}"))?;
    parse_usage(&v).ok_or_else(|| "Anthropic's answer names no plan windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_token_until_it_expires() {
        let raw = r#"{"claudeAiOauth":{"accessToken":"t1","expiresAt":2000}}"#;
        assert_eq!(parse_token(raw, 1000.0).as_deref(), Some("t1"));
        assert_eq!(parse_token(raw, 2000.0), None);
        assert_eq!(parse_token("{}", 0.0), None);
        assert_eq!(parse_token("not json", 0.0), None);
    }

    #[test]
    fn a_refusal_is_followed_by_the_pause_it_asks_for() {
        let min = |n: u64| Duration::from_secs(60 * n);
        assert_eq!((pause(Some("900")), pause(Some(" 300 "))), (min(15), min(5)));
        assert_eq!((pause(None), pause(Some("Sat, 26 Dec 2026 03:00:00 GMT"))), (min(10), min(10)));
        assert_eq!((pause(Some("0")), pause(Some("999999"))), (REFRESH, min(60)));
        assert!(pause(None) + REFRESH < STALE);
    }

    #[test]
    fn keeps_both_windows_preferring_the_precise_figure() {
        let v = json!({
            "five_hour": {"utilization": 1.0, "utilization_precise": 0.6, "resets_at": "a"},
            "seven_day": {"utilization": 18.0, "resets_at": "b"},
        });
        assert_eq!(
            parse_usage(&v),
            Some(json!({"five_hour": {"pct": 0.6, "resets_at": "a"}, "week": {"pct": 18.0, "resets_at": "b"}}))
        );
        assert_eq!(
            parse_usage(&json!({"five_hour": {"utilization": 7, "utilization_precise": null}})),
            Some(json!({"five_hour": {"pct": 7.0, "resets_at": null}, "week": null}))
        );
        assert_eq!(parse_usage(&json!({"five_hour": null, "seven_day": null})), None);
        assert_eq!(
            parse_usage(&json!({"seven_day": {"utilization": 5}})),
            Some(json!({"five_hour": null, "week": {"pct": 5.0, "resets_at": null}}))
        );
    }
}
