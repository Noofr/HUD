//! The setup window: how things stand, and one change per step. What a step changes, it can take back. Only the HUD's
//! own pages reach it. It is no general way to write `config.json`: every value is checked, and nothing else is taken.

mod pair;

use super::launch::{self, Launcher};
use super::media::player_pref;
use super::{Ask, Feature, Reply, Stop, Topic};
use crate::api::{blocking, save_ui, AppState};
use crate::config::{Config, BACKGROUNDS};
use crate::features::brain::graph::{expand_tilde, list_projects, status_dir, unsuitable_root};
use crate::agents::{Agent, CLAUDE};
use crate::hook_setup::{Hook, Place};
use crate::platform;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::task::JoinHandle;

/// What only the app around the server can do.
pub trait Host: Send + Sync {
    /// The program that the agents ask for permission.
    fn hook(&self) -> Option<PathBuf>;
    /// Does the HUD start when the user signs in? `None`: it cannot be set here.
    fn login(&self) -> Option<bool>;
    fn set_login(&self, on: bool) -> Result<(), String>;
    /// Ends this HUD and starts it again.
    fn restart(&self) -> Result<(), String>;
    fn quit(&self) -> Result<(), String>;
    /// Opens the setup window, or brings it to the front; `false` closes it.
    fn window(&self, open: bool) -> Result<(), String>;
}

/// Folders in the home folder where people keep their projects.
const USUAL: [&str; 9] = ["projects", "code", "dev", "src", "repos", "git", "workspace", "work", "Developer"];
const MOST_FOLDERS: usize = 20;
const NOT_HERE: &str = "Not available here";

pub struct Setup {
    home: PathBuf,
    launcher: Option<Arc<dyn Launcher>>,
    host: Option<Arc<dyn Host>>,
    /// The settings that are read only when the HUD starts, as they were then.
    began: OnceLock<Began>,
    /// Projects folders that were set while this HUD runs; they may come back even while their disk is away.
    had: Mutex<Vec<String>>,
    /// One change of an agent's settings at a time.
    hook: Mutex<()>,
}

#[derive(PartialEq)]
struct Began {
    folders: Vec<String>,
    player: String,
    sync: Value,
}

impl Began {
    fn of(c: &Config) -> Began {
        let peers: Vec<Value> = c.sync.peers.iter().map(|p| json!([p.name, p.host, p.port])).collect();
        Began {
            folders: c.brain.folders.clone(),
            player: player(c),
            sync: json!([c.sync.machine, c.sync.key, c.sync.listen, peers]),
        }
    }
}

fn player(c: &Config) -> String {
    let p = player_pref(&c.extra);
    if p.is_empty() { "auto".into() } else { p }
}

type Done = Result<Map<String, Value>, String>;

impl Setup {
    pub fn new(home: PathBuf, launcher: Option<Arc<dyn Launcher>>, host: Option<Arc<dyn Host>>) -> Arc<Setup> {
        Arc::new(Setup { home, launcher, host, began: OnceLock::new(), had: Mutex::default(), hook: Mutex::new(()) })
    }

    /// The folder's whole path; `~` is the home folder.
    fn whole(&self, folder: &str) -> PathBuf {
        expand_tilde(PathBuf::from(folder), &self.home)
    }

    /// The hook program, unless this is a test HUD: that one never touches an agent's settings.
    fn hook_exe(&self, core: &AppState) -> Option<PathBuf> {
        self.host.as_ref().filter(|_| !core.paths.dev)?.hook()
    }

    /// The agent's hooks as they are now; `null` when the HUD has none for it, or cannot set them here.
    fn hook(&self, agent: &Agent, core: &AppState) -> Value {
        let (Some(place), Some(exe)) = (Place::of(agent, &self.home), self.hook_exe(core)) else { return Value::Null };
        let (state, detail) = match place.look(&exe) {
            Hook::Off => ("off", String::new()),
            Hook::On => ("on", String::new()),
            Hook::Other(command) => ("other", command),
            Hook::Broken(why) => ("broken", why),
        };
        json!({"state": state, "detail": detail, "file": place.file, "lines": place.lines(&exe)})
    }

