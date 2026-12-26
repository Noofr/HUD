//! Reads the transcripts of the agents and builds the HUD state.
pub mod session;

pub use session::*;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;

use crate::agents::Reader;

pub const FIVE_H: f64 = 18000.0;
pub const WEEK: f64 = 604800.0;
/// More than this many new bytes in a transcript are read without the tracker's lock.
const READ_AT_ONCE: u64 = 1 << 20;

/// A folder an agent is running in, and when that process started (epoch seconds).
#[derive(Debug, Clone, PartialEq)]
pub struct OpenDir {
    pub agent: Reader,
    /// Empty: it serves sessions in any folder, and does not say which.
    pub dir: String,
    pub since: f64,
    /// What Claude Code itself says about the session in it; `None` when it does not say.
    pub session: Option<OpenSession>,
}

/// The session a running Claude Code has open.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenSession {
    pub id: String,
    pub busy: Option<bool>,
    /// When `busy` last changed (epoch seconds).
    pub changed: f64,
}

/// Folders agents are running in right now; `None` when that cannot be told.
pub type OpenDirs = Arc<dyn Fn() -> Option<Vec<OpenDir>> + Send + Sync>;

/// The running processes; `None` when that cannot be told. Slow at times: never call it with the tracker locked.
pub fn list_dirs(list: Option<OpenDirs>) -> Option<Vec<OpenDir>> {
    catch_unwind(AssertUnwindSafe(list?.as_ref())).ok().flatten()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UsageWindow {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub weighted: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Usage {
    pub five_hour: UsageWindow,
    pub week: UsageWindow,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrackerSnap {
    pub now: f64,
    pub sessions: Vec<SessionSnap>,
    /// Claude Code's alone: the budgets are Claude's.
    pub usage: Usage,
    /// What the other agents used, by their id.
    pub usage_by_agent: BTreeMap<&'static str, Usage>,
}

/// Token counts (input, output, cache write, cache read) as one number comparable to the limits.
pub fn weighted(v: [u64; 4]) -> f64 {
    v[0] as f64 + v[1] as f64 * 5.0 + v[2] as f64 * 1.25 + v[3] as f64 * 0.1
}

fn folder(path: &str) -> String {
    let path = path.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    path.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(path) // Windows' other spelling of a full path
}

fn mtime_secs(meta: &std::fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

/// One folder as last listed: its `.jsonl` files and its subfolders.
struct Folder {
    /// The folder's own time then: it moves when something is added, removed or renamed in it.
    changed: SystemTime,
    /// Whether that time can be trusted to show the next change.
    settled: bool,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    /// The last look that came by.
    look: u64,
}

impl Folder {
    /// Links are followed only with `links`.
    fn list(dir: &Path, changed: SystemTime, links: bool) -> std::io::Result<Folder> {
        // a drive's clock can stand still for up to 2 s (FAT), and a second change in that time would not show
        let mut settled = changed.elapsed().is_ok_and(|age| age > Duration::from_secs(3));
        let (mut files, mut dirs) = (Vec::new(), Vec::new());
        for e in std::fs::read_dir(dir)? {
            let Ok((p, mut kind)) = e.and_then(|e| Ok((e.path(), e.file_type()?))) else {
                settled = false; // something is missing here: look again
                continue;
            };
            if links && kind.is_symlink() {
                settled = false; // what it leads to can change on its own
                let Ok(meta) = std::fs::metadata(&p) else { continue };
                kind = meta.file_type();
            }
            if kind.is_dir() {
                dirs.push(p);
            } else if kind.is_file() && p.extension().is_some_and(|e| e == "jsonl") {
                files.push(p);
            }
        }
        Ok(Folder { changed, settled, files, dirs, look: 0 })
    }
}

#[derive(Debug, PartialEq)]
enum Look {
    /// The folder cannot be read.
    Gone,
    Same,
    /// Every transcript. `true`: a subagent's.
    Changed(BTreeMap<PathBuf, bool>),
}

/// The folders transcripts are in. Listing them all takes long, so only those that changed are listed again.
#[derive(Default)]
struct Folders {
    known: HashMap<PathBuf, Folder>,
    looks: u64,
}

impl Folders {
    /// Claude Code's: `<project>/<session>.jsonl`, and anywhere below `<project>/<session>/subagents`.
    fn look(&mut self, root: &Path) -> Look {
        self.looks += 1;
        let mut changed = false;
        let Some(projects) = self.dirs(root, true, &mut changed) else { return Look::Gone };
        for project in projects {
            let sessions = self.dirs(&project, true, &mut changed).unwrap_or_default();
            let mut below: Vec<PathBuf> = sessions.into_iter().map(|d| d.join(SUBAGENTS)).collect();
            while let Some(dir) = below.pop() {
                below.extend(self.dirs(&dir, false, &mut changed).unwrap_or_default());
            }
        }
        let before = self.known.len();
        self.known.retain(|_, f| f.look == self.looks);
        if !changed && self.known.len() == before {
            return Look::Same;
        }
        let mut found = BTreeMap::new();
        for (dir, f) in &self.known {
            let depth = dir.strip_prefix(root).map_or(0, |d| d.components().count());
            if depth > 0 {
                found.extend(f.files.iter().map(|p| (p.clone(), depth > 1)));
            }
        }
        Look::Changed(found)
    }

    /// The transcripts of `reader` below `root`.
    fn look_for(&mut self, reader: Reader, root: &Path) -> Look {
        if reader == Reader::Claude {
            return self.look(root);
        }
        self.looks += 1;
        let mut changed = false;
        let Some(mut below) = self.dirs(root, true, &mut changed) else { return Look::Gone };
        while let Some(dir) = below.pop() {
            match reader {
                // each session has its folder, with much else in it
                Reader::Antigravity => _ = self.dirs(&dir.join(".system_generated").join("logs"), false, &mut changed),
                _ => below.extend(self.dirs(&dir, false, &mut changed).unwrap_or_default()),
            }
        }
        let before = self.known.len();
        self.known.retain(|_, f| f.look == self.looks);
        if !changed && self.known.len() == before {
            return Look::Same;
        }
        let ours = |p: &&PathBuf| reader != Reader::Antigravity || p.file_name().is_some_and(|n| n == "transcript.jsonl");
        Look::Changed(self.known.values().flat_map(|f| &f.files).filter(ours).map(|p| (p.clone(), false)).collect())
    }

    /// The folders in `dir`; `changed` is set when what is in it is not what it was.
    fn dirs(&mut self, dir: &Path, links: bool, changed: &mut bool) -> Option<Vec<PathBuf>> {
        let time = std::fs::metadata(dir).and_then(|m| m.modified()).ok()?;
        let known = self.known.get_mut(dir).filter(|f| f.settled && f.changed == time);
        if let Some(f) = known {
            f.look = self.looks;
            return Some(f.dirs.clone());
        }
        let new = Folder { look: self.looks, ..Folder::list(dir, time, links).ok()? };
        let same = |old: &Folder| old.files == new.files && old.dirs == new.dirs;
        *changed |= !self.known.get(dir).is_some_and(same);
        let dirs = new.dirs.clone();
        self.known.insert(dir.to_owned(), new);
        Some(dirs)
    }
}

const SUBAGENTS: &str = "subagents";
/// A helper further down is not looked for: transcripts that name each other as their boss must have an end.
const DEEPEST: u32 = 16;

/// The transcript of the session a subagent's transcript belongs to.
fn parent_of(sub: &Path) -> Option<PathBuf> {
    let session = sub.ancestors().find(|a| a.file_name().is_some_and(|n| n == SUBAGENTS))?.parent()?;
    let mut name = session.file_name()?.to_owned();
    name.push(".jsonl");
    Some(session.with_file_name(name))
}

/// A session with what the rest of the machine says about it.
struct Shown<'a> {
    session: &'a Session,
    /// Its newest row, or that of a subagent it is waiting for.
    last_ts: f64,
    phase: Phase,
    /// Its helpers that write their own transcript and are at work, and how far below it each is.
    helpers: Vec<(&'a Session, u32)>,
}

impl Shown<'_> {
    fn current(&self, now: f64) -> bool {
        now - self.last_ts <= ACTIVE_WINDOW_S || self.phase == Phase::Working
    }
}

/// A transcript the tracker has not read yet, or one that changed a lot since. Reading one can take
/// seconds, so it happens between `Tracker::scan` and `Tracker::add`, without the tracker's lock.
#[derive(Debug)]
pub struct Unread {
    session: Session,
    followed: bool,
    /// (mtime, size) before reading, so a write during the read is seen by the next scan.
    stamp: (f64, u64),
}

impl Unread {
    pub fn path(&self) -> &Path {
        &self.session.path
    }

    pub fn read(mut self) -> ReadDone {
        self.session.poll();
        ReadDone(self)
    }
}

/// A transcript that was read, for `Tracker::add`.
pub struct ReadDone(Unread);

/// The transcripts of one agent.
struct Root {
    reader: Reader,
    dir: PathBuf,
    folders: Folders,
    /// The user wants to see this agent.
    on: bool,
}

pub struct Tracker {
    roots: Vec<Root>,
    open_dirs: Option<OpenDirs>,
    /// Transcripts that were found but not read yet; `true` for a subagent's.
    new: BTreeMap<PathBuf, (Reader, bool)>,
    /// Transcripts written to in the last week, read as they grow.
    sessions: BTreeMap<PathBuf, Session>,
    /// Older transcripts, read once and again only when they change: path -> (mtime, size) and content.
    old: BTreeMap<PathBuf, ((f64, u64), Session)>,
}

impl Tracker {
    /// Follows Claude Code's transcripts in `root`; [`Tracker::with`] adds other agents.
    pub fn new(root: PathBuf, open_dirs: Option<OpenDirs>) -> Tracker {
        let tracker = Tracker { roots: Vec::new(), open_dirs, new: BTreeMap::new(), sessions: BTreeMap::new(), old: BTreeMap::new() };
        tracker.with(Reader::Claude, root)
    }

    pub fn with(mut self, reader: Reader, dir: PathBuf) -> Tracker {
        self.roots.push(Root { reader, dir, folders: Folders::default(), on: true });
        self
    }

    /// Shows an agent, or forgets what was read of it. Its transcripts are not looked at while it is off.
    pub fn set_on(&mut self, reader: Reader, on: bool) {
        for root in self.roots.iter_mut().filter(|r| r.reader == reader && r.on != on) {
            (root.on, root.folders) = (on, Folders::default());
            self.sessions.retain(|_, s| s.reader != reader);
            self.old.retain(|_, (_, s)| s.reader != reader);
            self.new.retain(|_, (r, _)| *r != reader);
        }
    }

    /// The newest word on how much of `reader`'s plan is used, and when it was said.
    pub fn plan(&self, reader: Reader) -> Option<&(f64, Value)> {
        self.transcripts().filter(|s| s.reader == reader).filter_map(|s| s.plan.as_ref()).max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Every transcript on this machine that was read and has a timestamp, subagents' included.
    pub fn transcripts(&self) -> impl Iterator<Item = &Session> {
        self.sessions.values().chain(self.old.values().map(|(_, s)| s)).filter(|s| s.last_ts != 0.0)
    }

    /// Every session on this machine.
    pub fn all_sessions(&self) -> Vec<&Session> {
        self.transcripts().filter(|s| !s.sub).collect()
    }

    /// The session a helper works for in the end; a session itself, or a helper whose session is gone, is its own.
    pub fn owner<'a>(&'a self, s: &'a Session) -> &'a Session {
        self.top_of(s).map_or(s, |(top, _)| top)
    }

    /// The session that started a helper.
    fn boss_of(&self, s: &Session) -> Option<&Session> {
        if s.reader == Reader::Claude {
            let p = parent_of(&s.path)?;
            return self.sessions.get(&p).or_else(|| self.old.get(&p).map(|(_, s)| s));
        }
        let boss = s.helper.boss.as_deref()?;
        self.transcripts().find(|o| o.reader == s.reader && o.id == boss)
    }

    /// The session a helper works for in the end, and how far below it the helper is.
    fn top_of(&self, s: &Session) -> Option<(&Session, u32)> {
        let mut at = s.sub.then(|| self.boss_of(s)).flatten()?;
        for depth in 1..=DEEPEST {
            if !at.sub {
                return Some((at, depth.max(s.helper.depth)));
            }
            at = self.boss_of(at)?;
        }
        None
    }

    /// The helpers of a session of Claude Code: those it and they wait for, and those that work for nobody's call.
    fn claude_helpers(&self, session: &Session, free: &[(&Session, u32)]) -> Vec<AgentSnap> {
        let dir = session.path.with_extension("").join(SUBAGENTS);
        let below = self.sessions.range(dir.clone()..).take_while(|(p, _)| p.starts_with(&dir));
        let by_call: HashMap<&str, &Session> = below.filter_map(|(_, s)| Some((s.helper.call.as_deref()?, s))).collect();
        let free = free.iter().filter(|(s, _)| s.helper.depth > 0 && s.helper.call.is_none());
        let mut out: Vec<AgentSnap> = free.clone().map(|(s, depth)| s.as_helper(*depth)).collect();
        let mut bosses: Vec<(&Session, u32)> = std::iter::once((session, 0)).chain(free.copied()).collect();
        while let Some((boss, depth)) = bosses.pop().filter(|(_, d)| *d < DEEPEST) {
            for (call, agent) in &boss.agents {
                let its = by_call.get(call.as_str());
                // it said its last word, and its boss has not heard it yet
                if its.is_some_and(|s| s.phase != Phase::Working && s.agents.is_empty()) {
                    continue;
                }
                out.push(agent.snapshot(call, depth + 1));
                bosses.extend(its.map(|s| (*s, depth + 1)));
            }
        }
        out
    }

    /// Reads what was added to the followed transcripts, and lists the ones that take longer, for `add`, newest first.
    pub fn scan(&mut self, now: f64) -> Vec<Unread> {
        for Root { reader, dir, folders, .. } in self.roots.iter_mut().filter(|r| r.on) {
            let Look::Changed(mut found) = folders.look_for(*reader, dir) else { continue };
            self.sessions.retain(|p, s| s.reader != *reader || found.remove(p).is_some());
            self.old.retain(|p, (_, s)| s.reader != *reader || found.remove(p).is_some());
            self.new.retain(|_, (r, _)| r != reader);
            self.new.extend(found.into_iter().map(|(p, sub)| (p, (*reader, sub))));
        }
        let followed = |stamp: (f64, u64)| now - stamp.0 <= WEEK;
        let stat = |path: &Path| std::fs::metadata(path).ok().map(|m| ((mtime_secs(&m), m.len()), m));
        let mut unread = Vec::new();
        let mut aged = Vec::new();
        for (path, s) in &mut self.sessions {
            let Some((stamp, meta)) = stat(path) else { continue };
            match s.unread(&meta) {
                Some(READ_AT_ONCE..) => {
                    unread.push(Unread { session: s.clone(), followed: followed(stamp), stamp });
                    continue;
                }
                Some(_) => _ = s.poll(),
                None => {}
            }
            if !followed(stamp) {
                aged.push((path.clone(), stamp));
            }
        }
        for (path, stamp) in aged {
            if let Some(session) = self.sessions.remove(&path) {
                self.keep_old(stamp, session);
            }
        }
        for (path, (seen, s)) in &self.old {
            let Some((stamp, _)) = stat(path) else { continue };
            if followed(stamp) || *seen != stamp {
                unread.push(Unread { session: s.afresh(), followed: followed(stamp), stamp });
            }
        }
        for (path, (reader, sub)) in &self.new {
            let Some((stamp, _)) = stat(path) else { continue };
            let session = if *sub { Session::subagent(path.clone()) } else { Session::of(*reader, path.clone()) };
            unread.push(Unread { session, followed: followed(stamp), stamp });
        }
        unread.sort_by(|a, b| b.stamp.0.total_cmp(&a.stamp.0));
        unread
    }

    /// Usage that old is never shown again.
    fn keep_old(&mut self, stamp: (f64, u64), mut session: Session) {
        session.usage = HashMap::new();
        self.old.insert(session.path.clone(), (stamp, session));
    }

    pub fn add(&mut self, ReadDone(done): ReadDone) {
        if self.roots.iter().any(|r| r.reader == done.session.reader && !r.on) {
            return; // switched off while it was read
        }
        self.new.remove(&done.session.path);
        if done.followed {
            self.old.remove(&done.session.path);
            self.sessions.insert(done.session.path.clone(), done.session);
        } else {
            self.sessions.remove(&done.session.path);
            self.keep_old(done.stamp, done.session);
        }
    }

    /// `scan`, `read` and `add` in one go.
    pub fn poll(&mut self, now: f64) {
        for u in self.scan(now) {
            self.add(u.read());
        }
    }

    /// What lists the running processes, for [`list_dirs`].
    pub fn open_dirs(&self) -> Option<OpenDirs> {
        self.open_dirs.clone()
    }

    /// `sessions` with their phase as of `now`, newest first.
    fn shown<'a>(&'a self, sessions: impl Iterator<Item = &'a Session>, now: f64, dirs: Option<&[OpenDir]>) -> Vec<Shown<'a>> {
        let said: HashMap<&str, &OpenSession> =
            dirs.iter().copied().flatten().filter_map(|d| d.session.as_ref()).map(|o| (o.id.as_str(), o)).collect();
        let mut subs: HashMap<&Path, Vec<(&Session, u32)>> = HashMap::new();
        for s in self.sessions.values().filter(|s| s.sub && s.runs(now, dirs.is_some())) {
            if let Some((top, depth)) = self.top_of(s) {
                subs.entry(&top.path).or_default().push((s, depth));
            }
        }
        // one process for sessions in any folder: it cannot be told which of them it still has open
        let serves = |r: Reader| dirs.into_iter().flatten().any(|d| d.agent == r && d.dir.is_empty());
        let show = sessions.filter(|s| !s.sub).map(|session| {
            let own = session.last_ts;
            let helpers = subs.get(session.path.as_path()).cloned().unwrap_or_default();
            let last_ts = helpers.iter().fold(own, |t, (s, _)| t.max(s.last_ts));
            // the agent's own word counts unless the transcript has a newer one
            let word = said.get(session.id.as_str()).filter(|o| o.changed >= own);
            let busy = said.get(session.id.as_str()).and_then(|o| o.busy);
            match (session.phase, word.and_then(|o| o.busy), word) {
                (Phase::Working, Some(false), _) => return Shown { session, last_ts, phase: Phase::Waiting, helpers },
                (Phase::Waiting, Some(true), Some(o)) => return Shown { session, last_ts: last_ts.max(o.changed), phase: Phase::Working, helpers },
                (Phase::Working, ..) => {}
                (phase, ..) => return Shown { session, last_ts, phase, helpers },
            }
            // A silent tool can be a long build. Only a process list can tell it from a closed window.
            let limit = match busy {
                Some(true) => f64::INFINITY,
                _ if dirs.is_some() && session.runs_tool() => LONG_TOOL_S,
                _ if session.reader != Reader::Claude && serves(session.reader) => LONG_TOOL_S,
                _ => STALE_WORKING_S,
            };
            // no output for that long: probably interrupted/closed
            Shown { session, last_ts, phase: if now - last_ts > limit { Phase::Idle } else { Phase::Working }, helpers }
        });
        let mut out: Vec<Shown> = show.collect();
        out.sort_by(|a, b| b.last_ts.total_cmp(&a.last_ts));
        if let Some(dirs) = &dirs {
            for reader in Reader::ALL.into_iter().filter(|r| !serves(*r)) {
                let unknown = out.iter_mut().filter(|s| s.session.reader == reader && !said.contains_key(s.session.id.as_str()));
                Self::mark_left(reader, dirs, unknown, now);
            }
        }
        out
    }

    /// Sessions of `reader` that look busy but have no such agent open in their folder any more become idle. With one open
    /// in a folder, only the newest busy session there counts as open. `shown` is newest first and leaves out the
    /// sessions an agent says it has open.
    fn mark_left<'s, 'a: 's>(reader: Reader, dirs: &[OpenDir], shown: impl Iterator<Item = &'s mut Shown<'a>>, now: f64) {
        let mut room: HashMap<String, Vec<f64>> = HashMap::new();
        for d in dirs.iter().filter(|d| d.agent == reader && d.session.is_none()) {
            room.entry(folder(&d.dir)).or_default().push(d.since);
        }
        for starts in room.values_mut() {
            starts.sort_by(f64::total_cmp);
        }
        for s in shown.filter(|s| s.phase != Phase::Idle && s.current(now)) {
            // a session can move into a subfolder of where its agent was started
            let k = folder(s.session.cwd.as_deref().unwrap_or(""));
            let anywhere = k.is_empty() && reader != Reader::Claude; // Antigravity does not write its folder down
            // work goes on only in an agent that was already open at the session's last row
            let fits = |since: f64| s.phase != Phase::Working || since <= s.last_ts;
            let best = room
                .iter_mut()
                .filter(|(d, starts)| (anywhere || k == **d || k.starts_with(&format!("{d}\\"))) && starts.iter().any(|t| fits(*t)))
                .max_by_key(|(d, _)| d.len());
            match best {
                Some((_, starts)) => {
                    if let Some(i) = starts.iter().rposition(|t| fits(*t)) {
                        starts.remove(i);
                    }
                }
                None => s.phase = Phase::Idle,
            }
        }
    }

    pub fn history(&self, now: f64) -> Vec<HistoryRow> {
        self.history_with(now, list_dirs(self.open_dirs()).as_deref())
    }

    /// `history` with the running processes already listed.
    pub fn history_with(&self, now: f64, dirs: Option<&[OpenDir]>) -> Vec<HistoryRow> {
        let row = |s: &Shown| HistoryRow {
            last_ts: s.last_ts,
            phase: s.phase,
            live: s.phase != Phase::Idle && s.current(now),
            ..s.session.summary(now)
        };
        self.shown(self.transcripts(), now, dirs).iter().map(row).collect()
    }

    /// Usage rows of the followed sessions, each message counted once.
    pub fn usage_rows(&self, reader: Reader) -> impl Iterator<Item = &UsageRow> {
        let mut seen = HashSet::new();
        self.sessions.values().filter(move |s| s.reader == reader).flat_map(|s| &s.usage).filter(move |(mid, _)| seen.insert(mid.as_str())).map(|(_, u)| u)
    }

    /// Claude Code's.
    pub fn usage(&self, now: f64) -> Usage {
        self.usage_of(Reader::Claude, now)
    }

    pub fn usage_of(&self, reader: Reader, now: f64) -> Usage {
        let mut out = [[0u64; 4]; 2];
        for u in self.usage_rows(reader) {
            let age = now - u.ts;
            for (i, win) in [FIVE_H, WEEK].into_iter().enumerate() {
                if age <= win {
                    let b = &mut out[i];
                    b[0] += u.input;
                    b[1] += u.output;
                    b[2] += u.cache_write;
                    b[3] += u.cache_read;
                }
            }
        }
        let w = |v: [u64; 4]| UsageWindow {
            input: v[0],
            output: v[1],
            cache_write: v[2],
            cache_read: v[3],
            weighted: weighted(v),
        };
        Usage { five_hour: w(out[0]), week: w(out[1]) }
    }

    pub fn snapshot(&self, now: f64) -> TrackerSnap {
        self.snapshot_with(now, list_dirs(self.open_dirs()).as_deref())
    }

    /// `snapshot` with the running processes already listed.
    pub fn snapshot_with(&self, now: f64, dirs: Option<&[OpenDir]>) -> TrackerSnap {
        let agents = |s: &Shown| match s.session.reader {
            Reader::Claude => self.claude_helpers(s.session, &s.helpers),
            _ => s.helpers.iter().map(|(h, depth)| h.as_helper(*depth)).collect(),
        };
        let snap = |s: &Shown| SessionSnap { last_ts: s.last_ts, phase: s.phase, agents: agents(s), ..s.session.snapshot(now) };
        let sessions = self.shown(self.sessions.values(), now, dirs).iter().filter(|s| s.current(now)).map(snap).collect();
        let others = self.roots.iter().filter(|r| r.on && r.reader != Reader::Claude);
        let usage_by_agent = others.map(|r| (r.reader.id(), self.usage_of(r.reader, now))).filter(|(_, u)| u.week.weighted > 0.0).collect();
        TrackerSnap { now, sessions, usage: self.usage(now), usage_by_agent }
    }

    /// Session id -> folder it ran in, for launching.
    pub fn session_folders(&self) -> HashMap<String, String> {
        self.all_sessions().into_iter().filter_map(|s| Some((s.id.clone(), s.cwd.clone()?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sets a folder's own time, which Windows allows only through a handle opened for folders.
    fn set_time(dir: &Path, t: SystemTime) {
        let mut open = std::fs::OpenOptions::new();
        #[cfg(unix)]
        open.read(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(open.write(true), 0x0200_0000);
        open.open(dir).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn folders_are_listed_again_only_when_they_changed() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("p/a/subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let add = |name: &str, t: SystemTime| {
            std::fs::write(sub.join(name), "").unwrap();
            set_time(&sub, t);
        };
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        let mut f = Folders::default();
        add("1.jsonl", hour_ago);
        assert_eq!(f.look(dir.path()), Look::Changed(BTreeMap::from([(sub.join("1.jsonl"), true)])));
        assert_eq!(f.look(dir.path()), Look::Same);
        add("2.jsonl", hour_ago);
        assert_eq!(f.look(dir.path()), Look::Same, "its time did not move, so it was not listed");
        let now = SystemTime::now();
        add("3.jsonl", now);
        assert!(matches!(f.look(dir.path()), Look::Changed(found) if found.len() == 3));
        add("4.jsonl", now);
        assert!(matches!(f.look(dir.path()), Look::Changed(found) if found.len() == 4), "a drive's clock can stand still");
        std::fs::remove_dir_all(dir.path().join("p")).unwrap();
        assert_eq!(f.look(dir.path()), Look::Changed(BTreeMap::new()));
        std::fs::remove_dir(dir.path()).unwrap();
        assert_eq!(f.look(dir.path()), Look::Gone);
    }
}
