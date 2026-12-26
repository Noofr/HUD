mod support;
use hud_core::features::brain::graph::{list_projects, measure_project, status_dir, unsuitable_root, Graph};
use hud_core::tracker::{FileStat, Session, Touch, TouchKind};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn put(root: &Path, rel: &str, text: &str) {
    let f = root.join(rel);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}

fn canon(p: &Path) -> PathBuf {
    dunce::canonicalize(p).unwrap()
}

fn session(cwd: Option<String>, last_ts: f64) -> Session {
    let mut s = Session::new(PathBuf::from("x.jsonl"));
    s.cwd = cwd;
    s.last_ts = last_ts;
    s
}

/// Swap the temp root for `<ROOT>` in every string (not in the JSON text: its backslashes are escaped there)
/// and, on Windows, show the rest of such a path with `/` like the golden file.
fn unroot(v: Value, root: &str) -> Value {
    match v {
        Value::String(s) if s.starts_with(root) => {
            Value::String(format!("<ROOT>{}", s[root.len()..].replace('\\', "/")))
        }
        Value::Array(a) => Value::Array(a.into_iter().map(|x| unroot(x, root)).collect()),
        Value::Object(o) => {
            Value::Object(o.into_iter().map(|(k, x)| (k, unroot(x, root))).collect())
        }
        other => other,
    }
}

#[test]
fn matches_the_golden_file() {
    let g = support::golden("graph.json");
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    let rs = root.to_string_lossy().into_owned();
    for (rel, text) in g["tree"].as_object().unwrap() {
        put(&root, rel, text.as_str().unwrap());
    }
    let sub = |v: &Value| v.as_str().map(|s| s.replace("<ROOT>", &rs));
    let sessions: Vec<Session> = g["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let mut out = session(sub(&s["cwd"]), s["last_ts"].as_f64().unwrap());
            for (p, v) in s["files"].as_object().unwrap() {
                let v = v.as_array().unwrap();
                out.files.insert(
                    sub(&Value::from(p.as_str())).unwrap(),
                    FileStat {
                        reads: v[0].as_u64().unwrap(),
                        writes: v[1].as_u64().unwrap(),
                        last: v[2].as_f64().unwrap(),
                    },
                );
            }
            for t in s["touches"].as_array().unwrap() {
                let kind = if t[1] == "read" {
                    TouchKind::Read
                } else {
                    TouchKind::Write
                };
                out.touches.push(Touch {
                    path: sub(&t[0]).unwrap(),
                    kind,
                    ts: t[2].as_f64().unwrap(),
                });
            }
            out
        })
        .collect();
    let refs: Vec<hud_core::features::brain::graph::GraphSession> = sessions.iter().map(Into::into).collect();
    let mut graph = Graph::with_home(vec![root.join("home/projects")], root.join("home"));
    let got = graph.snapshot(&refs, support::NOW);
    let got = unroot(got, &rs);
    assert!(
        support::json_eq(&got, &g["snapshot"]),
        "got {got:#}\nwant {:#}",
        g["snapshot"]
    );
}

#[test]
fn scan_skips_tool_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    put(p, "src/main.rs", "fn main() {}");
    put(p, "README.md", "# hi");
    for junk in ["node_modules/x", ".git/objects", "__pycache__", ".venv/lib"] {
        put(p, &format!("{junk}/f.js"), "junk");
    }
    put(p, "src/a.pyc", "x");
    let paths: Vec<String> = measure_project(p, 4000, &[])
        .files
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(paths, ["README.md", "src/main.rs"]);
}

#[test]
fn scan_stops_at_cap() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..10 {
        put(tmp.path(), &format!("f{i}.txt"), "x");
    }
    let paths: Vec<String> = measure_project(tmp.path(), 3, &[])
        .files
        .into_iter()
        .map(|f| f.path)
        .collect();
    assert_eq!(paths, ["f0.txt", "f1.txt", "f2.txt"]);
}

#[test]
fn totals_count_past_the_cap() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..10 {
        put(tmp.path(), &format!("f{i}.txt"), "0123456789");
    }
    let scan = measure_project(tmp.path(), 3, &[]);
    assert_eq!(
        (scan.files.len(), scan.bytes, scan.count, scan.truncated),
        (3, 100, 10, false)
    );
}

#[test]
fn one_huge_file_counts_in_bytes_but_its_weight_is_capped() {
    use hud_core::features::brain::graph::{MAX_FILE, WEIGHT_CAP};
    let tmp = tempfile::tempdir().unwrap();
    std::fs::File::create(tmp.path().join("blob.bin"))
        .unwrap()
        .set_len(MAX_FILE + 1)
        .unwrap();
    put(tmp.path(), "a.rs", "0123456789");
    let scan = measure_project(tmp.path(), 4000, &[]);
    let paths: Vec<&str> = scan.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["a.rs"]);
    assert_eq!((scan.bytes, scan.weight), (MAX_FILE + 11, WEIGHT_CAP + 10));
}