    fn agent(&self, a: &Agent, sessions: usize, c: &Config, core: &AppState) -> Value {
        let command = self.launcher.as_ref().is_some_and(|l| l.which(&a.command).is_some());
        // where it writes; not the folder around that, which the HUD makes when it adds the hook
        let folder = a.reader.is_some_and(|r| r.root(&self.home).is_dir());
        json!({
            "id": a.id, "name": a.name, "found": command || folder || sessions > 0, "command": command, "sessions": sessions,
            "on": c.agent_on(&a.id), "answers": a.answers(), "hook": self.hook(a, core), "hint": a.hint,
        })
    }

    fn look(&self, core: &AppState) -> Value {
        let (mut folders, mut sessions) = (HashSet::new(), HashMap::new());
        for s in core.lock_tracker().all_sessions() {
            folders.extend(s.cwd.clone());
            *sessions.entry(s.reader).or_insert(0) += 1;
        }
        let c = core.cfg().clone();
        let agents = core.agents.all().map(|a| self.agent(a, a.reader.map_or_else(|| core.agents.count(&a.id), |r| sessions.get(&r).copied().unwrap_or(0)), &c, core));
        let found = self.launcher.as_ref().map(|l| launch::found(platform::OS, l.as_ref())["terminals"].clone());
        json!({
            "agents": agents.collect::<Vec<_>>(),
            "plan_limits": c.plan_limits(),
            "folders": {
                "chosen": c.brain.folders,
                "found": self.places(&folders, &c.brain.folders),
                "missing": c.brain.folders.iter().filter(|f| !self.whole(f).is_dir()).collect::<Vec<_>>(),
                "status": status_dir(&c.brain.folders.iter().map(PathBuf::from).collect::<Vec<_>>(), &self.home),
            },
            // Windows gives the cover with the track; elsewhere it is loaded from Spotify
            "music": {"player": player(&c), "choices": platform::PLAYERS, "system_covers": matches!(platform::OS, platform::Os::Windows)},
            "terminal": {"chosen": c.launch.terminal, "found": found.unwrap_or(json!([]))},
            "look": {
                "dash_opacity": c.ui.dash_opacity.clamp(0.0, 1.0), "bg_opacity": c.ui.bg_opacity.clamp(0.0, 1.0),
                "buddies": c.ui.buddies, "effects": c.ui.effects, "background": c.ui.background,
            },
            "login": self.host.as_ref().and_then(|h| h.login()),
            "pairing": pair::look(&c),
            // a sync that was switched off stays off, also when the same computer is paired again
            "restart": self.began.get().is_some_and(|b| *b != Began::of(&c)) || core.peers.as_ref().is_some_and(|p| p.is_off()),
            "can_restart": self.host.is_some(),
        })
    }

    /// Folders that hold projects: the usual names, and where Claude Code worked before. Nothing else is looked into, and
    /// nothing where a look alone makes the system ask the user.
    fn places(&self, worked_in: &HashSet<String>, chosen: &[String]) -> Vec<Value> {
        let usual = USUAL.iter().chain(platform::PROJECT_PLACES).map(|n| self.home.join(n));
        let mut parents: Vec<PathBuf> = worked_in.iter().filter_map(|f| Some(Path::new(f).parent()?.to_path_buf())).collect();
        parents.retain(|p| !platform::ASKS_FIRST.iter().any(|n| p.starts_with(self.home.join(n))));
        parents.sort();
        let home = self.home.canonicalize().unwrap_or_else(|_| self.home.clone());
        let asks = |real: &Path| platform::ASKS_FIRST.iter().any(|n| real.starts_with(home.join(n)));
        let mut seen = HashSet::new();
        usual
            .chain(parents)
            .filter(|p| !unsuitable_root(p, &self.home))
            // `projects` may be a link into one of those; a folder that is chosen already was allowed
            .filter(|p| !p.canonicalize().is_ok_and(|real| asks(&real)) || chosen.iter().any(|c| self.whole(c) == *p))
            // a disk that takes no notice of capitals has `code` and `Code` as one
            .filter(|p| p.canonicalize().is_ok_and(|real| seen.insert(real)))
            .filter_map(|p| {
                let projects = list_projects(std::slice::from_ref(&p), &self.home).len();
                let written = chosen.iter().find(|c| self.whole(c) == p).map(PathBuf::from).unwrap_or(p);
                (projects > 0).then(|| json!({"path": written, "projects": projects}))
            })
            .take(MOST_FOLDERS)
            .collect()
    }

