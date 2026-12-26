//! Portable pieces of the in-app updater: version compare, the idle rule, the token and the
//! schedule. The download/verify/install loop lives in `hud-app` (`update.rs`).

use crate::config::Config;
use std::time::Duration;

/// First check this long after start.
pub const CHECK_FIRST: Duration = Duration::from_secs(5);
/// Then check this often, unless `update.check_secs` says otherwise.
pub const CHECK_EVERY: Duration = Duration::from_secs(3600);
/// The shortest `update.check_secs`.
pub const CHECK_MIN: Duration = Duration::from_secs(15);
/// Failed checks double the wait up to this.
pub const BACKOFF_MAX: Duration = Duration::from_secs(6 * 3600);
/// How often idle is checked once a verified update is waiting.
pub const IDLE_POLL: Duration = Duration::from_secs(2);
/// At most one `update: auth failed` line per this long.
pub const AUTH_LOG_EVERY: Duration = Duration::from_secs(3600);
/// No `move_widget` / `request_view` / `save_settings` for this long: not in the middle of a drag or click.
pub const IDLE_AFTER_MS: u64 = 2_000;

/// `1.2.3` or `v1.2.3` as numbers; `None` when any part is not a number.
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let s = s.trim();
    let s = s.strip_prefix('v').unwrap_or(s);
    if s.is_empty() {
        return None;
    }
    s.split('.').map(|p| p.parse::<u64>().ok()).collect()
}

/// Is `latest_tag` (may start with `v`) newer than `current`? Unparseable → false.
pub fn newer(current: &str, latest_tag: &str) -> bool {
    match (parse_version(current), parse_version(latest_tag)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

/// What the idle rule looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    /// The view machine's state (`widget` / `opening` / `dashboard` / `folding`).
    pub view: String,
    /// When the shell last moved the widget, asked for a view or saved settings (app ms).
    pub last_touch_ms: u64,
    pub now_ms: u64,
    pub cursor_in_widget: bool,
    pub permission_pending: bool,
}

/// Safe to restart now. The user wants updates installed whether or not they are using the machine
/// (dashboard open, cursor on the widget, a permission card showing: a waiting hook falls back to
/// Claude Code's own prompt). Only an open/fold animation or a drag/click in the last 2 s waits.
pub fn idle(a: &Activity) -> bool {
    a.view != "opening"
        && a.view != "folding"
        && a.now_ms.saturating_sub(a.last_touch_ms) >= IDLE_AFTER_MS
        && a.last_touch_ms <= a.now_ms
}

/// The non-empty `update.token` string from the config. Never log it.
pub fn token(cfg: &Config) -> Option<String> {
    let t = cfg.extra.get("update")?.get("token")?.as_str()?.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// The `update` keys of the config, apart from the token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    /// `update.repo` as (owner, name); `None` when unset. `Err` when it is not `owner/name`.
    pub repo: Result<Option<(String, String)>, ()>,
    pub every: Duration,
}

pub fn settings(cfg: &Config) -> Settings {
    let get = |k| cfg.extra.get("update").and_then(|u| u.get(k));
    let part = |p: &str| {
        !matches!(p, "" | "." | "..") && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    };
    let repo = match get("repo") {
        None => Ok(None),
        Some(v) => v
            .as_str()
            .and_then(|s| s.split_once('/'))
            .filter(|(o, n)| part(o) && part(n))
            .map(|(o, n)| Some((o.to_string(), n.to_string())))
            .ok_or(()),
    };
    Settings {
        enabled: get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
        repo,
        every: get("check_secs")
            .and_then(|v| v.as_u64())
            .map_or(CHECK_EVERY, |s| Duration::from_secs(s).max(CHECK_MIN)),
    }
}

/// The wait before the next check, given the last wait and whether that check failed.
pub fn next_wait(last: Duration, every: Duration, failed: bool) -> Duration {
    if failed {
        last.saturating_mul(2).min(BACKOFF_MAX.max(every))
    } else {
        every
    }
}
