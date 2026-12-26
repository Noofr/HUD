//! The brain's data: every file in each project, with how often Claude read or changed it, plus the latest reads and
//! edits. Projects are the folders inside the user's projects folders, and no others: an agent may be started anywhere,
//! also in System32. Walks are capped and cached for a minute.
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{json, Value};

use crate::features::brain::fswatch::{classify, tracked, FsLog};
use crate::tracker::{FileStat, Session, Touch, TouchKind};

/// The slice of a `Session` the Brain graph needs, owned so it can outlive the tracker lock.
#[derive(Debug, Clone, Default)]
pub struct GraphSession {
    pub cwd: Option<String>,
    pub last_ts: f64,
    pub files: HashMap<String, FileStat>,
    pub touches: Vec<Touch>,
}

impl From<&Session> for GraphSession {
    fn from(s: &Session) -> Self {
        GraphSession {
            cwd: s.cwd.clone(),
            last_ts: s.last_ts,
            files: s.files.clone(),
            touches: s.touches.clone(),
        }
    }
}

pub const IGNORE_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".venv",
    "venv",
    "env",
    ".tox",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".cache",
    ".idea",
    ".vscode",
    "target",
    "bin",
    "obj",
    ".gradle",
    "Pods",
    "DerivedData",
    ".terraform",
    "vendor",
    "site-packages",
    ".claude",
];
pub const IGNORE_EXT: &[&str] = &[
    ".pyc", ".pyo", ".dll", ".exe", ".so", ".dylib", ".class", ".o", ".obj", ".lock", ".log",
    ".tmp",
];
pub const MAX_FILE: u64 = 50 * 1024 * 1024;
pub const FILE_CAP: usize = 4000;
pub const LISTED_CAP: usize = 40;
pub const ACTIVE_S: f64 = 1800.0;
pub const CACHE_S: f64 = 60.0;
/// After a file system change, a project's walk is redone at most this often.
pub const RESCAN_S: f64 = 1.0;
/// How long a touched file is taken to belong where it was found.
const OWNERS_S: f64 = 600.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
}

/// Python `Path.resolve()` (non-strict): canonicalise the deepest existing ancestor, append the rest.
fn resolve(path: &Path) -> PathBuf {
    if let Ok(p) = dunce::canonicalize(path) {
        return p;
    }
    let mut rest = Vec::new();
    let mut cur = path;
    while let (Some(name), Some(parent)) = (cur.file_name(), cur.parent()) {
        rest.push(name.to_owned());
        if let Ok(mut base) = dunce::canonicalize(parent) {
            base.extend(rest.iter().rev());
            return base;
        }
        cur = parent;
    }
    path.to_path_buf()
}

fn key(path: &Path) -> String {
    resolve(path).to_string_lossy().to_lowercase()
}

fn inside(k: &str, root_key: &str) -> bool {
    k.strip_prefix(root_key)
        .is_some_and(|r| r.starts_with(MAIN_SEPARATOR))
}

/// Folders that are not a project: a drive, a home folder and those it lies in, the desktop app's scratch folders.
pub fn unsuitable_root(root: &Path, home: &Path) -> bool {
    let r = resolve(root);
    let h = resolve(home);
    let Some(parent) = r.parent() else {
        return true;
    };
    if h.starts_with(&r) || h.parent().is_some_and(|hp| hp == parent) {
        return true;
    }
    let parts: Vec<String> = r
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let has = |n: &str| parts.iter().any(|p| p == n);
    has("scratch-workspaces") || (has("appdata") && has("roaming"))
}

/// Files counted toward a project's totals before the walk gives up; the walk runs inside the /api/graph request.
pub const TOTAL_CAP: u64 = 20_000;
/// Most one file adds to a project's weight, so one huge blob cannot outweigh the code.
pub const WEIGHT_CAP: u64 = 256 * 1024;

/// One folder walk: the first `cap` files to draw, plus totals over every file (past the cap and over
/// `MAX_FILE` too), so the Brain knows how heavy a project really is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scan {
    pub files: Vec<FileEntry>,
    /// Real total bytes, for the cards.
    pub bytes: u64,
    pub count: u64,
    /// Bytes with each file capped at `WEIGHT_CAP`, for node size.
    pub weight: u64,
    /// The walk stopped at `TOTAL_CAP`, so the totals are a lower bound.
    pub truncated: bool,
}

/// Lower-case "/" path of `dir` relative to `root` ("" for root itself).
fn rel_key(root: &Path, dir: &Path) -> String {
    let rel = dir.strip_prefix(root).unwrap_or(dir);
    let parts: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    parts.join("/")
}

