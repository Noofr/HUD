//! Live Brain: what changed in the projects folders. A `notify` watcher (FSEvents on the Mac,
//! ReadDirectoryChangesW on Windows) records each create, change and delete of a tracked file, so the Brain can grow,
//! pulse and wither without waiting for the minute-long walk cache.
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use notify::event::{EventKind, ModifyKind};

use crate::features::brain::graph::{IGNORE_DIRS, IGNORE_EXT};

/// Events kept for the Brain's polls (it asks every 2.5 s and only looks at what is new).
const LOG_CAP: usize = 300;
/// The same change to the same file within this long is one event (an editor's save writes several times).
const SAME_S: f64 = 1.0;
/// Changed paths kept while no page asks for the Brain; with more than that, every project is walked again.
const DIRTY_CAP: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsKind {
    Create,
    Change,
    Delete,
}

impl FsKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FsKind::Create => "create",
            FsKind::Change => "change",
            FsKind::Delete => "delete",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FsTouch {
    pub path: PathBuf,
    pub kind: FsKind,
    pub ts: f64,
}

/// The recent changes, plus the paths whose project needs a fresh walk.
#[derive(Debug, Default)]
pub struct FsLog {
    touches: VecDeque<FsTouch>,
    dirty: HashSet<PathBuf>,
    /// There were more changed paths than are kept.
    dropped: bool,
}

impl FsLog {
    pub fn record(&mut self, path: PathBuf, kind: FsKind, ts: f64) {
        if self.dirty.len() < DIRTY_CAP || self.dirty.contains(&path) {
            self.dirty.insert(path.clone());
        } else {
            self.dropped = true;
        }
        if let Some(t) = self
            .touches
            .iter_mut()
            .rev()
            .take(20)
            .find(|t| t.path == path && t.kind == kind && ts - t.ts < SAME_S)
        {
            t.ts = ts;
            return;
        }
        self.touches.push_back(FsTouch { path, kind, ts });
        while self.touches.len() > LOG_CAP {
            self.touches.pop_front();
        }
    }

    pub fn touches(&self) -> impl Iterator<Item = &FsTouch> {
        self.touches.iter()
    }

    /// The changed paths since the last call; `None` when some are missing.
    pub fn take_dirty(&mut self) -> Option<HashSet<PathBuf>> {
        let dirty = std::mem::take(&mut self.dirty);
        (!std::mem::take(&mut self.dropped)).then_some(dirty)
    }
}

/// Whether a path inside a watched folder is one the Brain shows: the walk's own rules (no tool or hidden folders,
/// no build-output extensions).
pub fn tracked(path: &Path, watched: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(watched) else {
        return false;
    };
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let Some((last, dirs)) = parts.split_last() else {
        return false;
    };
    if dirs
        .iter()
        .any(|d| d.starts_with('.') || IGNORE_DIRS.contains(&d.as_str()))
    {
        return false;
    }
    let ext = Path::new(last)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
    !ext.is_some_and(|e| IGNORE_EXT.contains(&e.as_str()))
}

/// What one watcher event means for each of its paths. Renames and merged events are settled by whether the path
/// exists now; folders count only as changes (their files get their own events).
pub fn classify(kind: &EventKind, paths: &[PathBuf]) -> Vec<(PathBuf, FsKind)> {
    paths
        .iter()
        .filter_map(|p| {
            let meta = std::fs::metadata(p).ok();
            let k = match (kind, &meta) {
                (EventKind::Access(_), _) => return None,
                (_, None) => FsKind::Delete,
                (_, Some(m)) if m.is_dir() => FsKind::Change,
                (EventKind::Create(_), _) | (EventKind::Modify(ModifyKind::Name(_)), _) => {
                    FsKind::Create
                }
                _ => FsKind::Change,
            };
            Some((p.clone(), k))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_nobody_asks_about_do_not_pile_up() {
        let mut log = FsLog::default();
        for i in 0..5000 {
            log.record(format!("/p/{i}").into(), FsKind::Create, i as f64);
        }
        assert_eq!((log.dirty.len(), log.touches.len()), (DIRTY_CAP, LOG_CAP));
        assert_eq!(log.take_dirty(), None);
        for i in 0..=DIRTY_CAP {
            log.record(format!("/p/{}", i % DIRTY_CAP).into(), FsKind::Change, 1e4 + i as f64);
        }
        assert_eq!(log.take_dirty().map(|d| d.len()), Some(DIRTY_CAP), "the same path again drops nothing");
        log.record("/p/a".into(), FsKind::Change, 1e5);
        assert_eq!(log.take_dirty(), Some(HashSet::from(["/p/a".into()])));
    }
}
