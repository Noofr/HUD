//! Token usage over time, and the account's real plan limits.

pub mod limits;

use super::Keep::{self, Only, Whole};
use super::{whole, Ask, Feature, Form, Reply, Stop, Topic};
use crate::agents::{plan, Reader};
use crate::api::{blocking, AppState};
use crate::runtime::stopped;
use crate::tracker::{weighted, Tracker, FIVE_H, WEEK};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::Instant;

const BUCKET_S: f64 = 3600.0;

/// The last 7 days of weighted usage in hourly buckets, oldest first.
pub fn usage_series(tracker: &Tracker, now: f64) -> Value {
    let mut buckets = [0.0f64; (WEEK / BUCKET_S) as usize];
    let last = buckets.len() - 1;
    for u in tracker.usage_rows(Reader::Claude) {
        let age = now - u.ts;
        if age <= WEEK {
            // the cast saturates, so a timestamp ahead of `now` lands in the newest bucket
            let back = ((age / BUCKET_S) as usize).min(last);
            buckets[last - back] += weighted([u.input, u.output, u.cache_write, u.cache_read]);
        }
    }
    let points: Vec<Value> = buckets
        .iter()
        .enumerate()
        .map(|(i, w)| json!({"t": now - (buckets.len() - i) as f64 * BUCKET_S, "weighted": w}))
        .collect();
    json!({"bucket_secs": BUCKET_S as u64, "points": points})
}

/// Usage over time, and the account's real plan limits, asked for in the background while the user wants them.
pub struct Usage {
    pub ask: Option<limits::Source>,
    /// What `agy usage --json` says.
    pub antigravity: Option<limits::Source>,
}

/// Ends when the user switches the meter off.
async fn switched_off(core: &AppState) {
    while core.cfg().plan_limits() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// How soon a switched meter follows.
const NOTICE: Duration = Duration::from_secs(2);

/// Antigravity's transcripts say nothing of its plan, so it is asked, a few seconds of work each time: while the user wants
/// the meters and worked with it in the last hours.
async fn antigravity(ask: limits::Source, core: Arc<AppState>, stop: Stop) {
    const ID: &str = "antigravity";
    let mut due = Instant::now();
    loop {
        let wanted = {
            let c = core.cfg();
            c.plan_limits() && c.agent_on(ID)
        };
        let used = || core.lock_tracker().transcripts().any(|s| s.reader == Reader::Antigravity && (core.clock)() - s.last_ts < FIVE_H);
        if wanted && Instant::now() >= due && used() {
            let got = tokio::select! {
                _ = stopped(stop.clone()) => return,
                got = ask() => got,
            };
            // no answer leaves the last one, which ends with its windows
            if let Ok(said) = got {
                core.agents.set_plans(ID, plan::of_antigravity(&said, (core.clock)()));
            }
            due = Instant::now() + limits::REFRESH_ANTIGRAVITY;
        }
        tokio::select! {
            _ = stopped(stop.clone()) => return,
            _ = tokio::time::sleep(NOTICE) => {}
        }
    }
}

const FOR_WEB: Keep = Only(&[("bucket_secs", Whole), ("points", Only(&[("t", Whole), ("weighted", Whole)])), ("budgets", Whole)]);

#[async_trait]
impl Feature for Usage {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic {
            for_modules: whole("usage over the last seven days"),
            for_web: Some(Form { about: "usage over the last seven days", reduce: |v| FOR_WEB.of(&v) }),
            live: Some(Duration::from_secs(60)),
            ..Topic::new("usage_series", "usage/series", Duration::from_secs(60))
        }] }
    }

    async fn read(&self, _topic: &str, ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let (c, now) = (core.clone(), ask.now);
        Reply::found(blocking(move || usage_series(&c.lock_tracker(), now)).await)
    }

    /// A failed refresh keeps the last answer until it is stale.
    fn start(&self, core: &Arc<AppState>, stop: &Stop) -> Vec<JoinHandle<()>> {
        let mut tasks: Vec<JoinHandle<()>> = self.antigravity.clone().map(|ask| tokio::spawn(antigravity(ask, core.clone(), stop.clone()))).into_iter().collect();
        let Some(ask) = self.ask.clone() else { return tasks };
        let (core, stop) = (core.clone(), stop.clone());
        let set = |core: &AppState, v| *core.limits.write().unwrap_or_else(|e| e.into_inner()) = v;
        tasks.push(tokio::spawn(async move {
            let (mut last_ok, mut due) = (Instant::now(), Instant::now());
            let mut trouble = None;
            loop {
                if !core.cfg().plan_limits() {
                    set(&core, None);
                    due = Instant::now();
                } else if Instant::now() >= due {
                    let got = tokio::select! {
                        _ = stopped(stop.clone()) => break,
                        _ = switched_off(&core) => continue,
                        got = ask() => got,
                    };
                    let why = got.as_ref().err().map(|e| e.why.clone());
                    if let Some(why) = why.as_ref().filter(|_| why != trouble) {
                        crate::logs::append_capped(&core.paths.hud_log, &format!("plan limits: {why}"));
                    }
                    trouble = why;
                    due = Instant::now() + got.as_ref().err().and_then(|e| e.wait).unwrap_or(limits::REFRESH);
                    let fresh = got.is_ok();
                    if fresh || last_ok.elapsed() >= limits::STALE {
                        set(&core, got.ok());
                    }
                    if fresh {
                        last_ok = Instant::now();
                    }
                }
                tokio::select! {
                    _ = stopped(stop.clone()) => break,
                    _ = tokio::time::sleep(NOTICE) => {}
                }
            }
        }));
        tasks
    }
}
