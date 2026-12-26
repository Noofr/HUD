//! Permission cards: what the HUD shows for each kind of permission request (shell, edit, web, MCP tool,
//! question, plan, anything else).

use crate::api::truthy;
use crate::config::{CardRule, Permissions};
use regex::{Regex, RegexBuilder};
use serde_json::{json, Map, Value};

const KINDS: [&str; 7] = ["shell", "edit", "web", "mcp", "ask", "plan", "generic"];
const MAX_TEXT: usize = 4000;
const MAX_VALUE: usize = 200;
const MAX_KEYS: usize = 6;
const MAX_DIFF_LINES: usize = 40;
const MAX_DIFF_LINE: usize = 500;
const MAX_ALWAYS: usize = 3;

/// Built-in shell risk patterns (case-insensitive), shown in this order, before `permissions.risky`.
const RISKS: [(&str, &str); 6] = [
    (r"(^|[^\w.-])(sudo|doas)\s", "Runs as administrator (sudo)"),
    (
        r"(^|[^\w.-])(rm|rmdir|shred|del|rd|remove-item)(\s|$)",
        "Deletes files (rm)",
    ),
    (r"\bfind\b[^;&|\n]*\s-delete\b", "Deletes files (rm)"),
    (r"\bgit\b[^;&|\n]*\spush\b", "Pushes to a remote (git push)"),
    (
        r"\bgit\b[^;&|\n]*\s(reset\s+--hard|clean\s+-\w*f)",
        "Discards uncommitted changes (git)",
    ),
    (
        r"\b(curl|wget|iwr|irm)\b[^\n]*\|\s*(sudo\s+)?(sh|bash|zsh|iex)\b",
        "Runs a downloaded script",
    ),
];

fn pattern(p: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(p).case_insensitive(true).build()
}

/// `permissions.risky` patterns that do not compile (they are skipped), for the startup log.
pub fn bad_patterns(cfg: &Permissions) -> Vec<String> {
    cfg.risky
        .iter()
        .filter(|r| pattern(&r.pattern).is_err())
        .map(|r| r.pattern.clone())
        .collect()
}

