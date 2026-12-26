//! Permission broker: holds PermissionRequest hook requests until the user
//! clicks Allow/Deny (or picks answers). Nothing is ever decided except by an explicit
//! "allow" or "deny" passed to [`Broker::decide`] / [`Broker::decide_with`].

use crate::agents::{Reader, CLAUDE, NAME_OF, SENT_BY};
use crate::config::Permissions;
use crate::perm_card::{self, cut};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{watch, Notify};

/// Never show a request longer than the hook waits.
pub const REQUEST_TTL_S: f64 = 115.0;
/// Hook stopped long-polling: it was killed or answered elsewhere. A wait whose connection
/// drops cancels at once; this is the backstop for a hook killed between 20 s slices.
pub const HOOK_GONE_S: f64 = 25.0;
pub const DENY_MESSAGE: &str = "Denied from the HUD.";
pub const KEEP_PLANNING: &str = "Keep planning — not approved from the HUD.";
/// More than this many at once and nobody reads them: the next ones are left to their agent.
pub const MAX_WAITING: usize = 200;
const MAX_QUESTIONS: usize = 4;
const MAX_OPTIONS: usize = 6;
const MAX_REASON: usize = 500;

/// What the hook prints: the decision, plus the tool input to run with (`allow`) or the reason (`deny`).
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub decision: String,
    pub updated_input: Option<Value>,
    pub message: Option<String>,
    /// "Always allow": the one stored suggestion the user picked, as an array.
    pub updated_permissions: Option<Value>,
}

type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

struct Req {
    payload: Value,
    /// What the pages get, made once: every page asks for it again and again.
    shown: Map<String, Value>,
    created: f64,
    last_poll: f64,
    decision: Option<Outcome>,
    notify: Arc<Notify>,
}

impl Req {
    /// Its hook waits no longer.
    fn expired(&self, now: f64) -> bool {
        now - self.created > REQUEST_TTL_S || now - self.last_poll > HOOK_GONE_S
    }
}

pub struct Broker {
    reqs: Mutex<HashMap<String, Req>>,
    /// The agents that are not answered. Read and written only while `reqs` is locked, so that no request slips past.
    off: Mutex<HashSet<String>>,
    clock: Clock,
    permissions: Permissions,
    changes: watch::Sender<u64>,
}

impl Default for Broker {
    fn default() -> Self {
        Self::new()
    }
}

