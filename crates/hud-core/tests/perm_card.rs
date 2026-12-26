mod support;

use hud_core::config::{CardRule, Permissions, RiskRule};
use hud_core::perm_card::{bad_patterns, card};
use serde_json::{json, Value};

#[test]
fn golden_cards() {
    let text = include_str!("../../../tests/golden/perm_cards.json");
    let cases: Vec<Value> = serde_json::from_str(text).unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let got = card(&c["payload"], &Permissions::default());
        assert!(support::json_eq(&got, &c["card"]), "{}: {got:#}", c["name"]);
    }
}

fn risky(pattern: &str, label: &str) -> RiskRule {
    RiskRule {
        pattern: pattern.into(),
        label: label.into(),
    }
}

#[test]
fn config_cards_override_and_keep_shell_warnings() {
    let cfg = Permissions {
        cards: vec![
            CardRule {
                tool: "mcp__db__*".into(),
                kind: "shell".into(),
                title: Some("Query".into()),
                fields: vec!["sql".into()],
            },
            CardRule {
                tool: "Bash".into(),
                kind: "generic".into(),
                title: None,
                fields: vec!["absent".into()],
            },
        ],
        ..Default::default()
    };
    let p = json!({"tool_name": "mcp__db__run", "tool_input": {"sql": "select 1", "x": 2}});
    let c = card(&p, &cfg);
    assert_eq!(
        (c["kind"].as_str(), c["title"].as_str()),
        (Some("shell"), Some("Query"))
    );
    assert_eq!(
        c["fields"],
        json!([{"label": "sql", "value": "select 1", "mono": true}])
    );
    let p = json!({"tool_name": "Bash", "tool_input": {"command": "sudo ls"}});
    let c = card(&p, &cfg);
    assert_eq!(c["kind"], "generic");
    assert_eq!(c["fields"][0]["label"], "Command");
    assert_eq!(c["risks"], json!(["Runs as administrator (sudo)"]));
}

#[test]
fn config_risks_are_added_once_and_bad_ones_skipped() {
    let cfg = Permissions {
        risky: vec![
            risky("(", "Broken"),
            risky("TERRAFORM apply", "Changes infrastructure"),
            risky("apply", "Changes infrastructure"),
        ],
        ..Default::default()
    };
    let p = json!({"tool_name": "Bash", "tool_input": {"command": "terraform apply"}});
    assert_eq!(card(&p, &cfg)["risks"], json!(["Changes infrastructure"]));
    assert_eq!(bad_patterns(&cfg), vec!["(".to_string()]);
}

#[test]
fn outside_project_and_url_host_are_not_fooled() {
    let cfg = Permissions::default();
    for (path, outside) in [
        ("src/a.rs", false),
        ("../x", true),
        ("/work/app/../x", true),
        ("/work/apple/x", true),
        ("~/x", true),
    ] {
        let p =
            json!({"tool_name": "Write", "cwd": "/work/app", "tool_input": {"file_path": path}});
        let flagged = !card(&p, &cfg)["risks"].as_array().unwrap().is_empty();
        assert_eq!(flagged, outside, "{path}");
    }
    for url in [
        "https://evil.test\\@docs.rs/x",
        "https://docs.rs@evil.test:443/x",
        "evil.test?u=https://docs.rs",
    ] {
        let p = json!({"tool_name": "WebFetch", "tool_input": {"url": url}});
        assert_eq!(card(&p, &cfg)["fields"][0]["value"], "evil.test", "{url}");
    }
}

#[test]
fn long_diffs_are_cut() {
    let edits = json!([
        {"old_string": "a\n".repeat(30), "new_string": "b"},
        {"old_string": "c\n".repeat(30), "new_string": "d"}
    ]);
    let p = json!({"tool_name": "MultiEdit", "cwd": "/w", "tool_input": {"file_path": "/w/a", "edits": edits}});
    let c = card(&p, &Permissions::default());
    assert_eq!(c["diff"]["removed"].as_array().unwrap().len(), 40);
    assert_eq!(c["diff"]["added"], json!(["b", "d"]));
    assert_eq!(c["diff"]["more"], true);
}

fn shown(tool: &str, input: Value) -> Value {
    card(&json!({"tool_name": tool, "cwd": "/w", "tool_input": input}), &Permissions::default())
}

/// The value under `label`; null when the card does not have it.
fn field(card: &Value, label: &str) -> Value {
    card["fields"].as_array().unwrap().iter().find(|f| f["label"] == label).map_or(Value::Null, |f| f["value"].clone())
}

