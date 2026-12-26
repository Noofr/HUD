//! What the HUD knows of each agent beside its transcripts: how a session is continued, and what its hooks can do.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, RwLock};

use serde::Deserialize;
use serde_json::Value;

use super::plan::Plan;
use super::{described, Reader, CLAUDE};
use crate::tracker::SessionSnap;

/// What an agent's hook tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Means {
    /// It is about to ask the user, and takes an answer from the hook. Only such an event is ever answered.
    Ask,
    /// It has asked the user, in its own window.
    Asked,
    Working,
    Waiting,
    Ended,
    /// An agent of the session's, or of one of those, is at work. Any event may name one: it tells of that helper then.
    Helper,
    HelperEnded,
}

/// How an agent is told to call the hook program. The file has the form of Claude Code's settings.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hooks {
    /// The file they are in, seen from the home folder.
    pub file: String,
    /// The agent's names of the events.
    pub events: BTreeMap<String, Means>,
    /// The agent counts the time a hook may take in thousandths.
    #[serde(default)]
    pub milliseconds: bool,
    /// The agent has no hooks but takes plug-ins: the file is one, and calls the hook program with the events.
    #[serde(skip)]
    pub plug_in: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub id: String,
    pub name: String,
    /// The program, as it is typed in a terminal.
    pub command: String,
    /// What follows the program to continue the session `{id}`; empty when that is not possible.
    #[serde(default)]
    pub resume: Vec<String>,
    #[serde(default)]
    pub hooks: Option<Hooks>,
    /// What the user has to know when the hooks are set up.
    #[serde(default)]
    pub hint: Option<String>,
    /// Its names of tools that Claude Code has too, so that a request is shown like one of Claude Code's.
    #[serde(default)]
    pub tools: BTreeMap<String, String>,
    #[serde(skip)]
    pub reader: Option<Reader>,
}

impl Agent {
    fn of(reader: Reader) -> Agent {
        let (command, resume) = match reader {
            Reader::Claude => ("claude", ["--resume", "{id}"]),
            Reader::Codex => ("codex", ["resume", "{id}"]),
            Reader::Antigravity => ("agy", ["--conversation", "{id}"]),
        };
        let asks = |file: &str| Hooks { file: file.into(), events: BTreeMap::from([("PermissionRequest".into(), Means::Ask)]), milliseconds: false, plug_in: false };
        Agent {
            id: reader.id().into(),
            name: reader.name().into(),
            command: command.into(),
            resume: resume.map(String::from).into(),
            hooks: match reader {
                Reader::Claude => Some(asks(".claude/settings.json")),
                Reader::Codex => Some(asks(".codex/hooks.json")),
                // its hook runs before every tool, and no answer means yes: the HUD must not be what lets something run
                Reader::Antigravity => None,
            },
            hint: (reader == Reader::Codex).then(|| "The next time Codex starts it asks whether you trust this hook. Say yes there, or it stays off.".into()),
            tools: BTreeMap::new(),
            reader: Some(reader),
        }
    }

    fn open_code() -> Agent {
        let events = [
            ("PermissionRequest", Means::Ask),
            ("UserPromptSubmit", Means::Working),
            ("Notification", Means::Asked),
            ("Stop", Means::Waiting),
            ("SubagentStart", Means::Helper),
            ("SubagentStop", Means::HelperEnded),
            ("SessionEnd", Means::Ended),
        ];
        Agent {
            id: "opencode".into(),
            name: "OpenCode".into(),
            command: "opencode".into(),
            resume: ["-s", "{id}"].map(String::from).into(),
            hooks: Some(Hooks {
                file: ".config/opencode/plugins/hud.js".into(),
                events: events.map(|(e, m)| (e.into(), m)).into(),
                milliseconds: false,
                plug_in: true,
            }),
            hint: None,
            tools: BTreeMap::new(),
            reader: None,
        }
    }

