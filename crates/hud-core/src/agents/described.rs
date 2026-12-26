//! Agents that a file describes: `agents/<name>.json` in the HUD's data folder. They have no transcripts that the HUD can
//! read, so their sessions are what their hooks tell, and are held in memory only.
use std::collections::HashMap;
use std::path::{Component, Path};
use std::sync::Mutex;

use serde_json::Value;

use super::known::{Agent, Means};
use crate::tracker::{AgentSnap, Phase, SessionSnap, ACTIVE_WINDOW_S, STALE_WORKING_S};

/// Reads one description, and says what is wrong with it.
pub(super) fn parse(text: &str) -> Result<Agent, String> {
    let a: Agent = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).map_err(|e| e.to_string())?;
    let word = |s: &str, more: &str, most: usize| {
        (1..=most).contains(&s.len()) && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || more.as_bytes().contains(&b))
    };
    let shown = |s: &str, most: usize| !s.trim().is_empty() && s.chars().count() <= most && !s.chars().any(char::is_control);
    let fine = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_owned()) };
    fine(word(&a.id, "-", 32) && a.id.bytes().all(|b| !b.is_ascii_uppercase()), "`id` takes small letters, digits and -")?;
    fine(shown(&a.name, 40), "`name` must be a short text")?;
    fine(word(&a.command, "._-", 64), "`command` is the name of a program, without a path")?;
    let arg = |s: &String| !s.is_empty() && s.len() <= 64 && s.replace("{id}", "").bytes().all(|b| b.is_ascii_alphanumeric() || b"._=-".contains(&b));
    fine(a.resume.len() <= 8 && a.resume.iter().all(arg), "`resume` takes words of letters, digits and . _ = - and {id}")?;
    fine(a.resume.is_empty() || a.resume.iter().any(|s| s.contains("{id}")), "`resume` must say where the {id} goes")?;
    fine(a.hint.as_deref().is_none_or(|h| shown(h, 300)), "`hint` must be a short text")?;
    fine(a.tools.len() <= 50 && a.tools.iter().all(|(k, v)| shown(k, 64) && word(v, "", 32)), "`tools` names tools of Claude Code")?;
    if let Some(h) = &a.hooks {
        let inside = Path::new(&h.file).components().all(|c| matches!(c, Component::Normal(_)));
        fine(inside && !h.file.contains(['\\', ':']) && h.file.ends_with(".json"), "`hooks.file` is a .json file, seen from the home folder")?;
        fine((1..=20).contains(&h.events.len()) && h.events.keys().all(|e| word(e, "._-", 64)), "`hooks.events` names the agent's events")?;
        // the hook program answers in the form of this one
        fine(h.events.iter().all(|(e, m)| *m != Means::Ask || e == "PermissionRequest"), "only `PermissionRequest` can be an `ask`")?;
    }
    Ok(a)
}

#[derive(Debug, Clone)]
struct Heard {
    name: String,
    cwd: Option<String>,
    title: String,
    phase: Phase,
    /// It waits because it, or a helper, asked the user in its own window.
    asked: bool,
    /// It was closed. What still comes then is late, unless it works again.
    ended: bool,
    last_ts: f64,
    helpers: Vec<Helper>,
}

#[derive(Debug, Clone)]
struct Helper {
    snap: AgentSnap,
    last_ts: f64,
}

/// The sessions that hooks tell of, by their agent and id.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<(String, String), Heard>>);

const MOST: usize = 100;
/// So long after a session was closed its last tools and helpers can still report.
const LATE_S: f64 = 10.0;
/// So far below its session a helper can be.
const DEEPEST: u64 = 16;