    fn set_hook(&self, body: &Map<String, Value>, core: &AppState) -> Done {
        let on = switch(body)?;
        let exe = self.hook_exe(core).ok_or(NOT_HERE)?;
        let id = body.get("agent").map_or(Some(CLAUDE), Value::as_str).unwrap_or_default();
        let agent = core.agents.find(id).ok_or("Unknown agent")?;
        let place = Place::of(agent, &self.home).ok_or_else(|| format!("The HUD cannot answer for {}", agent.name))?;
        let _one = self.hook.lock().unwrap_or_else(|e| e.into_inner());
        let change = match (place.look(&exe), on) {
            (Hook::Broken(why), _) => return Err(why),
            (Hook::On, true) | (Hook::Off, false) => Default::default(),
            (_, true) => place.install(&exe).map_err(|e| e.to_string())?,
            (_, false) => place.uninstall().map_err(|e| e.to_string())?,
        };
        Ok(Map::from_iter([("backup".into(), json!(change.backup))]))
    }

    /// The folders as they are to be saved.
    fn folders(&self, v: &Value, now: &[String]) -> Result<Vec<String>, String> {
        let list = v.as_array().ok_or("`folders` must be a list")?;
        let mut had = self.had.lock().unwrap_or_else(|e| e.into_inner());
        had.extend(self.began.get().map_or(&[][..], |b| &b.folders).iter().chain(now).cloned());
        had.sort();
        had.dedup();
        if list.len() > MOST_FOLDERS.max(now.len()).max(self.began.get().map_or(0, |b| b.folders.len())) {
            return Err(format!("At most {MOST_FOLDERS} folders"));
        }
        let mut out: Vec<String> = Vec::new();
        for f in list {
            let f = f.as_str().ok_or("`folders` must be a list of names")?.trim();
            let known = |l: &[String]| l.iter().any(|k| k == f);
            if !known(now) && !known(&had) {
                let p = self.whole(f);
                if !p.is_absolute() {
                    return Err(format!("Write the whole path of the folder: {f}"));
                }
                if !p.is_dir() {
                    return Err(format!("There is no folder {f}"));
                }
                if unsuitable_root(&p, &self.home) {
                    return Err(format!("{f} is too much: choose the folder that holds your projects"));
                }
            }
            if !out.iter().any(|o| o == f) {
                out.push(f.to_string());
            }
        }
        Ok(out)
    }

