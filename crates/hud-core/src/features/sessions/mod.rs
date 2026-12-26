//! What every session on every paired machine is doing: the tracker, the waiting requests and the peers in one answer.

use super::Keep::{self, Only, Whole};
use super::{whole, Ask, Feature, Form, Reply, Topic};
use crate::agents::plan::{self, Plan};
use crate::agents::CLAUDE;
use crate::api::{blocking, num, truthy, AppState, PeerView};
use crate::settings_sync::settings_rev;
use crate::tracker::TrackerSnap;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

pub struct Sessions;

const SESSION: Keep = Only(&[("project", Whole), ("agent", Whole), ("agent_name", Whole), ("machine", Whole), ("phase", Whole), ("last_ts", Whole)]);
const STATE_FOR_WEB: Keep = Only(&[
    ("now", Whole),
    ("machine", Whole),
    ("sessions", SESSION),
    ("usage", Whole),
    ("usage_by_machine", Whole),
    ("peers", Only(&[("name", Whole), ("online", Whole)])),
    ("budgets", Whole),
    ("limits", Whole),
    ("plans", Only(&[("agent", Whole), ("name", Whole), ("of", Whole), ("windows", Whole)])),
    ("permissions", Only(&[("project", Whole), ("agent", Whole), ("agent_name", Whole), ("machine", Whole), ("created", Whole)])),
]);
const HISTORY_FOR_WEB: Keep = Only(&[("sessions", SESSION)]);

#[async_trait]
impl Feature for Sessions {
    fn topics(&self) -> &'static [Topic] {
        const { &[
            Topic {
                for_modules: Some(Form { about: "your sessions with their titles, tasks and folders, what waits for an answer, and usage", reduce: for_modules }),
                for_web: Some(Form { about: "project names, session status and usage", reduce: |v| STATE_FOR_WEB.of(&for_modules(v)) }),
                live: Some(Duration::from_secs(1)),
                ..Topic::new("state", "state", Duration::from_secs(2))
            },
            Topic {
                for_modules: whole("your past sessions with their titles and folders"),
                for_web: Some(Form { about: "the projects and times of past sessions", reduce: |v| HISTORY_FOR_WEB.of(&v) }),
                live: Some(Duration::from_secs(5)),
                ..Topic::new("history", "history", Duration::from_secs(15))
            },
        ] }
    }

    /// A request is shown at once.
    fn news(&self, topic: &str, _ask: &Ask<'_>, core: &AppState) -> Option<watch::Receiver<u64>> {
        (topic == "state").then(|| core.broker.changes())
    }

    async fn read(&self, topic: &str, ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        match topic {
            "history" => Reply::json(200, json!({"sessions": history(core, ask.now).await})),
            _ => state(core, ask.now).await.map_or_else(|| Reply::json(500, json!({"error": "internal"})), |v| Reply::json(200, v)),
        }
    }
}

