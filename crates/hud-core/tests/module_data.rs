mod support;
use hud_core::features::{activity::activity, git::{git_status, GitCache}, usage::usage_series};
use hud_core::tracker::Tracker;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn line(id: &str, ts: &str, file: &str) -> String {
    json!({"type": "assistant", "timestamp": ts, "cwd": "/work/proj", "message": {
        "id": id, "usage": {"input_tokens": 10, "output_tokens": 2},
        "content": [{"type": "tool_use", "id": id, "name": "Edit", "input": {"file_path": file}}]}})
    .to_string()
}

fn tracker(dir: &Path, lines: &[String]) -> Tracker {
    std::fs::create_dir_all(dir.join("proj")).unwrap();
    std::fs::write(dir.join("proj/a.jsonl"), lines.join("\n") + "\n").unwrap();
    let mut tr = Tracker::new(dir.to_path_buf(), None);
    tr.poll(support::NOW);
    tr
}

#[test]
fn series_is_a_zero_filled_week_that_adds_up_to_the_week_usage() {
    let dir = tempfile::tempdir().unwrap();
    let tr = tracker(
        dir.path(),
        &[
            line("old", "2026-11-01T00:00:00Z", "/work/proj/a"),
            line("m1", "2026-12-02T12:30:00Z", "/work/proj/a"),
            line("m2", "2026-12-02T23:59:00Z", "/work/proj/a"),
        ],
    );
    let v = usage_series(&tr, support::NOW);
    assert_eq!(v["bucket_secs"], 3600);
    let points = v["points"].as_array().unwrap();
    assert_eq!(points.len(), 168);
    assert_eq!(points[0]["t"].as_f64().unwrap(), support::NOW - 168.0 * 3600.0);
    assert_eq!(points[167]["t"].as_f64().unwrap(), support::NOW - 3600.0);
    assert_eq!(points[167]["weighted"], 20.0);
    let sum: f64 = points.iter().map(|p| p["weighted"].as_f64().unwrap()).sum();
    assert_eq!(sum, tr.usage(support::NOW).week.weighted);
    assert_eq!(sum, 40.0);
}

#[test]
fn activity_is_newest_first_limited_and_relative() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines: Vec<String> = (0..50)
        .map(|i| line(&format!("m{i}"), &format!("2026-12-02T23:00:{i:02}Z"), &format!("/work/proj/src/{i}.rs")))
        .collect();
    lines.push(line("out", "2026-12-02T23:30:00Z", "/elsewhere/b.rs"));
    let tr = tracker(dir.path(), &lines);
    let v = activity(&tr, 2);
    let items = v["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["path"], "b.rs");
    assert_eq!(items[1]["path"], "src/49.rs");
    assert_eq!(items[0]["kind"], "write");
    assert_eq!(items[0]["project"], "proj");
    assert_eq!(items[0]["session"], "Untitled session");
    assert!(activity(&tr, 1000)["items"].as_array().unwrap().len() <= 60);
}

fn run(root: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn reports_repositories_only_and_caches_for_30s() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    run(&repo, &["init", "-q", "--template="]);
    run(&repo, &["checkout", "-q", "-b", "trunk"]);
    run(&repo, &["commit", "-q", "--allow-empty", "--no-verify", "-m", "first commit"]);
    std::fs::write(repo.join("new"), "x").unwrap();
    let roots: Vec<PathBuf> = vec![plain, repo.clone(), dir.path().join("missing")];

    let v = git_status(&roots);
    let projects = v["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1);
    let p = &projects[0];
    assert_eq!((&p["name"], &p["branch"], &p["subject"]), (&json!("repo"), &json!("trunk"), &json!("first commit")));
    assert_eq!((&p["dirty"], &p["ahead"], &p["behind"]), (&json!(1), &json!(0), &json!(0)));
    assert!(p["ts"].as_u64().unwrap() > 0);

    let cache = GitCache::default();
    let start = Instant::now();
    assert_eq!(cache.get(&roots, start)["projects"][0]["dirty"], 1);
    std::fs::write(repo.join("newer"), "x").unwrap();
    assert_eq!(cache.get(&roots, start + Duration::from_secs(29))["projects"][0]["dirty"], 1);
    assert_eq!(cache.get(&roots, start + Duration::from_secs(30))["projects"][0]["dirty"], 2);
}

#[test]
fn a_subagents_edits_belong_to_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let title = json!({"type": "custom-title", "customTitle": "Fix the parser"}).to_string();
    let subs = dir.path().join("proj/a/subagents");
    std::fs::create_dir_all(&subs).unwrap();
    let mut sub: serde_json::Value = serde_json::from_str(&line("s", "2026-12-02T23:40:00Z", "/work/proj/src/sub.rs")).unwrap();
    sub["isSidechain"] = json!(true);
    std::fs::write(subs.join("agent-1.jsonl"), format!("{sub}\n")).unwrap();
    let tr = tracker(dir.path(), &[title, line("m", "2026-12-02T23:30:00Z", "/work/proj/a.rs")]);
    let v = activity(&tr, 10);
    assert_eq!(v["items"][0]["path"], "src/sub.rs");
    assert_eq!(v["items"][0]["session"], "Fix the parser");
    assert_eq!(v["items"][1]["path"], "a.rs");
}