#[test]
fn total_cap_stops_the_walk_and_flags_it() {
    use hud_core::features::brain::graph::TOTAL_CAP;
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..TOTAL_CAP + 5 {
        std::fs::File::create(tmp.path().join(format!("f{i}"))).unwrap();
    }
    let scan = measure_project(tmp.path(), 10, &[]);
    assert_eq!((scan.count, scan.truncated), (TOTAL_CAP, true));
}

#[test]
fn skipped_folders_are_left_out_of_the_walk() {
    let tmp = tempfile::tempdir().unwrap();
    put(tmp.path(), "top.txt", "12345");
    put(tmp.path(), "App/a.txt", "1234567");
    let scan = measure_project(tmp.path(), 4000, &["app".to_owned()]);
    let paths: Vec<&str> = scan.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!((paths, scan.bytes), (vec!["top.txt"], 5));
}

#[test]
fn home_and_drive_are_not_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let home = canon(tmp.path()).join("u").join("me");
    std::fs::create_dir_all(&home).unwrap();
    assert!(unsuitable_root(&home, &home));
    assert!(unsuitable_root(Path::new("/"), &home));
    assert!(unsuitable_root(
        &home.parent().unwrap().join("other"),
        &home
    ));
    // the folders the home folder lies in, such as /Users
    for above in home.ancestors().skip(1) {
        assert!(unsuitable_root(above, &home), "{}", above.display());
    }
    assert!(!unsuitable_root(&home.join("work/proj"), &home));
}

#[test]
fn scratch_and_roaming_are_not_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let home = canon(tmp.path()).join("u").join("me");
    assert!(unsuitable_root(&home.join("scratch-workspaces/x"), &home));
    assert!(unsuitable_root(&home.join("AppData/Roaming/x"), &home));
}

#[test]
fn missing_projects_folder_is_ignored() {
    let mut g = Graph::new(vec!["/nope".into()]);
    assert_eq!(
        g.snapshot(&[], support::NOW)["projects"],
        serde_json::json!([])
    );
}

#[test]
fn walk_is_cached_for_a_minute() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    let names = |v: Value| -> Vec<String> {
        v["projects"][0]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(g.snapshot(&[], support::NOW)), ["a.txt"]);
    put(&root, "projects/p/b.txt", "b");
    assert_eq!(names(g.snapshot(&[], support::NOW + 1.0)), ["a.txt"]);
    assert_eq!(
        names(g.snapshot(&[], support::NOW + 61.0)),
        ["a.txt", "b.txt"]
    );
}

// ---- live Brain: file system changes ----

use hud_core::features::brain::fswatch::FsKind;

fn files_of(v: &Value) -> Vec<String> {
    v["projects"][0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_change_rescans_its_project_within_a_second_not_a_minute() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    assert_eq!(files_of(&g.snapshot(&[], support::NOW)), ["a.txt"]);
    put(&root, "projects/p/new/b.txt", "b");
    g.fs_log().lock().unwrap().record(
        root.join("projects/p/new/b.txt"),
        FsKind::Create,
        support::NOW + 0.5,
    );
    // a rescan waits out the 1 s throttle, then the new file is there
    assert_eq!(files_of(&g.snapshot(&[], support::NOW + 0.6)), ["a.txt"]);
    assert_eq!(
        files_of(&g.snapshot(&[], support::NOW + 1.2)),
        ["a.txt", "new/b.txt"]
    );
    std::fs::remove_file(root.join("projects/p/a.txt")).unwrap();
    g.fs_log().lock().unwrap().record(
        root.join("projects/p/a.txt"),
        FsKind::Delete,
        support::NOW + 3.0,
    );
    assert_eq!(
        files_of(&g.snapshot(&[], support::NOW + 3.0)),
        ["new/b.txt"]
    );
}

#[test]
fn file_system_changes_come_out_as_touches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    {
        let log = g.fs_log();
        let mut log = log.lock().unwrap();
        log.record(
            root.join("projects/p/a.txt"),
            FsKind::Change,
            support::NOW - 2.0,
        );
        log.record(
            root.join("projects/p/gone.txt"),
            FsKind::Delete,
            support::NOW - 1.0,
        );
        log.record(
            root.join("elsewhere/x.txt"),
            FsKind::Change,
            support::NOW - 1.0,
        ); // outside every project: dropped
    }
    let v = g.snapshot(&[], support::NOW);
    let t: Vec<(String, String)> = v["touches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["path"].as_str().unwrap().to_owned(),
                t["kind"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        t,
        [
            ("a.txt".to_owned(), "change".to_owned()),
            ("gone.txt".to_owned(), "delete".to_owned())
        ]
    );
}

#[test]
fn a_real_watcher_sees_a_new_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    g.watch().unwrap();
    // a new file in every round: a busy computer may still be starting the watcher when the first ones appear
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    for n in 0.. {
        put(&root, &format!("projects/p/new{n}.txt"), "b");
        std::thread::sleep(std::time::Duration::from_millis(100));
        let seen = g.fs_log().lock().unwrap().touches().any(|t| {
            t.kind == FsKind::Create && t.path.file_name().is_some_and(|f| f.to_string_lossy().starts_with("new"))
        });
        if seen {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "no create event");
    }
}