    fn save(&self, body: &Map<String, Value>, core: &AppState) -> Done {
        if body.is_empty() {
            return Err("Nothing to save".into());
        }
        let now = core.cfg().clone();
        let mut next = now.clone();
        for (key, v) in body {
            match key.as_str() {
                "plan_limits" => next.set_plan_limits(v.as_bool().ok_or("`plan_limits` must be true or false")?),
                "folders" => next.brain.folders = self.folders(v, &now.brain.folders)?,
                "agents" => {
                    for (id, on) in v.as_object().ok_or("`agents` must be an object")? {
                        let known = core.agents.find(id).ok_or_else(|| format!("Unknown agent: {id}"))?;
                        next.set_agent(&known.id, on.as_bool().ok_or("An agent is on (true) or off (false)")?);
                    }
                }
                "player" => {
                    let p = v.as_str().ok_or("Unknown player")?;
                    let known = platform::PLAYERS.contains(&p) || p == player(&now) || self.began.get().is_some_and(|b| b.player == p);
                    next.set_player(known.then_some(p).ok_or("Unknown player")?);
                }
                "terminal" => {
                    let body = json!({"launch": {"terminal": v}});
                    launch::apply_settings(&mut next, body.as_object().ok_or("Unknown terminal")?)?;
                }
                "look" => {
                    check_look(v)?;
                    next.apply_ui_changes(v);
                }
                _ => return Err(format!("Unknown setting: {key}")),
            }
        }
        // only what was asked for: something else may have been saved meanwhile
        save_ui(core, |c| {
            for key in body.keys() {
                match key.as_str() {
                    "plan_limits" => c.set_plan_limits(next.plan_limits()),
                    "folders" => c.brain.folders = next.brain.folders.clone(),
                    "agents" => body[key].as_object().into_iter().flatten().for_each(|(id, on)| c.set_agent(id, on == &Value::Bool(true))),
                    "player" => c.set_player(&player(&next)),
                    "terminal" => {
                        c.launch.terminal = next.launch.terminal;
                        c.launch.extra.remove("terminal"); // a value that this version could not read
                    }
                    _ => c.apply_ui_changes(&body[key]),
                }
            }
            Ok(())
        })?;
        core.choose_agents();
        Ok(Map::new())
    }
}

/// `{"on": true}` or `{"on": false}`.
fn switch(body: &Map<String, Value>) -> Result<bool, String> {
    Ok(body.get("on").and_then(Value::as_bool).ok_or("`on` must be true or false")?)
}

fn check_look(v: &Value) -> Result<(), String> {
    for (key, v) in v.as_object().ok_or("`look` must be an object")? {
        let fine = match key.as_str() {
            "dash_opacity" | "bg_opacity" => v.as_f64().is_some_and(|n| (0.0..=1.0).contains(&n)),
            "buddies" | "effects" => v.is_boolean(),
            "background" => v.as_str().is_some_and(|b| BACKGROUNDS.contains(&b)),
            _ => false,
        };
        if !fine {
            return Err(format!("Unknown look: {key}"));
        }
    }
    Ok(())
}

#[async_trait]
impl Feature for Arc<Setup> {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic::new("setup", "setup", Duration::from_secs(30))] }
    }

    async fn read(&self, _topic: &str, _ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let (me, core) = (self.clone(), core.clone());
        Reply::found(blocking(move || me.look(&core)).await)
    }

    fn actions(&self) -> &'static [&'static str] {
        &["setup/hook", "setup/login", "setup/save", "setup/code", "setup/pair", "setup/restart", "setup/quit", "setup/window"]
    }

    async fn act(&self, action: &str, body: &Map<String, Value>, core: &Arc<AppState>) -> Reply {
        let (me, core, body, action) = (self.clone(), core.clone(), body.clone(), action.to_string());
        let done = blocking(move || -> Done {
            let host = || me.host.as_ref().ok_or(NOT_HERE.to_string());
            match action.as_str() {
                "setup/hook" => me.set_hook(&body, &core),
                "setup/login" => host()?.set_login(switch(&body)?).map(|()| Map::new()),
                // whoever installs or removes the program asks for this; a request that waits then goes to the terminal
                "setup/quit" => host()?.quit().map(|()| Map::new()),
                "setup/window" => host()?.window(switch(&body)?).map(|()| Map::new()),
                "setup/save" => me.save(&body, &core),
                "setup/code" => pair::code(&core),
                "setup/pair" => pair::pair(&body, &core),
                _ if !core.broker.pending().is_empty() => Err("An agent is waiting for an answer. Answer it first.".into()),
                _ => host()?.restart().map(|()| Map::new()),
            }
        });
        match done.await {
            None => Reply::not_found(),
            Some(Ok(mut v)) => {
                v.insert("ok".into(), true.into());
                Reply::json(200, v.into())
            }
            Some(Err(e)) => Reply::json(400, json!({"ok": false, "error": e})),
        }
    }

    fn start(&self, core: &Arc<AppState>, _stop: &Stop) -> Vec<JoinHandle<()>> {
        self.began.get_or_init(|| Began::of(&core.cfg()));
        Vec::new()
    }
}