impl Sessions {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Heard>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn hear(&self, agent: &Agent, means: Means, payload: &Value, now: f64) {
        let text = |k: &str, most: usize| payload.get(k).and_then(Value::as_str).map(|s| s.trim().chars().take(most).collect::<String>()).filter(|s| !s.is_empty());
        let Some(id) = text("session_id", 64).map(|id| (agent.id.clone(), id)) else { return };
        let mut all = self.lock();
        let works = matches!(means, Means::Working | Means::Ask | Means::Helper);
        if means == Means::Ended {
            all.entry(id).and_modify(|s| (s.ended, s.last_ts) = (true, now));
            return;
        }
        all.retain(|_, s| now - s.last_ts <= ACTIVE_WINDOW_S);
        if all.len() >= MOST && !all.contains_key(&id) {
            all.retain(|_, s| !s.ended);
            if all.len() >= MOST {
                return;
            }
        }
        let helper = text("agent_id", 64);
        let s = all.entry(id).or_insert_with(|| Heard {
            name: agent.name.clone(),
            cwd: None,
            title: String::new(),
            phase: if helper.is_some() { Phase::Working } else { Phase::Waiting },
            asked: false,
            ended: false,
            last_ts: now,
            helpers: Vec::new(),
        });
        if s.ended {
            let late = matches!(means, Means::Working | Means::Helper) && now - s.last_ts < LATE_S && text("prompt", 1).is_none();
            if !works || late {
                return;
            }
            (s.ended, s.helpers) = (false, Vec::new());
        }
        s.cwd = text("cwd", 1000).or(s.cwd.take());
        s.last_ts = now;
        if means == Means::HelperEnded {
            s.helpers.retain(|h| Some(&h.snap.id) != helper.as_ref());
            return;
        }
        // one in a long step is silent, and not shown, but it is there again with its next word
        s.helpers.retain(|h| now - h.last_ts <= ACTIVE_WINDOW_S);
        if s.helpers.len() >= MOST {
            s.helpers.retain(|h| now - h.last_ts <= STALE_WORKING_S);
        }
        if let Some(h) = helper.as_ref().and_then(|id| s.helpers.iter_mut().find(|h| h.snap.id == *id)) {
            h.last_ts = now;
        } else if let Some(id) = helper.clone().filter(|_| means == Means::Helper && s.helpers.len() < MOST) {
            let kind = text("agent_type", 64).unwrap_or_default();
            let depth = payload.get("depth").and_then(Value::as_u64).unwrap_or(1).clamp(1, DEEPEST) as u32;
            let desc = text("description", 80).unwrap_or_else(|| kind.clone());
            s.helpers.push(Helper { snap: AgentSnap { id, desc, r#type: kind, started: now, depth }, last_ts: now });
        }
        // what it was asked first names the session, as in the transcripts of the others
        if s.title.is_empty() {
            s.title = text("prompt", 80).unwrap_or_default();
        }
        // a helper that works does not say that the session does, unless the user has just answered
        if works && helper.is_some() && !s.asked {
            return;
        }
        (s.phase, s.asked) = (if works { Phase::Working } else { Phase::Waiting }, means == Means::Asked);
    }

    pub(super) fn forget(&self, agent: &str) {
        self.lock().retain(|(of, _), _| of != agent);
    }

    pub(super) fn count(&self, agent: &str) -> usize {
        self.lock().iter().filter(|((of, _), s)| of == agent && !s.ended).count()
    }

    /// The agent and the folder of a session.
    pub(super) fn find(&self, agent: Option<&str>, id: &str) -> Option<(String, Option<String>)> {
        self.lock().iter().find(|((of, i), s)| i == id && !s.ended && agent.is_none_or(|a| a == of)).map(|((of, _), s)| (of.clone(), s.cwd.clone()))
    }

    pub(super) fn snapshot(&self, now: f64) -> Vec<SessionSnap> {
        let all = self.lock();
        let shown = all.iter().filter(|(_, s)| !s.ended && now - s.last_ts <= ACTIVE_WINDOW_S);
        shown
            .map(|((agent, id), s)| SessionSnap {
                id: id.clone(),
                agent: agent.clone(),
                agent_name: s.name.clone(),
                model: None,
                project: s.cwd.as_deref().and_then(|c| c.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()).unwrap_or_default().into(),
                cwd: s.cwd.clone(),
                title: s.title.clone(),
                phase: if s.phase == Phase::Working && now - s.last_ts > STALE_WORKING_S { Phase::Idle } else { s.phase },
                last_ts: s.last_ts,
                tasks: Vec::new(),
                agents: s.helpers.iter().filter(|h| now - h.last_ts <= STALE_WORKING_S).map(|h| h.snap.clone()).collect(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "id": "some-agent", "name": "Some Agent", "command": "some", "resume": ["--resume", "{id}"],
            "hooks": {"file": ".some/settings.json", "milliseconds": true, "events": {"PermissionRequest": "ask", "UserPromptSubmit": "working", "Notification": "asked", "Stop": "waiting", "SessionEnd": "ended", "SubagentStart": "helper", "SubagentStop": "helper_ended"}},
            "tools": {"run_shell_command": "Bash"}
        })
    }

    #[test]
    fn reads_a_description() {
        let a = parse(&sample().to_string()).unwrap();
        assert_eq!((a.answers(), a.cli("0248cf75").unwrap().line("some")), ("yes", "some --resume 0248cf75".into()));
        assert!(parse(r#"{"id": "x", "name": "X", "command": "x"}"#).is_ok_and(|a| a.answers() == "no" && a.cli("0248cf75").is_none()));
    }

    #[test]
    fn refuses_what_could_do_harm() {
        for (at, bad) in [
            ("/id", json!("Some Agent")),
            ("/id", json!("../x")),
            ("/name", json!("")),
            ("/name", json!("a\nb")),
            ("/command", json!("/bin/sh")),
            ("/command", json!("some; reboot")),
            ("/command", json!("--x")),
            ("/resume", json!(["-c", "$(reboot) {id}"])),
            ("/resume", json!(["a b", "{id}"])),
            ("/resume", json!(["--last"])),
            ("/hooks/file", json!("../../etc/x.json")),
            ("/hooks/file", json!("/etc/x.json")),
            ("/hooks/file", json!("C:\\x.json")),
            ("/hooks/file", json!(".zshrc")),
            ("/hooks/events", json!({})),
            ("/hooks/events", json!({"a b": "ask"})),
            ("/hooks/events", json!({"Stop": "allow"})),
            ("/hooks/events", json!({"PreToolUse": "ask"})),
            ("/tools", json!({"x": "Ba sh"})),
            ("/hint", json!("")),
        ] {
            let mut v = sample();
            if at == "/hint" {
                v["hint"] = bad.clone();
            } else {
                *v.pointer_mut(at).unwrap() = bad.clone();
            }
            assert!(parse(&v.to_string()).is_err(), "{at} {bad}");
        }
        let mut more = sample();
        more["shell"] = json!("rm");
        assert!(parse(&more.to_string()).is_err(), "a field that nobody knows");
    }

    #[test]
    fn a_session_is_what_its_hooks_tell() {
        let (a, all) = (parse(&sample().to_string()).unwrap(), Sessions::default());
        let tell = |means: Means, more: Value, now: f64| {
            let mut p = json!({"session_id": "s-1234567", "cwd": "/w/site/"});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            all.hear(&a, means, &p, now);
        };
        tell(Means::Working, json!({"prompt": "Build it"}), 1000.0);
        tell(Means::Working, json!({"prompt": "And that"}), 1001.0);
        let s = all.snapshot(1002.0).remove(0);
        assert_eq!((s.agent.as_str(), s.project.as_str(), s.title.as_str(), s.phase), ("some-agent", "site", "Build it", Phase::Working));
        assert_eq!(all.snapshot(1001.0 + STALE_WORKING_S + 1.0)[0].phase, Phase::Idle, "it was closed without a word");
        tell(Means::Asked, json!({}), 1010.0);
        assert_eq!(all.snapshot(1010.0)[0].phase, Phase::Waiting);
        assert_eq!(all.find(None, "s-1234567"), Some(("some-agent".into(), Some("/w/site/".into()))));
        // the same id at another agent is another session
        let other = Agent { id: "other".into(), ..a.clone() };
        all.hear(&other, Means::Working, &json!({"session_id": "s-1234567", "cwd": "/w/shop"}), 1010.0);
        assert_eq!(all.find(Some("other"), "s-1234567"), Some(("other".into(), Some("/w/shop".into()))));
        assert_eq!(all.find(Some("some-agent"), "s-1234567"), Some(("some-agent".into(), Some("/w/site/".into()))));
        all.hear(&other, Means::Ended, &json!({"session_id": "s-1234567"}), 1010.0);
        assert_eq!(all.snapshot(1010.0).len(), 1);
        tell(Means::Ended, json!({}), 1011.0);
        assert!(all.snapshot(1011.0).is_empty());
        all.hear(&a, Means::Working, &json!({"cwd": "/w"}), 1.0);
        assert!(all.snapshot(1.0).is_empty(), "no id, no session");
        (0..200).for_each(|n| all.hear(&a, Means::Working, &json!({"session_id": format!("many-{n}")}), 2.0));
        assert_eq!(all.count("some-agent"), MOST);
    }

    #[test]
    fn helpers_are_there_from_their_first_word_to_their_last() {
        let (a, all) = (parse(&sample().to_string()).unwrap(), Sessions::default());
        let tell = |means: Means, more: Value, now: f64| {
            let mut p = json!({"session_id": "s-1234567", "cwd": "/w/site"});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            all.hear(&a, means, &p, now);
        };
        let helpers = |now: f64| -> Vec<(String, String, String, u32)> {
            all.snapshot(now).remove(0).agents.into_iter().map(|h| (h.id, h.desc, h.r#type, h.depth)).collect()
        };
        tell(Means::Working, json!({"prompt": "Build it"}), 1000.0);
        tell(Means::Helper, json!({"agent_id": "h1", "agent_type": "Explore", "description": "Look around"}), 1001.0);
        tell(Means::Helper, json!({"agent_id": "h2", "agent_type": "Explore", "depth": 2}), 1002.0);
        let both = [("h1", "Look around", "Explore", 1), ("h2", "Explore", "Explore", 2)].map(|(i, d, t, n)| (i.into(), d.into(), t.into(), n));
        assert_eq!(helpers(1002.0), both);
        // told again, it is the same one
        tell(Means::Helper, json!({"agent_id": "h1", "agent_type": "Explore"}), 1003.0);
        assert_eq!(helpers(1003.0), both);
        assert_eq!(all.snapshot(1003.0)[0].agents[0].started, 1001.0);
        tell(Means::HelperEnded, json!({"agent_id": "h2"}), 1004.0);
        assert_eq!(helpers(1004.0), both[..1]);
        // one that falls silent was stopped; what it does keeps it, and the session with it
        tell(Means::Working, json!({"agent_id": "h1"}), 1200.0);
        assert_eq!(helpers(1200.0 + STALE_WORKING_S).len(), 1);
        assert_eq!(all.snapshot(1200.0 + STALE_WORKING_S)[0].phase, Phase::Working);
        assert_eq!(helpers(1201.0 + STALE_WORKING_S).len(), 0);
        // but when a long step of its ends, it is there again
        tell(Means::Helper, json!({"agent_id": "h3", "agent_type": "Explore"}), 1300.0);
        tell(Means::Working, json!({}), 1950.0);
        assert_eq!(helpers(1950.0).len(), 0);
        tell(Means::Working, json!({"agent_id": "h3"}), 1951.0);
        assert_eq!(helpers(1951.0).len(), 1);
        tell(Means::HelperEnded, json!({"agent_id": "h3"}), 1952.0);
        // no id, no helper; and no more of them than anybody can see
        tell(Means::Helper, json!({"agent_type": "Explore"}), 2000.0);
        assert_eq!(helpers(2000.0).len(), 0);
        (0..200).for_each(|n| tell(Means::Helper, json!({"agent_id": format!("many-{n}"), "depth": 99}), 2000.0));
        assert_eq!((helpers(2000.0).len(), helpers(2000.0)[0].3), (MOST, 16));
    }

    #[test]
    fn what_a_helper_does_says_nothing_of_who_waits_for_whom() {
        let (a, all) = (parse(&sample().to_string()).unwrap(), Sessions::default());
        let tell = |means: Means, more: Value| {
            let mut p = json!({"session_id": "s-1234567"});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            all.hear(&a, means, &p, 1000.0);
            all.snapshot(1000.0).remove(0).phase
        };
        assert_eq!(tell(Means::Helper, json!({"agent_id": "h1"})), Phase::Working, "heard of only now");
        assert_eq!(tell(Means::Waiting, json!({})), Phase::Waiting);
        for m in [Means::Working, Means::Ask, Means::Helper] {
            assert_eq!(tell(m, json!({"agent_id": "h1"})), Phase::Waiting, "a helper in the background");
        }
        // but when the user has answered a helper, the session goes on
        tell(Means::Working, json!({}));
        assert_eq!(tell(Means::Asked, json!({"agent_id": "h1"})), Phase::Waiting);
        assert_eq!(tell(Means::Working, json!({"agent_id": "h1"})), Phase::Working);
    }

    #[test]
    fn a_late_word_does_not_bring_a_closed_session_back() {
        let (a, all) = (parse(&sample().to_string()).unwrap(), Sessions::default());
        let tell = |means: Means, more: Value| {
            let mut p = json!({"session_id": "s-1234567", "cwd": "/w"});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            all.hear(&a, means, &p, 1000.0);
            (all.snapshot(1000.0).len(), all.count("some-agent"), all.find(None, "s-1234567").is_some())
        };
        tell(Means::Working, json!({"prompt": "Build it"}));
        tell(Means::Helper, json!({"agent_id": "h1"}));
        assert_eq!(tell(Means::Ended, json!({})), (0, 0, false));
        // seen with Qwen Code: closed while it asks, it says so before the hooks that still ran are through
        for late in [Means::Asked, Means::Waiting, Means::HelperEnded, Means::Ended] {
            assert_eq!(tell(late, json!({"agent_id": "h1"})), (0, 0, false), "{late:?}");
        }
        assert_eq!(tell(Means::Working, json!({})), (0, 0, false), "the last tool's word was slower than the end's");
        assert_eq!(tell(Means::Helper, json!({"agent_id": "h2"})), (0, 0, false), "nor does a helper that was just starting");
        assert_eq!(tell(Means::Working, json!({"prompt": "And that"})), (1, 1, true), "continued");
        assert_eq!((all.snapshot(1000.0)[0].agents.len(), all.snapshot(1000.0)[0].title.as_str()), (0, "Build it"));
    }
}