/// An allow list: whatever `/api/state` grows next stays out of modules until it is added here. Never the request's id,
/// input, card or questions.
pub fn for_modules(state: Value) -> Value {
    let mut out = Map::new();
    for k in ["now", "machine", "sessions", "usage", "usage_by_machine", "usage_by_agent", "peers", "budgets", "limits", "plans"] {
        if let Some(v) = state.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    let permissions = state.get("permissions").and_then(Value::as_array).into_iter().flatten().map(|p| {
        let text = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("");
        let project = text("cwd").trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next();
        let created = p.get("created").filter(|c| c.is_number()).cloned().unwrap_or(json!(0));
        let mut out = json!({"tool": text("tool"), "project": project, "machine": text("machine"), "created": created});
        for k in ["agent", "agent_name"].into_iter().filter(|k| !text(k).is_empty()) {
            out[k] = json!(text(k));
        }
        out
    });
    out.insert("permissions".into(), permissions.collect());
    Value::Object(out)
}

async fn state(core: &Arc<AppState>, now: f64) -> Option<Value> {
    let c = core.clone();
    let snap = blocking(move || c.snapshot(now)).await?;
    let views = core.peers.as_ref().map(|p| p.views()).unwrap_or_default();
    let mut out = merged_state(&snap, core.broker.pending(), &core.machine(), &views);
    let cfg = core.cfg();
    out["budgets"] = serde_json::to_value(&cfg.budgets).unwrap_or(json!({}));
    out["settings_rev"] = json!(settings_rev(&cfg.ui));
    let luma = *core.wallpaper.read().unwrap_or_else(|e| e.into_inner());
    out["wallpaper_luma"] = json!(luma.map(|l| (l * 1000.0).round() / 1000.0));
    // plan limits are per account: a peer's answer stands in when this machine has none
    // (its Claude Code sign-in expired)
    let own = core.limits.read().unwrap_or_else(|e| e.into_inner()).clone();
    let peers = || views.iter().filter_map(|v| v.state.as_ref()?.get("limits").filter(|l| !l.is_null()).cloned()).next();
    // switched off here: the meters show the estimate, not what another computer was told
    let limits = cfg.plan_limits().then(|| own.or_else(peers)).flatten().unwrap_or(Value::Null);
    let claude = plan::of_claude(&limits, now).filter(|_| cfg.agent_on(CLAUDE));
    drop(cfg);
    let mut plans: Vec<Value> = claude.into_iter().chain(core.plans(now)).map(|p| json!(p)).collect();
    add_plans(&mut plans, now, &views, |id| core.cfg().agent_on(id) && (core.cfg().plan_limits() || id == crate::agents::Reader::Codex.id()));
    out["plans"] = json!(plans);
    out["limits"] = limits;
    Some(out)
}

/// Puts what the other computers heard of each plan among our own `plans`: the newest word counts.
fn add_plans(plans: &mut Vec<Value>, now: f64, views: &[PeerView], on: impl Fn(&str) -> bool) {
    for st in views.iter().filter_map(|v| v.state.as_ref()) {
        let skew = now - num(st.get("now")).unwrap_or(now);
        for p in st.get("plans").and_then(Value::as_array).into_iter().flatten() {
            let (Ok(mut p), true) = (serde_json::from_value::<Plan>(p.clone()), p["agent"].as_str().is_some_and(&on)) else { continue };
            p.at += skew;
            match plans.iter_mut().find(|o| o["agent"] == *p.agent && o["of"] == json!(p.of)) {
                Some(ours) if num(ours.get("at")) >= Some(p.at) => {}
                Some(ours) => *ours = json!(p),
                None => plans.push(json!(p)),
            }
        }
    }
}

/// Tag local sessions/permissions with this machine's name and fold in the peers' state,
/// aligning each peer's clock to ours.
pub fn merged_state(
    local: &TrackerSnap,
    permissions: Vec<Value>,
    machine: &str,
    views: &[PeerView],
) -> Value {
    let local_v = serde_json::to_value(local).unwrap_or(Value::Null);
    let usage = local_v.get("usage").cloned().unwrap_or(Value::Null);
    let tag = |mut v: Value, m: &str| {
        if let Value::Object(o) = &mut v {
            o.insert("machine".into(), json!(m));
        }
        v
    };
    let mut sessions: Vec<Value> = local_v
        .get("sessions")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|s| tag(s.clone(), machine)).collect())
        .unwrap_or_default();
    let mut perms: Vec<Value> = permissions.into_iter().map(|p| tag(p, machine)).collect();
    let mut by_machine = Map::new();
    by_machine.insert(machine.to_string(), usage.clone());
    let mut peers = Vec::new();
    for v in views {
        peers.push(json!({"name": v.name, "online": v.online, "error": v.error}));
        let Some(st) = &v.state else { continue };
        let skew = local.now - num(st.get("now")).unwrap_or(local.now);
        let shift = |o: &mut Value, key: &str| {
            if let Some(x) = num(o.get(key)) {
                o[key] = json!(x + skew);
            }
        };
        for s in st
            .get("sessions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let mut s = tag(s.clone(), &v.name);
            shift(&mut s, "last_ts");
            if let Some(Value::Array(ags)) = s.get_mut("agents") {
                for a in ags {
                    shift(a, "started");
                }
            }
            sessions.push(s);
        }
        for p in st
            .get("permissions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let mut p = tag(p.clone(), &v.name);
            shift(&mut p, "created");
            perms.push(p);
        }
        if let Some(u) = st.get("usage").filter(|u| truthy(u)) {
            by_machine.insert(v.name.clone(), u.clone());
        }
    }
    sessions.sort_by(|a, b| {
        num(b.get("last_ts"))
            .unwrap_or(0.0)
            .total_cmp(&num(a.get("last_ts")).unwrap_or(0.0))
    });
    json!({
        "now": local.now, "machine": machine, "sessions": sessions, "permissions": perms,
        "usage": usage, "usage_by_machine": by_machine, "usage_by_agent": local_v["usage_by_agent"], "peers": peers,
    })
}

async fn history(core: &Arc<AppState>, now: f64) -> Vec<Value> {
    let c = core.clone();
    let rows = blocking(move || c.history(now))
        .await
        .unwrap_or_default();
    let me = core.machine();
    let mut out: Vec<Value> = rows
        .iter()
        .filter_map(|r| serde_json::to_value(r).ok())
        .map(|mut v| {
            v["machine"] = json!(me);
            v
        })
        .collect();
    if let Some(p) = &core.peers {
        for (name, rows) in p.histories().await {
            for mut r in rows {
                if let Value::Object(o) = &mut r {
                    let live = o.get("live").is_some_and(truthy);
                    o.insert("machine".into(), json!(name));
                    o.insert("live".into(), json!(live));
                    out.push(r);
                }
            }
        }
    }
    out.sort_by(|a, b| {
        num(b.get("last_ts"))
            .unwrap_or(0.0)
            .total_cmp(&num(a.get("last_ts")).unwrap_or(0.0))
    });
    out
}