#[test]
fn a_clock_set_back_does_not_freeze_the_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    let files = |v: Value| v["projects"][0]["files"].as_array().unwrap().len();
    assert_eq!(files(g.snapshot(&[], support::NOW)), 1);
    put(&root, "projects/p/b.txt", "b");
    assert_eq!(files(g.snapshot(&[], support::NOW - 3600.0)), 2);
}

#[test]
fn status_folder_is_not_a_project() {
    let tmp = tempfile::tempdir().unwrap();
    let home = canon(tmp.path());
    for d in ["projects/alpha", "projects/status", "projects/.hidden"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    let folders = vec![PathBuf::from("~/projects")];
    assert_eq!(
        list_projects(&folders, &home),
        vec![home.join("projects/alpha")]
    );
    assert_eq!(
        status_dir(&folders, &home),
        Some(home.join("projects/status"))
    );
    assert_eq!(status_dir(&[], &home), None);
}

/// A folder that is taken off the list and put back is the last one in it.
#[test]
fn the_status_folder_is_found_in_any_projects_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let home = canon(tmp.path());
    let folders = |names: &[&str]| names.iter().map(|n| home.join(n)).collect::<Vec<_>>();
    let dir = |names: &[&str]| status_dir(&folders(names), &home).unwrap();
    for d in ["a/one", "b/two"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    assert_eq!(dir(&["gone"]), home.join("gone/status"));
    assert_eq!(dir(&["gone", "a", "b"]), home.join("a/status"), "a new one goes where there is a folder");
    std::fs::create_dir(home.join("b/status")).unwrap();
    assert_eq!(dir(&["a", "b"]), home.join("b/status"));
    assert_eq!(list_projects(&folders(&["a", "b"]), &home), folders(&["a/one", "b/two"]));
}

#[test]
fn a_project_inside_another_is_not_counted_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "work/Mono/top.txt", "12345");
    put(&root, "work/Mono/App/a.txt", "1234567");
    let mut g = Graph::with_home(vec![root.join("work"), root.join("work/Mono")], root.join("home"));
    let v = g.snapshot(&[], support::NOW);
    let bytes = |name: &str| {
        v["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap()["bytes"]
            .as_u64()
            .unwrap()
    };
    assert_eq!((bytes("Mono"), bytes("App")), (5, 7));
}

fn names(v: &Value) -> Vec<&str> {
    v["projects"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect()
}

/// An agent that was started in System32 or a temporary folder does not make a project of it.
#[test]
fn a_folder_outside_the_projects_folders_is_not_shown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    put(&root, "windows/System32/driver.txt", "x");
    let mut s = session(Some(root.join("windows/System32").to_string_lossy().into_owned()), support::NOW);
    s.touches.push(Touch { path: root.join("windows/System32/driver.txt").to_string_lossy().into_owned(), kind: TouchKind::Write, ts: support::NOW });
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    let v = g.snapshot(&[(&s).into()], support::NOW);
    assert_eq!(names(&v), ["p"]);
    assert_eq!(v["touches"], serde_json::json!([]));
}

#[test]
fn a_project_hidden_in_the_list_is_not_in_the_brain_either() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/logs/a.txt", "a");
    put(&root, "projects/site/b.txt", "b");
    let mut s = session(None, support::NOW);
    s.touches.push(Touch { path: root.join("projects/logs/a.txt").to_string_lossy().into_owned(), kind: TouchKind::Read, ts: support::NOW });
    let s = [(&s).into()];
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    // whichever computer it was last worked on; other entries mean nothing here
    g.hide(&["p:PC|logs".into(), "s:site".into(), "site".into()]);
    let v = g.snapshot(&s, support::NOW);
    assert_eq!((names(&v), v["touches"].as_array().unwrap().len()), (vec!["site"], 0));
    g.hide(&[]);
    let v = g.snapshot(&s, support::NOW);
    assert_eq!((names(&v), v["touches"].as_array().unwrap().len()), (vec!["logs", "site"], 1));
}