/// Returns true once the totals cap is hit, which stops the whole walk. `skip` holds lower-case "/" paths,
/// relative to root, of folders that are projects of their own; they are left out so no byte counts twice.
fn walk(root: &Path, dir: &Path, cap: usize, skip: &[String], out: &mut Scan) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        let is_dir = ft.is_dir()
            || (ft.is_symlink() && std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()));
        if is_dir {
            // os.walk lists symlinked dirs but does not descend into them
            if !ft.is_symlink() && !IGNORE_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                dirs.push(name);
            }
        } else {
            files.push(name);
        }
    }
    dirs.sort();
    files.sort();
    for name in files {
        let ext = Path::new(&name)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
        if ext.is_some_and(|e| IGNORE_EXT.contains(&e.as_str())) {
            continue;
        }
        let full = dir.join(&name);
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        };
        out.bytes += meta.len();
        out.weight += meta.len().min(WEIGHT_CAP);
        out.count += 1;
        if out.count >= TOTAL_CAP {
            out.truncated = true;
            return true;
        }
        if meta.len() > MAX_FILE || out.files.len() >= cap {
            continue;
        }
        let rel = full.strip_prefix(root).unwrap_or(&full);
        let rel: Vec<_> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        out.files.push(FileEntry {
            path: rel.join("/"),
            size: meta.len(),
        });
    }
    dirs.into_iter()
        .map(|d| dir.join(d))
        .filter(|d| skip.is_empty() || !skip.contains(&rel_key(root, d)))
        .any(|d| walk(root, &d, cap, skip, out))
}

/// Walks root, skipping build output and tool folders and the `skip` folders (see `walk`): the first `cap`
/// files to draw (relative path with "/", size) plus the project's totals.
pub fn measure_project(root: &Path, cap: usize, skip: &[String]) -> Scan {
    let mut out = Scan::default();
    walk(root, root, cap, skip, &mut out);
    out
}

/// Every folder inside the projects folders (a leading `~` is expanded), sorted per folder, at most `LISTED_CAP`.
/// The shared `status` folder (status files, see `status.rs`) is not a project.
pub fn list_projects(folders: &[PathBuf], home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in folders {
        let Ok(rd) = std::fs::read_dir(expand_tilde(folder.clone(), home)) else {
            continue;
        };
        let mut kids: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(n, _)| {
                !n.starts_with('.') && !IGNORE_DIRS.contains(&n.as_str()) && n != STATUS_DIR
            })
            .filter(|(_, p)| STATUS_OVERRIDE.get() != Some(p))
            .collect();
        kids.sort_by_key(|(n, _)| n.to_lowercase());
        out.extend(kids.into_iter().map(|(_, p)| p));
    }
    out.truncate(LISTED_CAP);
    out
}

/// Name of the shared folder of status files inside one of the projects folders.
pub const STATUS_DIR: &str = "status";

/// `brain.status_dir`, set once at startup.
static STATUS_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Use `dir` (a leading `~` is expanded) for status files; an empty value keeps the default.
pub fn set_status_dir(dir: &str, home: &Path) {
    if let Some(d) = configured_status_dir(dir, home) {
        let _ = STATUS_OVERRIDE.set(d);
    }
}

fn configured_status_dir(dir: &str, home: &Path) -> Option<PathBuf> {
    (!dir.trim().is_empty()).then(|| expand_tilde(PathBuf::from(dir.trim()), home))
}

/// `brain.status_dir` when set, else the first `status` there is in a projects folder. While there is none, it belongs in
/// the first projects folder that exists. `None` with neither.
pub fn status_dir(folders: &[PathBuf], home: &Path) -> Option<PathBuf> {
    STATUS_OVERRIDE.get().cloned().or_else(|| {
        let dirs: Vec<PathBuf> = folders.iter().map(|f| expand_tilde(f.clone(), home).join(STATUS_DIR)).collect();
        let first = |there: fn(&Path) -> bool| dirs.iter().find(|d| there(d));
        first(Path::is_dir).or_else(|| first(|d| d.parent().is_some_and(Path::is_dir))).or(dirs.first()).cloned()
    })
}