    pub fn answers(&self) -> &'static str {
        let has = |m: Means| self.hooks.as_ref().is_some_and(|h| h.events.values().any(|e| *e == m));
        match (has(Means::Ask), has(Means::Asked)) {
            (true, _) => "yes",
            (_, true) => "waits",
            _ => "no",
        }
    }

    /// The command that continues the session `id`; `None` when the id is none, or the agent cannot.
    pub fn cli(&self, id: &str) -> Option<Cli> {
        if !session_id_ok(id) || self.resume.is_empty() {
            return None;
        }
        Some(Cli { command: self.command.clone(), args: self.resume.iter().map(|a| a.replace("{id}", id)).collect() })
    }
}

/// Letters, digits, `-` and `_`: nothing that a shell or the agent could take for something else.
fn session_id_ok(id: &str) -> bool {
    (8..=64).contains(&id.len()) && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A program and its arguments, none of which needs quotes in any shell.
#[derive(Debug, Clone, PartialEq)]
pub struct Cli {
    pub command: String,
    pub args: Vec<String>,
}

impl Cli {
    pub fn line(&self, program: &str) -> String {
        format!("{program} {}", self.args.join(" "))
    }
}

/// Every agent the HUD knows, and what it hears of them beside their transcripts.
pub struct Agents {
    known: Vec<Arc<Agent>>,
    /// Plans that are asked for, not read from transcripts; by the agent's id.
    plans: RwLock<BTreeMap<String, Vec<Plan>>>,
    /// Sessions of the agents that have no transcripts.
    sessions: described::Sessions,
}

impl Default for Agents {
    fn default() -> Agents {
        // a test reads this file too, so it is never missing
        let qwen = described::parse(include_str!("qwen.json")).ok();
        let known = Reader::ALL.map(Agent::of).into_iter().chain(qwen).chain([Agent::open_code()]);
        Agents { known: known.map(Arc::new).collect(), plans: RwLock::default(), sessions: Default::default() }
    }
}

impl Agents {
    /// With those that are described in the files of `dir`. Also says which files were not taken, and why.
    pub fn with_described(dir: &Path) -> (Agents, Vec<String>) {
        let (mut agents, mut refused) = (Agents::default(), Vec::new());
        let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.retain(|f| f.extension().is_some_and(|e| e == "json"));
        files.sort();
        for f in files {
            let read = std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| described::parse(&t));
            match read.and_then(|a| agents.takes(&a).map(|()| a)) {
                Ok(a) => agents.known.push(Arc::new(a)),
                Err(why) => refused.push(format!("{}: {why}", f.display())),
            }
        }
        (agents, refused)
    }

    /// Whether `new` leaves the others alone: two agents in one settings file would take each other's hooks out.
    fn takes(&self, new: &Agent) -> Result<(), String> {
        let file = |a: &Agent| a.hooks.as_ref().map(|h| h.file.split('/').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/").to_lowercase());
        for a in &self.known {
            if a.id == new.id {
                return Err(format!("there is an agent {} already", a.id));
            }
            if file(new).is_some() && file(a) == file(new) {
                return Err(format!("{} has its hooks there", a.name));
            }
        }
        Ok(())
    }

    /// Takes note of what a hook tells of an agent without transcripts.
    pub fn hear(&self, agent: &Agent, means: Means, payload: &Value, now: f64) {
        if agent.reader.is_none() {
            self.sessions.hear(agent, means, payload, now);
        }
    }

    pub fn sessions(&self, now: f64) -> Vec<SessionSnap> {
        self.sessions.snapshot(now)
    }

    /// The agent and the folder of a session that was heard of. Without `agent`, any agent's.
    pub fn session(&self, agent: Option<&str>, id: &str) -> Option<(String, Option<String>)> {
        self.sessions.find(agent, id)
    }

    pub fn count(&self, agent: &str) -> usize {
        self.sessions.count(agent)
    }

    /// Forgets what was heard of an agent's sessions.
    pub fn forget(&self, agent: &str) {
        self.sessions.forget(agent);
    }

    pub fn all(&self) -> impl Iterator<Item = &Arc<Agent>> {
        self.known.iter()
    }

    pub fn find(&self, id: &str) -> Option<&Arc<Agent>> {
        self.known.iter().find(|a| a.id == id)
    }

    pub fn set_plans(&self, id: &str, plans: Vec<Plan>) {
        self.plans.write().unwrap_or_else(|e| e.into_inner()).insert(id.into(), plans);
    }

    pub fn plans(&self) -> Vec<Plan> {
        self.plans.read().unwrap_or_else(|e| e.into_inner()).values().flatten().cloned().collect()
    }

    /// The agent that sent `payload` to the HUD, and what it tells with it.
    pub fn sender(&self, payload: &Value) -> Option<(&Arc<Agent>, Means)> {
        let Some(id) = payload.get(SENT_BY) else {
            return Some((self.find(CLAUDE)?, Means::Ask)); // Claude Code calls the hook for nothing else
        };
        let agent = self.find(id.as_str()?)?;
        let event = payload.get("hook_event_name")?.as_str()?;
        Some((agent, *agent.hooks.as_ref()?.events.get(event)?))
    }
}

/// Where the hook program writes which agent called it.
pub const SENT_BY: &str = "hud_agent";
/// And where the HUD keeps that agent's name, to show.
pub const NAME_OF: &str = "hud_agent_name";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continues_a_session_with_the_agents_own_command() {
        let agents = Agents::default();
        let line = |agent: &str, id: &str| agents.find(agent)?.cli(id).map(|c| c.line(&c.command));
        assert_eq!(line("claude", "0248cf75-bf55").as_deref(), Some("claude --resume 0248cf75-bf55"));
        assert_eq!(line("codex", "0248cf75-bf55").as_deref(), Some("codex resume 0248cf75-bf55"));
        assert_eq!(line("antigravity", "0248cf75-bf55").as_deref(), Some("agy --conversation 0248cf75-bf55"));
        assert_eq!(line("qwen", "0248cf75-bf55").as_deref(), Some("qwen --resume 0248cf75-bf55"));
        assert_eq!(line("opencode", "ses_0248cf75").as_deref(), Some("opencode -s ses_0248cf75"));
        for bad in ["", "short", "--resume-all", "a b c d e f", "$(whoami)x", "../../../x", "aaaaaaaa;ls", &"a".repeat(65)] {
            assert_eq!(line("codex", bad), None, "{bad}");
        }
    }

    #[test]
    fn no_file_takes_the_place_or_the_hooks_of_another_agent() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, id: &str, file: &str| {
            let text = serde_json::json!({"id": id, "name": id, "command": id, "hooks": {"file": file, "events": {"PermissionRequest": "ask"}}});
            std::fs::write(dir.path().join(name), text.to_string()).unwrap();
        };
        put("a.json", "one", ".one/settings.json");
        put("b.json", "claude", ".x/settings.json");
        put("c.json", "two", ".Claude/settings.json");
        put("d.json", "three", ".codex//hooks.json");
        put("e.json", "four", ".one/settings.json");
        let (agents, refused) = Agents::with_described(dir.path());
        assert_eq!(agents.all().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["claude", "codex", "antigravity", "qwen", "opencode", "one"]);
        assert_eq!(refused.len(), 4, "{refused:?}");
        assert!(refused[1].contains("Claude has its hooks there"), "{refused:?}");
    }

    #[test]
    fn only_an_agent_that_is_about_to_ask_is_answered() {
        let of = |id: &str| Agents::default().find(id).unwrap().answers();
        assert_eq!(["claude", "codex", "antigravity", "qwen", "opencode"].map(of), ["yes", "yes", "no", "yes", "yes"]);
    }
}
