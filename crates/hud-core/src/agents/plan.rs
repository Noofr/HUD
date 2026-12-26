//! How much of an agent's plan is used, in windows of so many minutes.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub agent: String,
    pub name: String,
    /// The part of the plan, when it has parts that are counted apart.
    pub of: Option<String>,
    /// When this was said (epoch seconds).
    pub at: f64,
    /// `{"minutes", "pct", "resets_at"}`, shortest first.
    pub windows: Vec<Value>,
}

fn time(v: &Value) -> Option<f64> {
    Some(chrono::DateTime::parse_from_rfc3339(v.as_str()?).ok()?.timestamp() as f64)
}

impl Plan {
    /// As of `now`: a window that has ended since starts at nothing. `None` when all have: it is too old to say anything.
    pub fn as_of(mut self, now: f64) -> Option<Plan> {
        let ended = |w: &Value| time(&w["resets_at"]).is_some_and(|t| t <= now);
        if self.windows.iter().all(ended) {
            return None;
        }
        for w in self.windows.iter_mut().filter(|w| ended(w)) {
            *w = json!({"minutes": w["minutes"], "pct": 0.0, "resets_at": null});
        }
        Some(self)
    }
}

/// Claude's, from the answer about its limits.
pub fn of_claude(limits: &Value, now: f64) -> Option<Plan> {
    let window = |k: &str, minutes: u64| {
        let w = limits.get(k).filter(|w| w.is_object())?;
        Some(json!({"minutes": minutes, "pct": w["pct"], "resets_at": w["resets_at"]}))
    };
    let windows: Vec<Value> = [window("five_hour", 300), window("week", 10080)].into_iter().flatten().collect();
    (!windows.is_empty()).then(|| Plan { agent: super::CLAUDE.into(), name: super::Reader::Claude.name().into(), of: None, at: now, windows })
}

/// Antigravity's, from `agy usage --json`. A group of models that was not used at all is left out, unless all are.
pub fn of_antigravity(said: &Value, now: f64) -> Vec<Plan> {
    let window = |b: &Value| {
        let minutes = match b["window"].as_str()? {
            "5h" => 300,
            "weekly" => 10080,
            _ => return None,
        };
        let pct = ((1.0 - b["remaining_fraction"].as_f64()?) * 1000.0).round() / 10.0;
        Some(json!({"minutes": minutes, "pct": pct.clamp(0.0, 100.0), "resets_at": b["reset_time"]}))
    };
    let plan = |g: &Value| {
        let mut windows: Vec<Value> = g["buckets"].as_array()?.iter().filter_map(window).collect();
        windows.sort_by_key(|w| w["minutes"].as_u64());
        let reader = super::Reader::Antigravity;
        (!windows.is_empty()).then(|| Plan { agent: reader.id().into(), name: reader.name().into(), of: g["name"].as_str().map(String::from), at: now, windows })
    };
    let mut plans: Vec<Plan> = said["command"]["data"]["groups"].as_array().into_iter().flatten().filter_map(plan).collect();
    let used = |p: &Plan| p.windows.iter().any(|w| w["pct"].as_f64() > Some(0.0));
    if plans.iter().any(used) {
        plans.retain(used);
    } else {
        plans.truncate(1);
    }
    plans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_ended_starts_again() {
        let w = |minutes: u64, resets: &str| json!({"minutes": minutes, "pct": 40.0, "resets_at": resets});
        let p = Plan { agent: "codex".into(), name: "Codex".into(), of: None, at: 0.0, windows: vec![w(300, "1970-01-01T01:00:00Z"), w(10080, "1970-01-08T00:00:00Z")] };
        assert_eq!(p.clone().as_of(100.0).unwrap(), p);
        let later = p.clone().as_of(3600.0).unwrap();
        assert_eq!((&later.windows[0]["pct"], &later.windows[1]["pct"]), (&json!(0.0), &json!(40.0)));
        assert_eq!(p.as_of(1e7), None);
    }

    #[test]
    fn reads_antigravitys_groups() {
        let bucket = |window: &str, left: f64| json!({"id": "x", "window": window, "remaining_fraction": left, "reset_time": "2026-12-28T12:36:37Z"});
        let said = |a: f64, b: f64| json!({"command": {"data": {"groups": [
            {"name": "Gemini Models", "buckets": [bucket("weekly", a), bucket("5h", 0.79), bucket("new", 0.1)]},
            {"name": "Claude and GPT models", "buckets": [bucket("weekly", b), bucket("5h", 1.0)]}]}}});
        let plans = of_antigravity(&said(0.776, 1.0), 5.0);
        assert_eq!(plans.len(), 1);
        assert_eq!((plans[0].of.as_deref(), &plans[0].windows[0]["pct"], &plans[0].windows[1]["pct"]), (Some("Gemini Models"), &json!(21.0), &json!(22.4)));
        assert_eq!(of_antigravity(&said(0.776, 0.5), 5.0).len(), 2);
        assert!(of_antigravity(&json!({"error": "signed out"}), 5.0).is_empty());
    }
}