impl Broker {
    pub fn new() -> Broker {
        Self::with_clock(Arc::new(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0)
        }))
    }

    pub fn with_clock(clock: Clock) -> Broker {
        Broker {
            reqs: Mutex::new(HashMap::new()),
            off: Default::default(),
            clock,
            permissions: Permissions::default(),
            changes: Default::default(),
        }
    }

    /// The `permissions` config section, used to build each request's card.
    pub fn with_permissions(mut self, permissions: Permissions) -> Broker {
        self.permissions = permissions;
        self
    }

    /// Moves whenever a request is added, answered or cancelled.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Req>> {
        self.reqs.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Takes a request in. One of an agent that is switched off, or one too many, is gone at once, as one that was cancelled.
    pub fn add(&self, payload: Value) -> String {
        let rid: String = uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(12)
            .collect();
        let now = (self.clock)();
        let shown = self.shown(&rid, now, &payload);
        let mut g = self.lock();
        drop_expired(&mut g, now);
        if g.values().filter(|r| r.decision.is_none()).count() >= MAX_WAITING || self.off.lock().unwrap_or_else(|e| e.into_inner()).contains(sent_by(&payload)) {
            return rid;
        }
        g.insert(
            rid.clone(),
            Req {
                payload,
                shown,
                created: now,
                last_poll: now,
                decision: None,
                notify: Arc::new(Notify::new()),
            },
        );
        drop(g);
        self.changed();
        rid
    }

    fn shown(&self, rid: &str, created: f64, payload: &Value) -> Map<String, Value> {
        let mut o = Map::new();
        o.insert("id".into(), json!(rid));
        o.insert("created".into(), json!(created));
        o.insert("agent".into(), payload.get(SENT_BY).cloned().unwrap_or(json!(CLAUDE)));
        o.insert("agent_name".into(), payload.get(NAME_OF).cloned().unwrap_or(json!(Reader::Claude.name())));
        if let Value::Object(s) = summarize(payload) {
            o.extend(s);
        }
        o.insert("card".into(), perm_card::card(payload, &self.permissions));
        o
    }

    pub fn decide(&self, rid: &str, decision: &str) -> bool {
        self.decide_with(rid, decision, None)
    }

    /// `answers` (AskUserQuestion only): one array of picked option indices per question.
    /// The broker turns them into `updatedInput` from the stored request, so a page can
    /// never rewrite a tool's input. Returns false when the decision does not fit the request.
    pub fn decide_with(&self, rid: &str, decision: &str, answers: Option<&Value>) -> bool {
        self.decide_full(rid, decision, answers, None, None)
    }

    /// A decide request body, from the page or a peer. An `always` or `reason` of the wrong
    /// type rejects the whole decision rather than being dropped.
    pub fn decide_body(&self, rid: &str, body: &Value) -> bool {
        let given = |k: &str| body.get(k).filter(|v| !v.is_null());
        let always = given("always").map(Value::as_u64);
        let reason = given("reason").map(Value::as_str);
        if always == Some(None) || reason == Some(None) {
            return false;
        }
        let decision = body.get("decision").and_then(Value::as_str).unwrap_or("");
        self.decide_full(
            rid,
            decision,
            given("answers"),
            always.flatten(),
            reason.flatten(),
        )
    }

    /// `always` (allow only) is the id of an offered suggestion on this request's card;
    /// `reason` (deny only) replaces the deny message.
    pub fn decide_full(
        &self,
        rid: &str,
        decision: &str,
        answers: Option<&Value>,
        always: Option<u64>,
        reason: Option<&str>,
    ) -> bool {
        let mut g = self.lock();
        let Some(r) = g.get_mut(rid) else {
            return false;
        };
        if r.decision.is_some() || r.expired((self.clock)()) {
            return false;
        }
        let Some(mut o) = outcome_for(&r.payload, decision, answers) else {
            return false;
        };
        if let Some(id) = always {
            let stored = usize::try_from(id)
                .ok()
                .and_then(|id| perm_card::suggestion(&r.payload, id));
            match stored {
                Some(s) if decision == "allow" => o.updated_permissions = Some(json!([s])),
                _ => return false,
            }
        }
        if let Some(reason) = reason {
            if decision != "deny" {
                return false;
            }
            let reason: String = reason.trim().chars().take(MAX_REASON).collect();
            if !reason.is_empty() {
                o.message = Some(reason);
            }
        }
        r.decision = Some(o);
        r.notify.notify_waiters();
        self.changed();
        true
    }

    pub async fn wait(&self, rid: &str, timeout: Duration) -> Option<String> {
        self.wait_outcome(rid, timeout).await.map(|o| o.decision)
    }

    /// Long-poll for a decision. If this future is dropped before it finishes (the hook was
    /// killed and its connection closed), the request is cancelled at once.
    pub async fn wait_outcome(&self, rid: &str, timeout: Duration) -> Option<Outcome> {
        let mut guard = CancelOnDrop {
            broker: self,
            rid,
            armed: true,
        };
        let r = self.wait_inner(rid, timeout).await;
        guard.armed = false;
        r
    }

    async fn wait_inner(&self, rid: &str, timeout: Duration) -> Option<Outcome> {
        let notify = {
            let mut g = self.lock();
            let r = g.get_mut(rid)?;
            r.last_poll = (self.clock)();
            r.notify.clone()
        };
        // Register as a waiter BEFORE checking the decision, so a `decide`
        // landing after the check still wakes us (notify_waiters only wakes
        // already-registered futures) and one landing before is seen by the check.
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let done = self.lock().get(rid).is_none_or(|r| r.decision.is_some()); // or cancelled just now
        if !done {
            let _ = tokio::time::timeout(timeout, notified).await;
        }
        let mut g = self.lock();
        let r = g.get_mut(rid)?;
        r.last_poll = (self.clock)();
        let d = r.decision.clone();
        if d.is_some() {
            g.remove(rid);
        }
        d
    }

    /// Lets the hook go without an answer, at once. False when the request is gone or has its answer: that one stands,
    /// its hook is about to fetch it.
    pub fn cancel(&self, rid: &str) -> bool {
        let mut g = self.lock();
        if g.get(rid).is_none_or(|r| r.decision.is_some()) {
            return false;
        }
        if let Some(r) = g.remove(rid) {
            r.notify.notify_waiters();
        }
        drop(g);
        self.changed();
        true
    }

    /// From now on these agents, and no others, get no answers. What they still ask is handed back.
    pub fn switch_off(&self, agents: HashSet<String>) {
        let mut g = self.lock();
        let before = g.len();
        g.retain(|_, r| {
            let stays = r.decision.is_some() || !agents.contains(sent_by(&r.payload));
            if !stays {
                r.notify.notify_waiters();
            }
            stays
        });
        let gone = g.len() < before;
        *self.off.lock().unwrap_or_else(|e| e.into_inner()) = agents;
        drop(g);
        if gone {
            self.changed();
        }
    }

    pub fn pending(&self) -> Vec<Value> {
        let now = (self.clock)();
        let mut g = self.lock();
        drop_expired(&mut g, now);
        let mut items: Vec<&Req> = g.values().filter(|r| r.decision.is_none()).collect();
        items.sort_by(|a, b| a.created.total_cmp(&b.created));
        items.into_iter().map(|r| Value::Object(r.shown.clone())).collect()
    }
}

