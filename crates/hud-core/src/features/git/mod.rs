//! The git state of each project.
use super::Keep::{self, Only, Whole};
use super::{projects, whole, Ask, Feature, Form, Reply, Topic};
use crate::api::{blocking, AppState};
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const GIT_ROOTS_MAX: usize = 40;
const GIT_TIMEOUT: Duration = Duration::from_secs(2);
const GIT_CACHE: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
struct Status {
    branch: String,
    dirty: u64,
    ahead: u64,
    behind: u64,
}

/// Parses `git status --porcelain=v2 --branch`. No upstream means nothing ahead or behind.
fn parse_status(text: &str) -> Status {
    let mut out = Status { branch: String::new(), dirty: 0, ahead: 0, behind: 0 };
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            out.branch = head.to_owned();
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            let mut n = ab.split_whitespace().map(|x| x.trim_start_matches(['+', '-']).parse().unwrap_or(0));
            out.ahead = n.next().unwrap_or(0);
            out.behind = n.next().unwrap_or(0);
        } else if ["1 ", "2 ", "u ", "? "].iter().any(|p| line.starts_with(p)) {
            out.dirty += 1;
        }
    }
    out
}

/// Stdout of one git command; `None` when it fails or takes too long.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    // fsmonitor off: a repo's config must not make us run its program. No locks: never block the user's git.
    cmd.args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    crate::procs::output_within(cmd, GIT_TIMEOUT)
}

fn project_status(root: &Path) -> Option<Value> {
    let s = parse_status(&git(root, &["status", "--porcelain=v2", "--branch"])?);
    let log = git(root, &["log", "-1", "--format=%ct%x09%s"])?;
    let (ts, subject) = log.trim_end_matches('\n').split_once('\t')?;
    let name = root.file_name()?.to_string_lossy();
    Some(json!({"name": name, "branch": s.branch, "dirty": s.dirty, "ahead": s.ahead, "behind": s.behind,
                "subject": subject, "ts": ts.parse::<u64>().ok()?}))
}

/// Git state of every root that is a repository (or worktree) of its own.
pub fn git_status(roots: &[PathBuf]) -> Value {
    // one thread per root, so slow repos cost their timeout once and not one after another
    let projects: Vec<Value> = std::thread::scope(|scope| {
        let jobs: Vec<_> = roots
            .iter()
            .filter(|r| r.join(".git").exists())
            .take(GIT_ROOTS_MAX)
            .map(|r| scope.spawn(move || project_status(r)))
            .collect();
        jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
    });
    json!({"projects": projects})
}

#[derive(Default)]
pub struct GitCache {
    last: Mutex<Option<(Instant, Value)>>,
}

impl GitCache {
    /// `git_status`, rerun at most every 30 s.
    pub fn get(&self, roots: &[PathBuf], now: Instant) -> Value {
        // held while git runs, so callers that arrive together share one run
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        match &*last {
            Some((at, value)) if now.saturating_duration_since(*at) < GIT_CACHE => value.clone(),
            _ => {
                let value = git_status(roots);
                *last = Some((now, value.clone()));
                value
            }
        }
    }
}

#[derive(Default)]
pub struct Git(Arc<GitCache>);

const FOR_WEB: Keep =
    Only(&[("projects", Only(&[("name", Whole), ("dirty", Whole), ("ahead", Whole), ("behind", Whole), ("ts", Whole)]))]);

#[async_trait]
impl Feature for Git {
    fn topics(&self) -> &'static [Topic] {
        const { &[Topic {
            for_modules: whole("your projects' branches and last commits"),
            for_web: Some(Form { about: "how many changes your projects have, and when they were last committed", reduce: |v| FOR_WEB.of(&v) }),
            live: Some(Duration::from_secs(30)),
            ..Topic::new("git", "git", Duration::from_secs(30))
        }] }
    }

    async fn read(&self, _topic: &str, _ask: &Ask<'_>, core: &Arc<AppState>) -> Reply {
        let (cache, c) = (self.0.clone(), core.clone());
        Reply::found(blocking(move || cache.get(&projects::roots(&c).0, Instant::now())).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(branch: &str, dirty: u64, ahead: u64, behind: u64) -> Status {
        Status { branch: branch.into(), dirty, ahead, behind }
    }

    #[test]
    fn reads_upstream_distance_and_dirty_count() {
        let text = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -3\n\
                    1 .M N... 100644 100644 100644 a a f\n2 R. N... 100644 100644 100644 a a R100 g\th\n\
                    u UU N... 100644 100644 100644 100644 a a a i\n? j\n! ignored\n";
        assert_eq!(parse_status(text), status("main", 4, 2, 3));
    }

    #[test]
    fn detached_head_without_upstream_is_clean_and_level() {
        let text = "# branch.oid abc\n# branch.head (detached)\n";
        assert_eq!(parse_status(text), status("(detached)", 0, 0, 0));
    }
}