/// The card for one permission request.
pub fn card(payload: &Value, cfg: &Permissions) -> Value {
    let tool = payload
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let cwd = payload.get("cwd").and_then(Value::as_str).unwrap_or("");
    let empty = Map::new();
    let input = payload
        .get("tool_input")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let text = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or("");
    let on = |k: &str| input.get(k).is_some_and(truthy);

    let mut fields = Vec::new();
    let mut risks: Vec<String> = Vec::new();
    let mut diff = Value::Null;
    let mcp = tool.strip_prefix("mcp__").and_then(|r| r.split_once("__"));
    let (mut kind, mut title) = match tool {
        "Bash" | "PowerShell" | "Monitor" if !text("command").is_empty() => {
            field(&mut fields, "Command", text("command"), true);
            field(&mut fields, "Description", text("description"), false);
            // OpenCode's name for the folder that it runs in, and Qwen Code's
            let folder = match [text("workdir"), text("directory")].into_iter().find(|d| !d.is_empty()) {
                Some(d) if !cwd.is_empty() && !absolute(d, windows(cwd)) => format!("{cwd}/{d}"),
                Some(d) => d.to_owned(),
                None => cwd.to_owned(),
            };
            field(&mut fields, "Folder", &folder, true);
            if !cwd.is_empty() && !inside(&folder, cwd) {
                risks.push("Outside the project folder".into());
            }
            if on("dangerouslyDisableSandbox") {
                risks.push("Runs outside the sandbox".into());
            }
            ("shell", "Run a command".to_string())
        }
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            let path = match text("file_path") {
                "" => text("notebook_path"),
                p => p,
            };
            field(&mut fields, "File", path, true);
            if !path.is_empty() && !inside(path, cwd) {
                risks.push("Outside the project folder".into());
            }
            diff = diff_of(tool, path, input);
            let mode = text("edit_mode");
            let title = match (tool, mode) {
                ("Write", _) => "Create or overwrite a file",
                ("NotebookEdit", "delete") => "Delete a notebook cell",
                ("NotebookEdit", "insert") => "Insert a notebook cell",
                ("NotebookEdit", _) => "Edit a notebook",
                _ => "Edit a file",
            };
            let cell = if mode == "insert" { "After cell" } else { "Cell" };
            field(&mut fields, cell, text("cell_id"), true);
            if on("replace_all") {
                field(&mut fields, "Where", "Every place in the file", false);
            } else {
                field(&mut fields, "Where", text("where"), false);
                field(&mut fields, "Changes", text("changes"), true);
            }
            ("edit", title.to_string())
        }
        "apply_patch" if !patched(text("command")).is_empty() => {
            let files = patched(text("command"));
            for (_, path) in files.iter().take(MAX_KEYS) {
                field(&mut fields, "File", path, true);
            }
            if files.len() > MAX_KEYS {
                field(&mut fields, "Not shown", &format!("{} more files", files.len() - MAX_KEYS), false);
            }
            if files.iter().any(|(_, path)| !inside(path, cwd)) {
                risks.push("Outside the project folder".into());
            }
            if files.iter().any(|(what, _)| *what == "Delete") {
                risks.push("Deletes files".into());
            }
            diff = patch_diff(files[0].1, text("command"));
            let title = match (files.len(), files[0].0) {
                (1, "Add") => "Create a file".to_string(),
                (1, "Delete") => "Delete a file".to_string(),
                (1, _) => "Edit a file".to_string(),
                (n, _) => format!("Change {n} files"),
            };
            ("edit", title)
        }
        "WebFetch" => {
            field(&mut fields, "Site", host(text("url")), false);
            field(&mut fields, "Address", text("url"), true);
            ("web", "Open a web page".to_string())
        }
        "WebSearch" => {
            field(&mut fields, "Search", text("query"), false);
            ("web", "Search the web".to_string())
        }
        // OpenCode asks for the folder alone, and by default runs the command without another question
        "external_directory" => {
            field(&mut fields, "Command", text("command"), true);
            field(&mut fields, "File", text("file_path"), true);
            let folders: Vec<&str> = input.get("directories").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            for folder in folders.iter().take(MAX_KEYS) {
                field(&mut fields, "Folder", folder, true);
            }
            if folders.len() > MAX_KEYS {
                field(&mut fields, "Not shown", &format!("{} more folders", folders.len() - MAX_KEYS), false);
            }
            if fields.is_empty() {
                key_fields(&mut fields, input);
            }
            risks.push("Outside the project folder".into());
            (if text("command").is_empty() { "generic" } else { "shell" }, "Reach outside the project folder".to_string())
        }
        // OpenCode's, when the same step came three times in a row
        "doom_loop" => {
            key_fields(&mut fields, input);
            ("generic", "Repeat the same step once more".to_string())
        }
        "AskUserQuestion" => ("ask", "Claude has a question".to_string()),
        "ExitPlanMode" => {
            field(&mut fields, "Plan", text("plan"), false);
            ("plan", "Approve the plan".to_string())
        }
        _ => match mcp {
            Some((server, name)) => {
                field(&mut fields, "Tool", name, true);
                key_fields(&mut fields, input);
                ("mcp", format!("Use a tool from {server}"))
            }
            None => {
                key_fields(&mut fields, input);
                ("generic", format!("Use {tool}"))
            }
        },
    };
    let shell_tool = kind == "shell";

    if let Some(rule) = cfg.cards.iter().find(|r| glob(&r.tool, tool)) {
        if let Some(k) = KINDS.iter().find(|k| **k == rule.kind) {
            kind = k;
        }
        if let Some(t) = &rule.title {
            title.clone_from(t);
        }
        let own = rule_fields(rule, input);
        // Never a blank card: keys that are all missing leave the built-in fields.
        if !own.is_empty() {
            fields = own;
        }
    }
    // A config override must not silence the warnings of a real shell tool.
    if shell_tool || kind == "shell" {
        shell_risks(text("command"), cfg, &mut risks);
    }
    if kind != "edit" {
        diff = Value::Null;
    }

    let always: Vec<Value> = offered(payload)
        .enumerate()
        .map(|(id, (_, label, detail))| json!({"id": id, "label": label, "detail": detail}))
        .collect();
    json!({"kind": kind, "title": title, "fields": fields, "risks": risks, "diff": diff, "always": always})
}

/// The suggestion behind an offered `always` id, unchanged.
pub fn suggestion(payload: &Value, id: usize) -> Option<Value> {
    offered(payload).nth(id).map(|(s, _, _)| s.clone())
}