/// A hook that still listens goes at once, as after a sleep of the computer.
fn drop_expired(reqs: &mut HashMap<String, Req>, now: f64) {
    reqs.retain(|_, r| {
        let stays = !r.expired(now);
        if !stays {
            r.notify.notify_waiters();
        }
        stays
    });
}

struct CancelOnDrop<'a> {
    broker: &'a Broker,
    rid: &'a str,
    armed: bool,
}

impl Drop for CancelOnDrop<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.broker.cancel(self.rid);
        }
    }
}

fn sent_by(payload: &Value) -> &str {
    payload.get(SENT_BY).and_then(Value::as_str).unwrap_or(CLAUDE)
}

/// Whether Claude Code sent it. Only Claude Code takes changed input and new rules.
pub(crate) fn from_claude(payload: &Value) -> bool {
    payload.get(SENT_BY).is_none()
}

fn tool_input(payload: &Value) -> Value {
    match payload.get("tool_input") {
        Some(v @ Value::Object(_)) => v.clone(),
        _ => json!({}),
    }
}

/// The outcome a decision gives for this request, or `None` if it doesn't fit.
fn outcome_for(payload: &Value, decision: &str, answers: Option<&Value>) -> Option<Outcome> {
    let tool = payload
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut o = Outcome {
        decision: decision.to_string(),
        updated_input: None,
        message: None,
        updated_permissions: None,
    };
    match decision {
        "deny" => {
            o.message = Some(
                if tool == "ExitPlanMode" {
                    KEEP_PLANNING
                } else {
                    DENY_MESSAGE
                }
                .to_string(),
            );
        }
        "allow" => match tool {
            _ if !from_claude(payload) => {} // no other agent takes more than a plain yes
            // Claude Code needs updatedInput for these two; "allow" alone does not answer them.
            "AskUserQuestion" => {
                let mut inp = tool_input(payload);
                inp["answers"] = answer_map(&inp, answers?)?;
                o.updated_input = Some(inp);
            }
            "ExitPlanMode" => o.updated_input = Some(tool_input(payload)),
            _ => {}
        },
        _ => return None,
    }
    Some(o)
}

/// `[[i, ..], ..]` (one entry per question) -> `{"<question>": "<label>[, <label>..]"}`.
fn answer_map(inp: &Value, answers: &Value) -> Option<Value> {
    let qs = inp.get("questions")?.as_array()?;
    let picks = answers.as_array()?;
    if qs.is_empty() || picks.len() != qs.len() {
        return None;
    }
    let mut out = Map::new();
    for (q, pick) in qs.iter().zip(picks) {
        let text = q.get("question")?.as_str()?;
        let opts = q.get("options")?.as_array()?;
        let multi = q.get("multiSelect").is_some_and(truthy);
        let mut idx: Vec<usize> = Vec::new();
        for i in pick.as_array()? {
            let i = usize::try_from(i.as_u64()?).ok()?;
            if i >= opts.len() || i >= MAX_OPTIONS {
                return None;
            }
            if !idx.contains(&i) {
                idx.push(i);
            }
        }
        if idx.is_empty() || (!multi && idx.len() != 1) {
            return None;
        }
        idx.sort_unstable();
        let labels: Option<Vec<&str>> = idx
            .iter()
            .map(|&i| opts[i].get("label")?.as_str())
            .collect();
        // the answers go back by the question's text: two that read the same cannot both be answered
        if out.insert(text.to_string(), json!(labels?.join(", "))).is_some() {
            return None;
        }
    }
    Some(Value::Object(out))
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `json.dumps` default formatting (", " / ": " separators, ensure_ascii).
fn py_dumps(v: &Value, out: &mut String) {
    match v {
        Value::String(s) => {
            out.push('"');
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{8}' => out.push_str("\\b"),
                    '\u{c}' => out.push_str("\\f"),
                    c if (' '..='~').contains(&c) => out.push(c),
                    c => {
                        let mut buf = [0u16; 2];
                        for u in c.encode_utf16(&mut buf) {
                            out.push_str(&format!("\\u{u:04x}"));
                        }
                    }
                }
            }
            out.push('"');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_dumps(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_dumps(&Value::String(k.clone()), out);
                out.push_str(": ");
                py_dumps(x, out);
            }
            out.push('}');
        }
        other => out.push_str(&other.to_string()),
    }
}