struct Proj {
    root: PathBuf,
    last: f64,
    counts: HashMap<String, (u64, u64)>,
    touches: Vec<(String, &'static str, f64)>,
}

impl Proj {
    fn new(root: PathBuf) -> Proj {
        Proj {
            root,
            last: 0.0,
            counts: HashMap::new(),
            touches: Vec::new(),
        }
    }
}

/// Where touched files belong, by their path as written: (project key, path inside it). Looking each one up on disk
/// for every answer is by far the largest cost. Good only as long as the projects are the same.
#[derive(Default)]
struct Owners {
    /// Project keys, deepest first, so a file goes to the folder that really holds it.
    projects: Vec<String>,
    since: f64,
    found: HashMap<String, Option<(String, String)>>,
}

impl Owners {
    fn update<'a>(&mut self, projects: impl Iterator<Item = &'a String>, now: f64) {
        let mut projects: Vec<String> = projects.cloned().collect();
        projects.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        if projects != self.projects || !(0.0..OWNERS_S).contains(&(now - self.since)) {
            *self = Owners { projects, since: now, found: HashMap::new() };
        }
    }

    /// The path inside the project is with "/", case kept.
    fn of(&mut self, path: &str) -> Option<(String, String)> {
        if let Some(known) = self.found.get(path) {
            return known.clone();
        }
        let resolved = resolve(Path::new(path));
        let k = resolved.to_string_lossy().to_lowercase();
        let owner = self.projects.iter().find(|r| inside(&k, r)).map(|r| {
            let full = resolved.to_string_lossy();
            let rel: String = full.chars().skip(r.chars().count() + 1).collect();
            (r.clone(), rel.replace(MAIN_SEPARATOR, "/"))
        });
        self.found.insert(path.to_owned(), owner.clone());
        owner
    }
}

/// What the pages were sent last: part -> (the version it last changed in, its hash).
struct Sent {
    /// Tells this run's versions from another one's.
    run: String,
    version: u64,
    parts: HashMap<String, (u64, u64)>,
}

impl Sent {
    fn new() -> Sent {
        Sent { run: uuid::Uuid::new_v4().simple().to_string(), version: 0, parts: HashMap::new() }
    }

    /// The version a page says it has; 0 when that is not one of ours.
    fn parse(&self, have: &str) -> u64 {
        have.strip_prefix(&self.run).and_then(|n| n.strip_prefix('-')?.parse().ok()).unwrap_or(0)
    }

    /// The version in which `part` became what it is now, which is `next` if that is news.
    fn since(&mut self, part: &str, now: &Value, next: u64) -> u64 {
        let mut h = DefaultHasher::new();
        now.to_string().hash(&mut h);
        let hash = h.finish();
        match self.parts.get(part) {
            Some((at, old)) if *old == hash => *at,
            _ => {
                self.version = next;
                self.parts.insert(part.to_owned(), (next, hash));
                next
            }
        }
    }
}

pub struct Graph {
    folders: Vec<PathBuf>,
    home: PathBuf,
    /// Names of the projects that the user has hidden in the Projects list.
    hidden: HashSet<String>,
    /// root -> (stamp, skipped folders, walk)
    walks: HashMap<String, (f64, Vec<String>, Scan)>,
    /// Walks (keyed like `walks`) a file system change has made stale.
    pending: HashSet<String>,
    owners: Owners,
    sent: Sent,
    fs: Arc<Mutex<FsLog>>,
    watcher: Option<notify::RecommendedWatcher>,
}

impl Graph {
    /// `folders`: projects folders (a leading `~` is expanded); every folder inside one is a project.
    pub fn new(folders: Vec<PathBuf>) -> Graph {
        Graph::with_home(folders, crate::machine::real_home())
    }

    pub fn with_home(folders: Vec<PathBuf>, home: PathBuf) -> Graph {
        let folders = folders
            .into_iter()
            .map(|f| expand_tilde(f, &home))
            .collect();
        Graph {
            folders,
            home,
            hidden: HashSet::new(),
            walks: HashMap::new(),
            pending: HashSet::new(),
            owners: Owners::default(),
            sent: Sent::new(),
            fs: Arc::new(Mutex::new(FsLog::default())),
            watcher: None,
        }
    }

    /// The file system changes the graph knows about (the watcher writes here; tests can too).
    pub fn fs_log(&self) -> Arc<Mutex<FsLog>> {
        self.fs.clone()
    }