/// The suggestions that become buttons: allow rules and extra directories only, never `setMode`,
/// and only when the label and destination can be shown in full.
fn offered(payload: &Value) -> impl Iterator<Item = (&Value, String, &'static str)> {
    payload
        .get("permission_suggestions")
        .and_then(Value::as_array)
        .filter(|_| crate::broker::from_claude(payload))
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let detail = match s.get("destination")?.as_str()? {
                "session" => "For this session only",
                "localSettings" => {
                    "Saved to this project, just for you (.claude/settings.local.json)"
                }
                "projectSettings" => "Saved to this project for everyone (.claude/settings.json)",
                "userSettings" => "Saved for all your projects (~/.claude/settings.json)",
                _ => return None,
            };
            let list = |k: &str| s.get(k).and_then(Value::as_array).filter(|a| !a.is_empty());
            let label = match s.get("type")?.as_str()? {
                "addRules" if s.get("behavior")?.as_str()? == "allow" => {
                    let rules: Option<Vec<String>> = list("rules")?.iter().map(rule_text).collect();
                    format!("Always allow {}", rules?.join(", "))
                }
                "addDirectories" => {
                    let dirs: Option<Vec<&str>> =
                        list("directories")?.iter().map(Value::as_str).collect();
                    format!("Always allow access to {}", dirs?.join(", "))
                }
                _ => return None,
            };
            Some((s, visible(&label), detail))
        })
        .take(MAX_ALWAYS)
}

fn rule_text(r: &Value) -> Option<String> {
    let tool = r.get("toolName")?.as_str()?;
    match r.get("ruleContent") {
        None | Some(Value::Null) => Some(tool.to_string()),
        Some(Value::String(c)) if c.is_empty() => Some(tool.to_string()),
        Some(c) => Some(format!("{tool}({})", c.as_str()?)),
    }
}

/// `s` with the characters written out that nobody can see or that turn the text around, such as `\u{200b}`.
/// U+200C and U+200D stay as they are: Persian and emoji need them.
fn visible(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            '\u{AD}' | '\u{61C}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}' => out.extend(c.escape_unicode()),
            c if c.is_control() => out.extend(c.escape_unicode()),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn field(out: &mut Vec<Value>, label: &str, value: &str, mono: bool) {
    if !value.is_empty() {
        let value = cut(value, MAX_TEXT);
        let value = if mono { visible(&value) } else { value };
        out.push(json!({"label": label, "value": value, "mono": mono}));
    }
}

/// A tool input value as field text: strings as they are, anything else as JSON; `None` when empty.
fn value_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(visible(&cut(s, MAX_VALUE))),
        other => Some(visible(&cut(&other.to_string(), MAX_VALUE))),
    }
}

/// The first inputs with their values, then the names of those that have no room.
fn key_fields(out: &mut Vec<Value>, input: &Map<String, Value>) {
    let mut given = input.iter().filter_map(|(k, v)| Some((k.as_str(), value_text(v)?)));
    for (k, v) in given.by_ref().take(MAX_KEYS) {
        out.push(json!({"label": k, "value": v, "mono": true}));
    }
    let rest: Vec<&str> = given.map(|(k, _)| k).collect();
    field(out, "Not shown", &rest.join(", "), true);
}

fn rule_fields(rule: &CardRule, input: &Map<String, Value>) -> Vec<Value> {
    rule.fields
        .iter()
        .filter_map(|k| {
            Some(json!({"label": k, "value": value_text(input.get(k)?)?, "mono": true}))
        })
        .collect()
}

fn shell_risks(command: &str, cfg: &Permissions, risks: &mut Vec<String>) {
    let extra = cfg
        .risky
        .iter()
        .map(|r| (r.pattern.as_str(), r.label.as_str()));
    for (p, label) in RISKS.into_iter().chain(extra) {
        if !risks.iter().any(|r| r == label) && pattern(p).is_ok_and(|re| re.is_match(command)) {
            risks.push(label.to_string());
        }
    }
}

/// `*` matches any run of characters; everything else is literal.
fn glob(pat: &str, s: &str) -> bool {
    let mut parts = pat.split('*');
    let Some(mut rest) = s.strip_prefix(parts.next().unwrap_or("")) else {
        return false;
    };
    let Some(last) = parts.next_back() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(i) = rest.find(part) else {
            return false;
        };
        rest = &rest[i + part.len()..];
    }
    rest.ends_with(last)
}