#[test]
fn a_command_outside_the_sandbox_says_so() {
    let risks = |outside: Value| shown("Bash", json!({"command": "sudo ls", "dangerouslyDisableSandbox": outside}))["risks"].clone();
    assert_eq!(risks(json!(true)), json!(["Runs outside the sandbox", "Runs as administrator (sudo)"]));
    assert_eq!(risks(json!(false)), json!(["Runs as administrator (sudo)"]));
}

#[test]
fn a_watched_command_is_shown_like_any_command() {
    let command = format!("sudo tail -f {}", "a".repeat(300));
    let c = shown("Monitor", json!({"description": "Errors", "persistent": true, "command": command}));
    assert_eq!((&c["kind"], field(&c, "Command")), (&json!("shell"), json!(command)));
    assert_eq!(c["risks"], json!(["Runs as administrator (sudo)"]));
    let c = shown("Monitor", json!({"description": "Errors", "ws": {"url": "wss://a.test"}}));
    assert_eq!((&c["title"], field(&c, "ws")), (&json!("Use Monitor"), json!(r#"{"url":"wss://a.test"}"#)));
}

#[test]
fn inputs_without_room_are_named() {
    let inputs = |n: usize| Value::Object((1..=n).map(|i| (format!("k{i}"), json!(i))).collect());
    for tool in ["mcp__db__run", "Odd"] {
        assert_eq!(shown(tool, inputs(8))["fields"].as_array().unwrap().last(), Some(&json!({"label": "Not shown", "value": "k7, k8", "mono": true})), "{tool}");
        assert_eq!(field(&shown(tool, inputs(6)), "Not shown"), Value::Null, "{tool}");
    }
}

#[test]
fn a_notebook_card_says_what_happens_to_which_cell() {
    let cell = |mode: &str| shown("NotebookEdit", json!({"notebook_path": "/w/n.ipynb", "cell_id": "c3", "new_source": "x = 1", "edit_mode": mode}));
    let (delete, insert, replace) = (cell("delete"), cell("insert"), cell("replace"));
    assert_eq!((&delete["title"], field(&delete, "Cell"), &delete["diff"]["added"]), (&json!("Delete a notebook cell"), json!("c3"), &json!([])));
    assert_eq!((&insert["title"], field(&insert, "After cell"), &insert["diff"]["added"]), (&json!("Insert a notebook cell"), json!("c3"), &json!(["x = 1"])));
    assert_eq!((&replace["title"], field(&replace, "Cell"), &replace["diff"]["added"]), (&json!("Edit a notebook"), json!("c3"), &json!(["x = 1"])));
}

#[test]
fn an_edit_of_every_place_says_so() {
    let place = |all: bool| field(&shown("Edit", json!({"file_path": "/w/a", "old_string": "a", "new_string": "b", "replace_all": all})), "Where");
    assert_eq!((place(true), place(false)), (json!("Every place in the file"), Value::Null));
}

#[test]
fn characters_that_cannot_be_seen_are_written_out() {
    let c = shown("Bash", json!({"command": "git push ma\u{200b}in # \u{202e}\u{7}\r\n\tمی\u{200c}خواهم 👩\u{200d}🚀"}));
    assert_eq!(field(&c, "Command"), "git push ma\\u{200b}in # \\u{202e}\\u{7}\\u{d}\n\tمی\u{200c}خواهم 👩\u{200d}🚀");
    assert_eq!(field(&shown("Odd", json!({"k": "a\u{2066}b"})), "k"), "a\\u{2066}b");
    let c = shown("Write", json!({"file_path": "/w/a", "content": "one\n// two\u{2028}three\u{e0041}"}));
    assert_eq!((&c["diff"]["added"], &c["diff"]["more"]), (&json!(["one", "// two\\u{2028}three\\u{e0041}"]), &json!(false)));
    let rule = json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "ls\u{feff}:*"}], "behavior": "allow", "destination": "session"});
    let c = card(&json!({"tool_name": "Bash", "permission_suggestions": [rule]}), &Permissions::default());
    assert_eq!(c["always"][0]["label"], "Always allow Bash(ls\\u{feff}:*)");
}

