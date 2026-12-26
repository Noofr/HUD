//! What differs between macOS, Windows and Linux lives in the `platform` folders, and nowhere else.

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The numbered lines of a file without its test modules, which may ask. One ends at the brace as far in as its `mod`.
fn outside_tests(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let (mut marked, mut end) = (false, None);
    for (i, line) in text.lines().enumerate() {
        if let Some(e) = &end {
            if line == e {
                end = None;
            }
        } else if marked && line.contains("mod ") && line.ends_with('{') {
            end = Some(format!("{}}}", &line[..line.len() - line.trim_start().len()]));
        } else {
            out.push((i, line));
        }
        marked = line.trim() == "#[cfg(test)]";
    }
    out
}

/// Does this line ask which system the program runs on?
fn asks(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or_default();
    let cfg = ["cfg(", "cfg!(", "cfg_attr("].iter().any(|c| code.contains(c)) && ["windows", "unix", "target_os", "target_family"].iter().any(|s| code.contains(s));
    cfg || ["consts::OS", "consts::FAMILY"].iter().any(|s| code.contains(s))
}

#[test]
fn only_the_platform_folders_ask_which_system_it_is() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for c in std::fs::read_dir(crates).unwrap().flatten() {
        let src = c.path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(files.len() > 30, "found only {} files", files.len());
    let mut found = Vec::new();
    for f in files {
        let name = f.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/");
        if name.contains("/src/platform/") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        for (i, line) in outside_tests(&text) {
            // the hook is one tiny program with no shared code; a program's subsystem can only be said in its main file
            let allowed = name == "hud-hook/src/main.rs" || (name == "hud-app/src/main.rs" && line.contains("windows_subsystem"));
            if asks(line) && !allowed {
                found.push(format!("{name}:{}: {}", i + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "belongs in a platform folder:\n{}", found.join("\n"));
}

#[test]
fn sees_every_way_of_asking() {
    for l in ["#[cfg(windows)]", "if cfg!(target_os = \"macos\") {", "#[cfg(not(unix))]", "#[cfg_attr(target_os = \"macos\", allow(dead_code))]", "if std::env::consts::OS == \"linux\" {"] {
        assert!(asks(l), "{l}");
    }
    for l in ["#[cfg(test)]", "// cfg(windows)", "mod windows;"] {
        assert!(!asks(l), "{l}");
    }
}

#[test]
fn looks_on_after_a_test_module() {
    let text = "a\n#[cfg(test)]\npub(super) mod tests {\n    #[cfg(unix)]\n    fn t() {\n    }\n}\n#[cfg(windows)]\n#[cfg(test)]\nmod more;\nb";
    let left: Vec<&str> = outside_tests(text).into_iter().map(|(_, l)| l).collect();
    assert_eq!(left, ["a", "#[cfg(test)]", "#[cfg(windows)]", "#[cfg(test)]", "mod more;", "b"]);
}