/// The host of a URL, without userinfo or port. A backslash ends it, as in browsers.
fn host(url: &str) -> &str {
    let end = url.find(['/', '?', '#', '\\']);
    // "://" only counts as a scheme when nothing before it could end the host.
    let rest = match url.split_once("://") {
        Some((scheme, rest)) if end.is_none_or(|e| e > scheme.len()) => rest,
        _ => url,
    };
    let auth = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or("");
    let end = match auth.find(']') {
        Some(i) if auth.starts_with('[') => i + 1,
        _ => auth.find(':').unwrap_or(auth.len()),
    };
    &auth[..end]
}

fn has_drive(path: &str) -> bool {
    path.as_bytes().get(1) == Some(&b':')
}

/// Whether paths are Windows', going by the folder of the session: it may be on the other computer.
fn windows(cwd: &str) -> bool {
    cwd.contains('\\') || has_drive(cwd)
}

fn absolute(path: &str, windows: bool) -> bool {
    path.starts_with('/') || (windows && (path.starts_with('\\') || has_drive(path)))
}

/// Lexical check (no file system access) that `path`, relative ones taken from `cwd`, stays under `cwd`.
fn inside(path: &str, cwd: &str) -> bool {
    if cwd.is_empty() || path.starts_with('~') {
        return false;
    }
    let windows = windows(cwd);
    let parts = |p: &str| {
        let mut out: Vec<String> = Vec::new();
        for c in p.split(|c| c == '/' || (windows && c == '\\')) {
            match c {
                "" | "." => {}
                ".." => {
                    out.pop();
                }
                c if windows => out.push(c.to_lowercase()),
                c => out.push(c.to_string()),
            }
        }
        out
    };
    let full = if absolute(path, windows) {
        path.to_string()
    } else {
        format!("{cwd}/{path}")
    };
    parts(&full).starts_with(&parts(cwd))
}

/// The files a patch of Codex changes: `Add`, `Update`, `Delete` or `Move`, and the path.
pub(crate) fn patched(patch: &str) -> Vec<(&'static str, &str)> {
    let marks = [("Add", "*** Add File: "), ("Update", "*** Update File: "), ("Delete", "*** Delete File: "), ("Move", "*** Move to: ")];
    patch.lines().filter_map(|l| marks.iter().find_map(|(what, m)| Some((*what, l.trim_start().strip_prefix(m)?.trim())))).filter(|(_, p)| !p.is_empty()).collect()
}

/// What a patch takes out and puts in, over all its files.
fn patch_diff(path: &str, patch: &str) -> Value {
    let (mut removed, mut added, mut more) = (Vec::new(), Vec::new(), false);
    for line in patch.lines() {
        let (side, text) = match line.as_bytes().first() {
            Some(b'-') => (&mut removed, &line[1..]),
            Some(b'+') => (&mut added, &line[1..]),
            _ => continue,
        };
        if side.len() == MAX_DIFF_LINES {
            more = true;
            continue;
        }
        let shown = cut(text, MAX_DIFF_LINE);
        more |= shown.len() > text.len();
        side.push(visible(&shown));
    }
    json!({"path": path, "removed": removed, "added": added, "more": more})
}

fn diff_of(tool: &str, path: &str, input: &Map<String, Value>) -> Value {
    fn get<'a>(m: &'a Map<String, Value>, k: &str) -> &'a str {
        m.get(k).and_then(Value::as_str).unwrap_or("")
    }
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let mut more = false;
    let mut push = |side: &mut Vec<String>, text: &str| {
        if text.is_empty() {
            return;
        }
        for line in text.split('\n') {
            if side.len() == MAX_DIFF_LINES {
                more = true;
                return;
            }
            let shown = cut(line, MAX_DIFF_LINE);
            more |= shown.len() > line.len();
            side.push(visible(&shown));
        }
    };
    match tool {
        "Write" => push(&mut added, get(input, "content")),
        "NotebookEdit" if get(input, "edit_mode") == "delete" => {}
        "NotebookEdit" => push(&mut added, get(input, "new_source")),
        "MultiEdit" => {
            let edits = input.get("edits").and_then(Value::as_array);
            for e in edits.into_iter().flatten().filter_map(Value::as_object) {
                push(&mut removed, get(e, "old_string"));
                push(&mut added, get(e, "new_string"));
            }
        }
        _ => {
            push(&mut removed, get(input, "old_string"));
            push(&mut added, get(input, "new_string"));
        }
    }
    json!({"path": path, "removed": removed, "added": added, "more": more})
}