pub fn summarize(payload: &Value) -> Value {
    let tool = payload
        .get("tool_name")
        .cloned()
        .unwrap_or_else(|| json!("?"));
    let inp = match payload.get("tool_input") {
        Some(v) if truthy(v) => v.clone(),
        _ => json!({}),
    };
    let get = |k: &str| inp.get(k).cloned().unwrap_or(Value::Null);
    let tool_name = tool.as_str().unwrap_or("");
    if tool_name == "AskUserQuestion" {
        if let Some(qs) = questions(&inp) {
            let first = qs[0]["question"].as_str().unwrap_or("").to_string();
            return json!({
                "tool": tool,
                "detail": cut(&first, 600),
                "description": Value::Null,
                "questions": qs,
                "truncated": over_cap(&inp),
                "cwd": payload.get("cwd").cloned().unwrap_or(Value::Null),
                "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
            });
        }
    }
    let described = inp.get("description").and_then(Value::as_str).map(|d| cut(d, 600));
    let patch = inp.get("command").and_then(Value::as_str).filter(|_| tool_name == "apply_patch").unwrap_or("");
    let files: Vec<&str> = perm_card::patched(patch).into_iter().map(|(_, path)| path).collect();
    if !files.is_empty() {
        return json!({
            "tool": tool,
            "detail": cut(&files.join(", "), 600),
            "description": described,
            "cwd": payload.get("cwd").cloned().unwrap_or(Value::Null),
            "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
        });
    }
    let plan = match (tool_name, inp.get("plan")) {
        ("ExitPlanMode", Some(Value::String(p))) if !p.is_empty() => Some(Value::String(
            p.lines().take(12).collect::<Vec<_>>().join("\n"),
        )),
        _ => None,
    };
    let picked = [
        "command",
        "file_path",
        "notebook_path",
        "url",
        "query",
        "pattern",
        "description",
        "prompt",
    ]
    .iter()
    .map(|k| get(k))
    .find(truthy);
    let picked = plan.or(picked);
    let detail = match picked {
        Some(Value::String(s)) => s,
        Some(v) => {
            let mut s = String::new();
            py_dumps(&v, &mut s);
            s
        }
        None => {
            let mut s = String::new();
            py_dumps(&inp, &mut s);
            cut(&s, 300)
        }
    };
    json!({
        "tool": tool,
        "detail": cut(&detail, 600),
        "description": described,
        "cwd": payload.get("cwd").cloned().unwrap_or(Value::Null),
        "session_id": payload.get("session_id").cloned().unwrap_or(Value::Null),
    })
}

/// AskUserQuestion's questions for the page, capped: ≤4 questions, ≤6 options, text cut.
fn questions(inp: &Value) -> Option<Vec<Value>> {
    let s = |v: &Value, k: &str, n: usize| cut(v.get(k).and_then(Value::as_str).unwrap_or(""), n);
    let qs: Vec<Value> = inp
        .get("questions")?
        .as_array()?
        .iter()
        .take(MAX_QUESTIONS)
        .map(|q| {
            let opts: Vec<Value> = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(MAX_OPTIONS)
                .map(|o| json!({"label": s(o, "label", 80), "description": s(o, "description", 160)}))
                .collect();
            json!({
                "question": s(q, "question", 300),
                "header": s(q, "header", 40),
                "multiSelect": q.get("multiSelect").is_some_and(truthy),
                "options": opts,
            })
        })
        .collect();
    (!qs.is_empty()).then_some(qs)
}

/// The page can't send a full answer, only hand back to the terminal: there are more questions or options than it shows,
/// two questions that read the same (the answers go back by their text), or two options that read the same on the card.
fn over_cap(inp: &Value) -> bool {
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let twice = |mut all: Vec<String>| {
        all.sort();
        all.windows(2).any(|w| w[0] == w[1])
    };
    let qs = list(inp, "questions");
    qs.len() > MAX_QUESTIONS
        || twice(qs.iter().map(|q| cut(&text(q, "question"), 300)).collect())
        || qs.iter().any(|q| {
            let opts = list(q, "options");
            opts.len() > MAX_OPTIONS || twice(opts.iter().map(|o| cut(&text(o, "label"), 80)).collect())
        })
}