    /// Watch every projects folder that exists, so files created, changed or deleted show within a second or two.
    pub fn watch(&mut self) -> notify::Result<()> {
        use notify::Watcher;
        let log = self.fs.clone();
        // the Mac names what changed by its real path, whatever link leads to the folder
        let real = |f: &PathBuf| dunce::canonicalize(f).unwrap_or_else(|_| f.clone());
        let folders: Vec<(PathBuf, PathBuf)> = self.folders.iter().map(|f| (f.clone(), real(f))).collect();
        let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
            for (path, kind) in classify(&ev.kind, &ev.paths) {
                let shown = |(f, real): &(PathBuf, PathBuf)| Some(f.join(path.strip_prefix(f).or_else(|_| path.strip_prefix(real)).ok()?)).filter(|p| tracked(p, f));
                if let Some(path) = folders.iter().find_map(shown) {
                    log.record(path, kind, ts);
                }
            }
        })?;
        // one folder that cannot be watched leaves the others
        let mut failed = None;
        for f in self.folders.iter().filter(|f| f.is_dir()) {
            if let Err(e) = w.watch(f, notify::RecursiveMode::Recursive) {
                failed.get_or_insert(e);
            }
        }
        self.watcher = Some(w);
        failed.map_or(Ok(()), Err)
    }

    /// No duplicate walks from several open pages: the server keeps the Graph behind a Mutex.
    fn files(&mut self, root: &Path, skip: Vec<String>, now: f64) -> &Scan {
        let k = root.to_string_lossy().into_owned();
        let stale = self.walks.get(&k).is_none_or(|(t, sk, _)| {
            (now - t).abs() > CACHE_S || *sk != skip || (self.pending.contains(&k) && now - t >= RESCAN_S)
        });
        if stale {
            self.pending.remove(&k);
            let started = std::time::Instant::now();
            let scan = measure_project(root, FILE_CAP, &skip);
            // stamped when the walk ends, so a slow walk is not stale on arrival
            let stamp = now + started.elapsed().as_secs_f64();
            self.walks.insert(k.clone(), (stamp, skip, scan));
        }
        &self.walks[&k].2
    }

    /// Leaves out what is hidden in the Projects list. `entries` is `ui.hidden`: `p:<computer>|<project>`, where the
    /// computer does not count (`isHidden` in `ui/projects.js` says the same).
    pub fn hide(&mut self, entries: &[String]) {
        self.hidden = entries.iter().filter_map(|e| Some(e.strip_prefix("p:")?.split_once('|')?.1.to_owned())).collect();
    }

    fn listed(&self) -> Vec<PathBuf> {
        list_projects(&self.folders, &self.home)
    }

    /// `snapshot` for a page that has version `have` ("" for none): the projects that did not change since are only
    /// `{root, same: true}`, and the touches are left out when there are no new ones.
    pub fn changes(&mut self, sessions: &[GraphSession], now: f64, have: &str) -> Value {
        let mut v = self.snapshot(sessions, now);
        let (have, next) = (self.sent.parse(have), self.sent.version + 1);
        // a project that is gone is dropped by the pages too, so it is news when it comes back
        let there = |part: &str| part.is_empty() || v["projects"].as_array().is_some_and(|ps| ps.iter().any(|p| p["root"] == part));
        self.sent.parts.retain(|part, _| there(part));
        for p in v["projects"].as_array_mut().into_iter().flatten() {
            let root = p["root"].as_str().unwrap_or_default().to_owned();
            if self.sent.since(&root, p, next) <= have {
                *p = json!({"root": root, "same": true});
            }
        }
        if self.sent.since("", &v["touches"], next) <= have {
            v["touches"] = json!([]);
        }
        v["version"] = json!(format!("{}-{}", self.sent.run, self.sent.version));
        v
    }

    pub fn snapshot(&mut self, sessions: &[GraphSession], now: f64) -> Value {
        let (dirty, fs_touches): (_, Vec<_>) = {
            let mut log = self.fs.lock().unwrap_or_else(|e| e.into_inner());
            (log.take_dirty(), log.touches().cloned().collect())
        };
        match dirty {
            None => self.pending.extend(self.walks.keys().cloned()),
            Some(d) if d.is_empty() => {}
            Some(dirty) => {
                let walks: Vec<(&String, String)> = self.walks.keys().map(|w| (w, key(Path::new(w)))).collect();
                for d in dirty.iter().map(|d| key(d)) {
                    let hit = walks.iter().filter(|(_, wk)| d == *wk || inside(&d, wk));
                    self.pending.extend(hit.map(|(w, _)| (*w).clone()));
                }
            }
        }
        let mut cwds: HashMap<&str, String> = HashMap::new(); // most sessions share a few folders
        for cwd in sessions.iter().filter_map(|s| s.cwd.as_deref()) {
            cwds.entry(cwd).or_insert_with(|| key(Path::new(cwd)));
        }
        let mut roots: IndexMap<String, Proj> = IndexMap::new();
        for r in self.listed() {
            roots.insert(key(&r), Proj::new(r));
        }
        self.owners.update(roots.keys(), now);
        let mut owner = |path: &str| self.owners.of(path);

        for s in sessions {
            for (path, f) in &s.files {
                if let Some((r, rel)) = owner(path) {
                    let p = roots.get_mut(&r).unwrap();
                    let c = p.counts.entry(rel.to_lowercase()).or_default();
                    c.0 += f.reads;
                    c.1 += f.writes;
                    p.last = p.last.max(f.last);
                }
            }
            if let Some(cwd) = s.cwd.as_deref().filter(|c| !c.is_empty()) {
                if let Some(p) = roots.get_mut(&cwds[cwd]) {
                    p.last = p.last.max(s.last_ts);
                }
            }
            for t in &s.touches {
                if let Some((r, rel)) = owner(&t.path) {
                    let p = roots.get_mut(&r).unwrap();
                    let kind = if t.kind == TouchKind::Read {
                        "read"
                    } else {
                        "write"
                    };
                    p.touches.push((rel, kind, t.ts));
                    p.last = p.last.max(t.ts);
                }
            }
        }

        // the file system's own changes (any app, not only Claude): they do not make a project "active"
        for t in &fs_touches {
            if let Some((r, rel)) = owner(&t.path.to_string_lossy()) {
                roots
                    .get_mut(&r)
                    .unwrap()
                    .touches
                    .push((rel, t.kind.as_str(), t.ts));
            }
        }

        let all_keys: Vec<String> = roots.keys().cloned().collect();
        let mut ordered: Vec<Proj> = roots.into_values().collect();
        ordered.sort_by(|a, b| {
            b.last.partial_cmp(&a.last).unwrap_or(Ordering::Equal)
                .then(
                    name_of(&a.root)
                        .to_lowercase()
                        .cmp(&name_of(&b.root).to_lowercase()),
                )
        });
        let (mut projects, mut touches) = (Vec::new(), Vec::new());
        for Proj {
            root,
            last,
            counts,
            touches: ptouches,
            ..
        } in ordered
        {
            if !root.is_dir() || self.hidden.contains(&name_of(&root)) {
                continue;
            }
            let rk = key(&root); // projects nested inside this one keep their own bytes
            let mut skip: Vec<String> = all_keys
                .iter()
                .filter(|k| inside(k, &rk))
                .map(|k| k[rk.len() + 1..].replace(MAIN_SEPARATOR, "/"))
                .collect();
            skip.sort();
            let scan = self.files(&root, skip, now);
            let (bytes, count, weight, truncated) =
                (scan.bytes, scan.count, scan.weight, scan.truncated);
            let files: Vec<Value> = scan
                .files
                .iter()
                .map(|f| {
                    let (r, w) = counts
                        .get(&f.path.to_lowercase())
                        .copied()
                        .unwrap_or((0, 0));
                    json!({"path": f.path, "size": f.size, "r": r, "w": w})
                })
                .collect();
            let root_s = root.to_string_lossy().into_owned();
            projects.push(json!({"name": name_of(&root), "root": root_s, "files": files, "bytes": bytes, "file_count": count, "weight": weight, "truncated": truncated, "active": now - last <= ACTIVE_S}));
            for (rel, kind, ts) in ptouches {
                touches.push(json!({"project": root_s, "path": rel, "kind": kind, "ts": ts}));
            }
        }
        touches.sort_by(|a, b| {
            a["ts"]
                .as_f64()
                .partial_cmp(&b["ts"].as_f64())
                .unwrap_or(Ordering::Equal)
        });
        let from = touches.len().saturating_sub(100);
        json!({"now": now, "projects": projects, "touches": touches.split_off(from)})
    }
}

fn name_of(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(crate) fn expand_tilde(p: PathBuf, home: &Path) -> PathBuf {
    match p.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => p,
    }
}

#[cfg(test)]
mod status_dir_tests {
    use super::*;

    #[test]
    fn configured_status_dir_expands_tilde_and_ignores_empty() {
        let home = Path::new("/Users/alex");
        assert_eq!(configured_status_dir("~/notes", home), Some(home.join("notes")));
        assert_eq!(configured_status_dir("/srv/status", home), Some("/srv/status".into()));
        assert_eq!(configured_status_dir("  ", home), None);
    }
}
