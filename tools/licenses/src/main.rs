//! Prints the licences of all Rust packages that the HUD's programs are built from, for `ui/vendor/LICENSES-RUST.txt`
//! in a download:
//!
//!     cargo run -p licenses -- aarch64-apple-darwin > LICENSES-RUST.txt

use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::path::Path;

const PROGRAMS: [&str; 2] = ["hud-app", "hud-hook"];
const MIT: &str = include_str!("mit.txt");
/// The Windows program holds Microsoft's loader for the web view, which comes inside `webview2-com-sys`.
const WEBVIEW2: &str = include_str!("webview2.txt");

fn main() -> Result<(), Box<dyn Error>> {
    let target = std::env::args().nth(1).ok_or("usage: licenses <target>, such as aarch64-apple-darwin")?;
    print!("{}", licenses(&target)?);
    Ok(())
}

fn licenses(target: &str) -> Result<String, Box<dyn Error>> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked", "--filter-platform", target])
        .output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into());
    }
    let meta: Value = serde_json::from_slice(&out.stdout)?;

    let mut list = String::new();
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in shipped(&meta) {
        let [name, version, license] = ["name", "version", "license"].map(|k| p[k].as_str().unwrap_or_default());
        let label = format!("{name} {version}");
        list += &format!("{label}: {license}, https://crates.io/crates/{name}/{version}\n");
        let own = texts_of(Path::new(p["manifest_path"].as_str().unwrap_or_default()))?;
        if own.is_empty() {
            let authors: Vec<_> = p["authors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            list += &format!("    (brings no text of its own; by {})\n", if authors.is_empty() { "its contributors".into() } else { authors.join(", ") });
            if license.contains("MIT") {
                texts.entry(MIT.trim().into()).or_default().push(label);
            } else if !["MPL-2.0", "BSD-3-Clause"].contains(&license) {
                return Err(format!("{label} ({license}) brings no text: add one here").into());
            }
            continue;
        }
        for text in own {
            texts.entry(text).or_default().push(label.clone());
        }
    }
    texts.entry(MIT.trim().into()).or_default().push("Rust's standard library, by The Rust Project Contributors".into());
    if target.contains("windows") {
        texts.entry(WEBVIEW2.trim().into()).or_default().push("Microsoft Edge WebView2 loader".into());
    }

    let line = "=".repeat(80);
    let mut all = format!("HUD's programs are built from these packages for {target}. Their source is at the address behind each name.\n\n{list}");
    for (text, of) in texts {
        all += &format!("\n\n{line}\n{}\n{line}\n\n{text}\n", of.join(", "));
    }
    Ok(all)
}

/// The packages from outside this repository that end up in the programs: no tools for building or testing.
fn shipped(meta: &Value) -> Vec<&Value> {
    let packages: BTreeMap<&str, &Value> = meta["packages"].as_array().into_iter().flatten().filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let nodes: BTreeMap<&str, &Value> = meta["resolve"]["nodes"].as_array().into_iter().flatten().filter_map(|n| Some((n["id"].as_str()?, n))).collect();
    let mut todo: Vec<&str> = packages.iter().filter(|(_, p)| PROGRAMS.iter().any(|n| p["name"] == *n)).map(|(id, _)| *id).collect();
    let mut seen = HashSet::new();
    while let Some(id) = todo.pop() {
        if seen.insert(id) {
            let deps = nodes[id]["deps"].as_array().into_iter().flatten();
            let normal = deps.filter(|d| d["dep_kinds"].as_array().into_iter().flatten().any(|k| k["kind"].is_null()));
            todo.extend(normal.filter_map(|d| d["pkg"].as_str()));
        }
    }
    let mut out: Vec<_> = seen.iter().map(|id| packages[id]).filter(|p| !p["source"].is_null()).collect();
    out.sort_by_key(|p| (p["name"].as_str(), p["version"].as_str()));
    out
}

fn texts_of(manifest: &Path) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    for f in std::fs::read_dir(manifest.parent().unwrap_or(manifest))? {
        let f = f?;
        let name = f.file_name().to_string_lossy().to_lowercase();
        if ["license", "licence", "copying", "copyright", "notice", "unlicense"].iter().any(|n| name.starts_with(n)) && f.path().is_file() {
            let text = String::from_utf8_lossy(&std::fs::read(f.path())?).replace('\r', "");
            out.push(text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_matches('\n').to_string());
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_package_in_the_programs_has_a_licence() {
        let rustc = std::process::Command::new("rustc").arg("-vV").output().unwrap();
        let host = String::from_utf8(rustc.stdout).unwrap();
        let host = host.lines().find_map(|l| l.strip_prefix("host: ")).unwrap();
        let all = super::licenses(host).unwrap();
        for wanted in ["\ntauri 2.", "\naxum 0.", "Permission is hereby granted", "Apache License", "Mozilla Public License"] {
            assert!(all.contains(wanted), "{wanted}");
        }
        assert!(!all.contains("\nhud-core "), "the HUD's own parts are not other people's");
        assert!(!all.contains("\ntauri-build "), "only used for building");
    }
}