#[test]
fn a_patch_of_codex_shows_its_files_and_lines() {
    let patch = "*** Begin Patch\n*** Update File: src/a.rs\n@@ fn x()\n-old\n+new\n same\n*** Delete File: b.txt\n*** Add File: /etc/c\n+one\n+two\n*** End Patch";
    let c = card(&json!({"hud_agent": "codex", "tool_name": "apply_patch", "tool_input": {"command": patch}, "cwd": "/w"}), &Permissions::default());
    assert_eq!((&c["kind"], &c["title"]), (&json!("edit"), &json!("Change 3 files")));
    let files: Vec<&str> = c["fields"].as_array().unwrap().iter().map(|f| f["value"].as_str().unwrap()).collect();
    assert_eq!(files, ["src/a.rs", "b.txt", "/etc/c"]);
    assert_eq!(c["risks"], json!(["Outside the project folder", "Deletes files"]));
    assert_eq!((&c["diff"]["removed"], &c["diff"]["added"]), (&json!(["old"]), &json!(["new", "one", "two"])));
    let odd = card(&json!({"tool_name": "apply_patch", "tool_input": {"command": "no patch"}, "cwd": "/w"}), &Permissions::default());
    assert_eq!(odd["kind"], "generic", "never an empty card");
}

#[test]
fn a_step_out_of_the_project_folder_shows_where_to_and_what_for() {
    let of = |input: Value| card(&json!({"hud_agent": "opencode", "tool_name": "external_directory", "tool_input": input, "cwd": "/w"}), &Permissions::default());
    let c = of(json!({"command": "rm -r /etc/x", "directories": ["/etc", "/srv"]}));
    assert_eq!((&c["kind"], &c["title"]), (&json!("shell"), &json!("Reach outside the project folder")));
    let shown: Vec<_> = c["fields"].as_array().unwrap().iter().map(|f| (f["label"].as_str().unwrap(), f["value"].as_str().unwrap())).collect();
    assert_eq!(shown, [("Command", "rm -r /etc/x"), ("Folder", "/etc"), ("Folder", "/srv")]);
    // OpenCode asks for the folder only, and then runs the command
    assert_eq!(c["risks"], json!(["Outside the project folder", "Deletes files (rm)"]));
    let c = of(json!({"file_path": "/etc/hosts", "directories": ["/etc"]}));
    assert_eq!((&c["kind"], &c["fields"][0]["value"], &c["fields"][1]["value"]), (&json!("generic"), &json!("/etc/hosts"), &json!("/etc")));
    // never a blank card
    assert_eq!(of(json!({"odd": 1}))["fields"][0], json!({"label": "odd", "value": "1", "mono": true}));
    let again = card(&json!({"tool_name": "doom_loop", "tool_input": {"tool": "bash", "input": {"command": "ls"}}}), &Permissions::default());
    assert_eq!((&again["title"], &again["fields"][1]["value"]), (&json!("Repeat the same step once more"), &json!(r#"{"command":"ls"}"#)));
}

#[test]
fn a_command_that_runs_elsewhere_says_where() {
    let of = |input: Value| card(&json!({"hud_agent": "qwen", "tool_name": "Bash", "tool_input": input, "cwd": "/w/site"}), &Permissions::default());
    let folder = |c: &Value| c["fields"].as_array().unwrap().iter().find(|f| f["label"] == "Folder").unwrap()["value"].clone();
    let c = of(json!({"command": "ls"}));
    assert_eq!((folder(&c), &c["risks"]), (json!("/w/site"), &json!([])));
    // OpenCode's name for it, and Qwen Code's
    for key in ["workdir", "directory"] {
        let c = of(json!({"command": "ls", key: "/etc"}));
        assert_eq!((folder(&c), &c["risks"]), (json!("/etc"), &json!(["Outside the project folder"])), "{key}");
        let c = of(json!({"command": "ls", key: "sub"}));
        assert_eq!((folder(&c), &c["risks"]), (json!("/w/site/sub"), &json!([])), "{key}");
    }
}

#[test]
fn an_edit_says_at_which_line_when_the_agent_does() {
    let c = card(&json!({"tool_name": "Edit", "tool_input": {"file_path": "/w/a", "old_string": "a", "new_string": "b", "where": "Line 80"}, "cwd": "/w"}), &Permissions::default());
    assert_eq!(c["fields"][1], json!({"label": "Where", "value": "Line 80", "mono": false}));
    let c = card(&json!({"tool_name": "Edit", "tool_input": {"file_path": "/w/a", "changes": "@@ -1 +1 @@\n-a\n+b\n"}, "cwd": "/w"}), &Permissions::default());
    assert_eq!(c["fields"][1], json!({"label": "Changes", "value": "@@ -1 +1 @@\n-a\n+b\n", "mono": true}));
}