#[test]
fn a_page_that_has_the_graph_gets_only_what_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    put(&root, "projects/q/b.txt", "b");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    let brief = |v: &Value| -> Vec<(String, bool)> {
        let one = |p: &Value| {
            let name = Path::new(p["root"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(p.get("same").is_some(), p.get("files").is_none(), "{p}");
            (name, p.get("same").is_some())
        };
        v["projects"].as_array().unwrap().iter().map(one).collect()
    };
    let is = |p: bool, q: bool| [("p".to_owned(), p), ("q".to_owned(), q)];
    let have = |v: &Value| v["version"].as_str().unwrap().to_owned();

    let first = g.changes(&[], support::NOW, "");
    assert_eq!(brief(&first), is(false, false));
    let second = g.changes(&[], support::NOW + 2.5, &have(&first));
    assert_eq!(brief(&second), is(true, true));
    assert!(second.to_string().len() < 500, "{second}");

    let q = root.join("projects/q/b.txt");
    std::fs::write(&q, "longer").unwrap();
    g.fs_log().lock().unwrap().record(q, FsKind::Change, support::NOW + 3.0);
    let third = g.changes(&[], support::NOW + 5.0, &have(&second));
    assert_eq!(brief(&third), is(true, false));
    assert_eq!(third["touches"].as_array().unwrap().len(), 1);
    assert_eq!(brief(&g.changes(&[], support::NOW + 5.5, &have(&third))), is(true, true));

    // a page that missed an answer still gets what changed since its own version; one from another run gets all
    assert_eq!(brief(&g.changes(&[], support::NOW + 6.0, &have(&first))), is(true, false));
    let mut other = Graph::with_home(vec![root.join("projects")], root.join("home"));
    assert_eq!(brief(&other.changes(&[], support::NOW + 6.0, &have(&third))), is(false, false));
    assert_eq!(brief(&g.changes(&[], support::NOW + 6.0, "nonsense")), is(false, false));

    // a project that was away is new to the page, also when nothing in it changed
    std::fs::rename(root.join("projects/q"), root.join("away")).unwrap();
    let gone = g.changes(&[], support::NOW + 7.0, &have(&third));
    assert_eq!(brief(&gone), [("p".to_owned(), true)]);
    std::fs::rename(root.join("away"), root.join("projects/q")).unwrap();
    assert_eq!(brief(&g.changes(&[], support::NOW + 8.0, &have(&gone))), is(true, false));
}

#[test]
fn touched_files_find_their_project_again_when_the_projects_change() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let path = root.join("projects/new/b.txt").to_string_lossy().into_owned();
    let mut s = session(None, support::NOW);
    s.touches.push(Touch { path: path.clone(), kind: TouchKind::Write, ts: support::NOW });
    s.files.insert(path, FileStat { reads: 0, writes: 2, last: support::NOW });
    let s = [(&s).into()];
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    assert!(g.snapshot(&s, support::NOW)["touches"].as_array().unwrap().is_empty());
    put(&root, "projects/new/b.txt", "b");
    let v = g.snapshot(&s, support::NOW + 1.0);
    assert_eq!(v["touches"][0]["path"], "b.txt");
    assert_eq!(v["projects"][0]["files"][0]["w"], 2);
}

#[test]
fn every_project_is_walked_again_when_changes_were_dropped() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    put(&root, "projects/p/a.txt", "a");
    let mut g = Graph::with_home(vec![root.join("projects")], root.join("home"));
    assert_eq!(files_of(&g.snapshot(&[], support::NOW)), ["a.txt"]);
    put(&root, "projects/p/z.txt", "z");
    let log = g.fs_log();
    for i in 0..5000 {
        log.lock().unwrap().record(root.join(format!("projects/other/{i}.txt")), FsKind::Create, support::NOW + 1.0);
    }
    log.lock().unwrap().record(root.join("projects/p/z.txt"), FsKind::Create, support::NOW + 1.0);
    assert_eq!(files_of(&g.snapshot(&[], support::NOW + 2.0)), ["a.txt", "z.txt"]);
}

/// The Mac tells of a change by the real path, whatever link leads to the projects folder.
#[cfg(target_os = "macos")]
#[test]
fn a_projects_folder_behind_a_link_is_watched() {
    let tmp = tempfile::tempdir().unwrap();
    let (real, link) = (tmp.path().join("disk/work"), tmp.path().join("projects"));
    std::fs::create_dir_all(real.join("site")).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let mut g = Graph::new(vec![link.clone()]);
    g.watch().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::fs::write(real.join("site/new.rs"), "x").unwrap();
    let (log, end) = (g.fs_log(), std::time::Instant::now() + std::time::Duration::from_secs(10));
    let seen = || log.lock().unwrap().touches().any(|t| t.path == link.join("site/new.rs"));
    while !seen() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(seen());
}
