use hud_core::agents::Agents;
use hud_core::hook_setup::{hook_beside, install, install_hook_exe, lines, look, on_anywhere, uninstall, uninstall_everywhere, uninstall_hook_exe, Change, Hook, Place};
use std::path::Path;
use serde_json::{json, Value};

const CMD: &str = "\"C:\\hud\\claude-hud-hook.exe\"";

fn read(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn old_settings() -> Value {
    json!({
        "theme": "dark",
        "hooks": {"PermissionRequest": [
            {"matcher": "*", "hooks": [{"type": "command", "command": "python permission_hook.py", "timeout": 120}]},
            {"matcher": "Bash", "hooks": [{"type": "command", "command": "other-tool", "timeout": 5}]}
        ], "Stop": [{"hooks": [{"type": "command", "command": "echo hi"}]}]}
    })
}

#[test]
fn install_replaces_python_hook_and_backs_up() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join(".claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let old = serde_json::to_string_pretty(&old_settings()).unwrap();
    std::fs::write(&settings, &old).unwrap();

    let change = install(&settings, CMD).unwrap();
    assert_eq!(change.removed, ["permission_hook.py"]); // the Python hook was replaced
    let backup = change.backup.expect("backup path");
    assert!(backup.file_name().unwrap().to_string_lossy().starts_with("settings.json.bak-"));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), old);

    let now = read(&settings);
    assert_eq!(now["theme"], "dark");
    assert_eq!(now["hooks"]["Stop"], old_settings()["hooks"]["Stop"]);
    let groups = now["hooks"]["PermissionRequest"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0]["hooks"][0]["command"], "other-tool");
    assert_eq!(groups[1], json!({"matcher": "*", "hooks": [{"type": "command", "command": CMD, "timeout": 120}]}));
    // installing twice keeps a single entry of ours
    assert_eq!(install(&settings, CMD).unwrap().removed, ["claude-hud-hook"]);
    assert_eq!(read(&settings)["hooks"]["PermissionRequest"].as_array().unwrap().len(), 2);
}

#[test]
fn uninstall_removes_only_ours() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    std::fs::write(&settings, old_settings().to_string()).unwrap();
    install(&settings, CMD).unwrap();
    let change = uninstall(&settings).unwrap();
    assert!(change.backup.is_some());
    assert_eq!(change.removed, ["claude-hud-hook"]);
    let now = read(&settings);
    let groups = now["hooks"]["PermissionRequest"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["hooks"][0]["command"], "other-tool");

    // only ours present: PermissionRequest, then hooks, disappear
    std::fs::write(&settings, json!({"a": 1, "hooks": {"PermissionRequest": [
        {"matcher": "*", "hooks": [{"type": "command", "command": "\"x\\claude-hud-hook.exe\""}]}]}}).to_string()).unwrap();
    assert_eq!(uninstall(&settings).unwrap().removed, ["claude-hud-hook"]);
    assert_eq!(read(&settings), json!({"a": 1}));
    std::fs::write(&settings, json!({"hooks": {"Stop": [], "PermissionRequest": [
        {"hooks": [{"command": "permission_hook.py"}]}]}}).to_string()).unwrap();
    assert_eq!(uninstall(&settings).unwrap().removed, ["permission_hook.py"]);
    assert_eq!(read(&settings), json!({"hooks": {"Stop": []}}));
    // nothing of ours: nothing reported
    assert!(uninstall(&settings).unwrap().removed.is_empty());
}

#[test]
fn install_without_settings_file() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join(".claude/settings.json");
    assert_eq!(install(&settings, CMD).unwrap(), Change::default());
    assert_eq!(read(&settings)["hooks"]["PermissionRequest"][0]["hooks"][0]["command"], CMD);
}

#[test]
fn unparsable_settings_is_an_error_and_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    std::fs::write(&settings, "{ nope").unwrap();
    assert!(install(&settings, CMD).is_err());
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{ nope");
}

#[test]
fn install_leaves_no_temp_file_and_valid_json() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    std::fs::write(&settings, old_settings().to_string()).unwrap();
    install(&settings, CMD).unwrap();
    read(&settings); // valid JSON
    let mut names: Vec<String> = std::fs::read_dir(tmp.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0], "settings.json");
    assert!(names[1].starts_with("settings.json.bak-"), "{names:?}");
}

#[test]
fn install_hook_exe_requires_the_exe_and_leaves_settings_alone_without_it() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    std::fs::write(&settings, "{\"a\":1}").unwrap();
    let missing = tmp.path().join("claude-hud-hook");
    let err = install_hook_exe(&settings, &missing).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    assert!(err.to_string().contains("claude-hud-hook"), "{err}");
    assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{\"a\":1}");
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1); // no backup either

    std::fs::write(&missing, "").unwrap();
    install_hook_exe(&settings, &missing).unwrap();
    let hook = read(&settings)["hooks"]["PermissionRequest"][0]["hooks"][0].clone();
    // without Git for Windows, a path in quotes goes to PowerShell, which prints it, and Claude Code refuses every request
    #[cfg(windows)]
    assert_eq!(hook, json!({"type": "command", "command": missing, "args": [], "timeout": 120}));
    #[cfg(not(windows))]
    assert_eq!(hook, json!({"type": "command", "command": format!("\"{}\"", missing.display()), "timeout": 120}));
}

#[cfg(unix)]
#[test]
fn install_keeps_mode_and_symlink() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real.json");
    std::fs::write(&real, "{}").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link = tmp.path().join("settings.json");
    symlink(&real, &link).unwrap();
    install(&link, CMD).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(read(&real)["hooks"]["PermissionRequest"][0]["hooks"][0]["command"], CMD);
    assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn cli_acts_only_when_the_hook_flag_is_the_sole_argument() {
    let cli = |a: &[String]| hud_core::hook_setup::cli(a).map(|(code, said)| {
        assert!(said.contains("must be the only argument"), "{said}");
        code
    });
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    // nothing to do: not a hook invocation
    assert_eq!(cli(&v(&[])), None);
    assert_eq!(cli(&v(&["--dev"])), None);
    // combinations are refused (exit 2) before anything is touched
    assert_eq!(cli(&v(&["--dev", "--install-hook"])), Some(2));
    assert_eq!(cli(&v(&["--uninstall-hook", "--dev"])), Some(2));
    assert_eq!(cli(&v(&["--install-hook", "--bogus"])), Some(2));
    assert_eq!(cli(&v(&["--install-hook", "--uninstall-hook"])), Some(2));
}

#[test]
fn says_whether_the_hook_is_there_and_whose_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let (settings, exe) = (tmp.path().join("settings.json"), tmp.path().join("claude-hud-hook"));
    std::fs::write(&exe, "").unwrap();
    assert_eq!(look(&settings, &exe), Hook::Off);
    install_hook_exe(&settings, &exe).unwrap();
    assert_eq!(look(&settings, &exe), Hook::On);
    // the entry is the one that was shown before
    let shown: Value = serde_json::from_str(&lines(&exe)).unwrap();
    assert_eq!(shown["hooks"]["PermissionRequest"][0], read(&settings)["hooks"]["PermissionRequest"][0]);

    let other = "\"/old/place/claude-hud-hook\"";
    install(&settings, other).unwrap();
    assert_eq!(look(&settings, &exe), Hook::Other(other.into()));
    std::fs::write(&settings, old_settings().to_string()).unwrap();
    assert_eq!(look(&settings, &exe), Hook::Other("python permission_hook.py".into()));
    uninstall(&settings).unwrap();
    assert_eq!(look(&settings, &exe), Hook::Off, "other people's hooks are not ours");
    for broken in ["{", "[]", r#"{"hooks": 1}"#, r#"{"hooks": {"PermissionRequest": {}}}"#] {
        std::fs::write(&settings, broken).unwrap();
        assert!(matches!(look(&settings, &exe), Hook::Broken(_)), "{broken}");
    }
}

#[test]
fn hooks_that_share_our_entry_stay() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    let audit = json!({"type": "command", "command": "audit"});
    let ours = json!({"type": "command", "command": CMD, "timeout": 120});
    std::fs::write(&settings, json!({"hooks": {"PermissionRequest": [{"matcher": "Bash", "hooks": [ours, audit]}]}}).to_string()).unwrap();
    assert_eq!(uninstall(&settings).unwrap().removed, ["claude-hud-hook"]);
    assert_eq!(read(&settings), json!({"hooks": {"PermissionRequest": [{"matcher": "Bash", "hooks": [audit]}]}}));
}

#[test]
fn every_change_has_its_own_copy_of_what_was_there() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    std::fs::write(&settings, "{\"a\":1}").unwrap();
    let copies: Vec<_> = (0..3).flat_map(|_| [install(&settings, CMD), uninstall(&settings)]).map(|c| c.unwrap().backup.unwrap()).collect();
    assert_eq!(copies.iter().collect::<std::collections::HashSet<_>>().len(), 6);
    assert_eq!(std::fs::read_to_string(&copies[0]).unwrap(), "{\"a\":1}");
}

#[test]
fn a_file_that_may_not_be_written_stays_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let mut may = std::fs::metadata(&settings).unwrap().permissions();
    may.set_readonly(true);
    std::fs::set_permissions(&settings, may.clone()).unwrap();
    assert!(install(&settings, CMD).unwrap_err().to_string().contains("read-only"));
    assert_eq!(look(&settings, Path::new("/x/claude-hud-hook")), Hook::Broken("settings.json is read-only".into()), "said before the click");
    assert_eq!((std::fs::read_to_string(&settings).unwrap().as_str(), std::fs::read_dir(tmp.path()).unwrap().count()), ("{}", 1));
    #[allow(clippy::permissions_set_readonly_false)] // so that the folder can be removed on Windows
    may.set_readonly(false);
    std::fs::set_permissions(&settings, may).unwrap();
}

#[test]
fn taking_out_what_was_never_there_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(uninstall(&tmp.path().join("settings.json")).unwrap(), Change::default());
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn a_program_that_is_removed_takes_out_only_its_own_hook() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    let exe = tmp.path().join("a b").join("claude-hud-hook");
    let theirs = json!({"hooks": [{"command": "\"/other/claude-hud-hook\""}]});
    let of = |groups: Value| json!({"model": "opus", "hooks": {"PermissionRequest": groups}}).to_string();
    std::fs::write(&settings, of(json!([theirs, {"hooks": [{"command": format!("\"{}\"", exe.display())}]}]))).unwrap();
    assert!(uninstall_hook_exe(&settings, &exe).unwrap().backup.is_some());
    assert_eq!(read(&settings), serde_json::from_str::<Value>(&of(json!([theirs]))).unwrap());
    let files = std::fs::read_dir(tmp.path()).unwrap().count();
    assert_eq!(uninstall_hook_exe(&settings, &exe).unwrap(), Change::default(), "nothing left to take out");
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), files);
}

#[test]
fn a_hook_of_this_program_counts_in_the_form_of_every_system() {
    let tmp = tempfile::tempdir().unwrap();
    let (settings, exe) = (tmp.path().join("settings.json"), tmp.path().join("a b").join("claude-hud-hook"));
    let (plain, quoted) = (exe.display().to_string(), format!("\"{}\"", exe.display()));
    let write = |hook: &Value| std::fs::write(&settings, json!({"model": "opus", "hooks": {"PermissionRequest": [{"hooks": [hook]}]}}).to_string()).unwrap();
    for ours in [json!({"command": quoted, "timeout": 60}), json!({"command": plain, "args": []})] {
        write(&ours);
        assert_eq!(look(&settings, &exe), Hook::On, "{ours}");
        assert_eq!(uninstall_hook_exe(&settings, &exe).unwrap().removed, ["claude-hud-hook"], "{ours}");
        assert_eq!(read(&settings), json!({"model": "opus"}));
        write(&ours);
        assert_eq!(uninstall(&settings).unwrap().removed, ["claude-hud-hook"], "{ours}");
        assert_eq!(read(&settings), json!({"model": "opus"}));
    }
    // anything else is not what this program writes
    for (command, args) in [(&plain, None), (&quoted, Some(json!([]))), (&plain, Some(json!(["x"])))] {
        let mut hook = json!({"command": command});
        if let Some(args) = args {
            hook["args"] = args;
        }
        write(&hook);
        assert_eq!(look(&settings, &exe), Hook::Other(command.clone()), "{hook}");
    }
}

/// The one before it was called HUD wrote another name; what only contains the letters is somebody else's.
#[test]
fn both_names_of_the_hook_are_ours_and_no_other() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = tmp.path().join("settings.json");
    let of = |command: &str| json!({"hooks": {"PermissionRequest": [{"hooks": [{"command": command}]}]}});
    for (name, commands) in [
        ("hud-hook", ["hud-hook", "\"/a b/hud-hook\"", "C:\\a b\\hud-hook.exe", "\"/claude-hud/hud-hook\" --agent codex", "'/a/hud-hook'"]),
        ("claude-hud-hook", ["claude-hud-hook", "\"/a b/claude-hud-hook\"", "C:\\Claude HUD\\claude-hud-hook.exe", "/x/claude-hud-hook --flag", "'/a/claude-hud-hook'"]),
    ] {
        for ours in commands {
            std::fs::write(&settings, of(ours).to_string()).unwrap();
            assert_eq!(look(&settings, Path::new("/new/hud-hook")), Hook::Other(ours.into()));
            assert_eq!(uninstall(&settings).unwrap().removed, [name], "{ours}");
        }
    }
    for theirs in ["/x/my-hud-hook", "hud-hooks", "/x/hud-hook.py", "/x/hud-hook/run.sh", "C:\\hud-hook\\run.exe", "/x/not-claude-hud-hook", "claude-hud-hook-log", "echo ahud-hook"] {
        std::fs::write(&settings, of(theirs).to_string()).unwrap();
        assert_eq!(look(&settings, Path::new("/new/hud-hook")), Hook::Off, "{theirs}");
        install(&settings, "\"/new/hud-hook\"").unwrap();
        assert_eq!(uninstall(&settings).unwrap().removed, ["hud-hook"], "{theirs}");
        assert_eq!(read(&settings), of(theirs));
    }
}

#[test]
fn the_hook_beside_a_program_has_the_name_that_goes_with_it() {
    let end = std::env::consts::EXE_SUFFIX;
    for (program, hook) in [("hud-app", "hud-hook"), ("hud-headless", "hud-hook"), ("claude-hud", "claude-hud-hook"), ("Claude-HUD-headless", "claude-hud-hook")] {
        assert_eq!(hook_beside(&Path::new("/a").join(format!("{program}{end}"))), Path::new("/a").join(format!("{hook}{end}")), "{program}");
    }
}

#[test]
fn an_empty_file_and_a_byte_order_mark_are_no_obstacle() {
    let tmp = tempfile::tempdir().unwrap();
    let (settings, exe) = (tmp.path().join("settings.json"), tmp.path().join("claude-hud-hook"));
    std::fs::write(&exe, "").unwrap();
    for (text, left) in [("", json!({})), (" \n", json!({})), ("\u{feff}", json!({})), ("\u{feff}{\"model\": \"opus\"}", json!({"model": "opus"}))] {
        std::fs::write(&settings, text).unwrap();
        assert_eq!(look(&settings, &exe), Hook::Off, "{text:?}");
        let copy = install_hook_exe(&settings, &exe).unwrap().backup.unwrap();
        assert_eq!(std::fs::read_to_string(copy).unwrap(), text, "the copy is what was there");
        assert_eq!(look(&settings, &exe), Hook::On, "{text:?}");
        let with = std::fs::read_to_string(&settings).unwrap();
        std::fs::write(&settings, format!("\u{feff}{with}")).unwrap(); // an editor put it back
        assert_eq!(uninstall_hook_exe(&settings, &exe).unwrap().removed, ["claude-hud-hook"], "{text:?}");
        assert_eq!(read(&settings), left);
    }
}

#[test]
fn a_file_without_our_hook_has_nothing_to_take_out_whatever_it_says() {
    let tmp = tempfile::tempdir().unwrap();
    let (settings, exe) = (tmp.path().join("settings.json"), Path::new("/x/claude-hud-hook"));
    for text in ["", "{ nope", "// mine\n{\"model\": \"opus\"}", "[]"] {
        std::fs::write(&settings, text).unwrap();
        assert_eq!(uninstall(&settings).unwrap(), Change::default(), "{text:?}");
        assert_eq!(uninstall_hook_exe(&settings, exe).unwrap(), Change::default(), "{text:?}");
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);
    }
    std::fs::write(&settings, "{ nope claude-hud-hook").unwrap();
    assert!(uninstall(&settings).is_err() && uninstall_hook_exe(&settings, exe).is_err(), "it may still be asked");
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1, "nothing was written");
}

#[test]
fn codex_gets_its_own_hook_beside_those_of_others() {
    let home = tempfile::tempdir().unwrap();
    let agents = Agents::default();
    let place = Place::of(agents.find("codex").unwrap(), home.path()).unwrap();
    assert_eq!(place.file, home.path().join(".codex").join("hooks.json"));
    let exe = home.path().join("a b").join("claude-hud-hook");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "").unwrap();
    std::fs::create_dir_all(place.file.parent().unwrap()).unwrap();
    let theirs = json!({"hooks": {"PermissionRequest": [{"matcher": "", "hooks": [{"type": "command", "command": "cmux"}]}], "Stop": [{"hooks": []}]}});
    std::fs::write(&place.file, theirs.to_string()).unwrap();

    let change = place.install(&exe).unwrap();
    assert!(change.backup.unwrap().file_name().unwrap().to_string_lossy().starts_with("hooks.json.bak-"));
    assert_eq!(place.look(&exe), Hook::On);
    let now = read(&place.file);
    let ours = now["hooks"]["PermissionRequest"][1]["hooks"][0]["command"].as_str().unwrap();
    assert!(ours.contains(&format!("\"{}\" --agent codex", exe.display())), "{ours}");
    let shown: Value = serde_json::from_str(&place.lines(&exe)).unwrap();
    assert_eq!(shown["hooks"]["PermissionRequest"][0], now["hooks"]["PermissionRequest"][1]);
    assert_eq!(place.uninstall_exe(&exe).unwrap().removed, ["claude-hud-hook"]);
    assert_eq!(read(&place.file), theirs);

    // copied over from Claude Code's settings, it does not say who calls
    install(&place.file, &format!("\"{}\"", exe.display())).unwrap();
    assert!(matches!(place.look(&exe), Hook::Other(_)));
    place.uninstall().unwrap();
    std::fs::write(&place.file, "{").unwrap();
    assert!(matches!(place.look(&exe), Hook::Broken(why) if why.starts_with("hooks.json is not valid JSON")));
    assert!(Place::of(agents.find("antigravity").unwrap(), home.path()).is_none());
}

#[test]
fn removing_the_program_takes_its_hooks_out_everywhere() {
    let home = tempfile::tempdir().unwrap();
    let exe = home.path().join("claude-hud-hook");
    std::fs::write(&exe, "").unwrap();
    let agents = Agents::default();
    let places = ["claude", "codex", "opencode"].map(|id| Place::of(agents.find(id).unwrap(), home.path()).unwrap());
    places.iter().for_each(|p| drop(p.install(&exe).unwrap()));
    places[0].uninstall_exe(&exe).unwrap();
    assert!(on_anywhere(home.path(), &exe), "Codex alone is enough");
    // one that cannot be read is named, and the others are done all the same
    std::fs::write(&places[0].file, "{ claude-hud-hook").unwrap();
    let said = uninstall_everywhere(home.path(), &exe).unwrap_err();
    assert!(said.starts_with("Claude: settings.json is not valid JSON"), "{said}");
    assert_eq!((places[1].look(&exe), places[2].look(&exe)), (Hook::Off, Hook::Off));
    std::fs::write(&places[0].file, "{}").unwrap();
    assert!(!on_anywhere(home.path(), &exe));
    assert_eq!(uninstall_everywhere(home.path(), &exe), Ok(()));
}

#[test]
fn opencode_gets_a_plug_in_that_starts_the_hook() {
    let home = tempfile::tempdir().unwrap();
    let place = Place::of(Agents::default().find("opencode").unwrap(), home.path()).unwrap();
    assert_eq!(place.file, [".config", "opencode", "plugins", "hud.js"].iter().fold(home.path().to_path_buf(), |d, n| d.join(n)));
    // a name that is no harm in quotes must not be one in the plug-in either
    let exe = home.path().join("a 'b' $x").join("hud-hook");
    assert_eq!(place.look(&exe), Hook::Off);
    assert_eq!(place.uninstall().unwrap(), Change::default());
    assert!(place.install(&exe).is_err(), "no such program");
    assert!(!place.file.exists());
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "").unwrap();

    assert_eq!(place.install(&exe).unwrap(), Change::default());
    let text = std::fs::read_to_string(&place.file).unwrap();
    assert_eq!(text, place.lines(&exe));
    assert!(text.contains(&format!("const HOOK = {};", json!(exe.display().to_string()))), "{text}");
    assert_eq!(place.look(&exe), Hook::On);

    // another HUD's: named by its program, and left alone by one that takes out only its own
    let other = home.path().join("claude-hud-hook");
    assert_eq!(place.look(&other), Hook::Other(exe.display().to_string()));
    assert_eq!(place.uninstall_exe(&other).unwrap(), Change::default());
    // one that somebody made their own is theirs
    let changed = text.replace("AGAIN_MS = 60_000", "AGAIN_MS = 30_000");
    std::fs::write(&place.file, &changed).unwrap();
    assert!(matches!(place.look(&exe), Hook::Broken(why) if why == "hud.js is not the HUD's, or was changed by hand"));
    assert!(place.install(&exe).is_err());
    assert_eq!(place.uninstall().unwrap(), Change::default());
    assert_eq!(std::fs::read_to_string(&place.file).unwrap(), changed);
    std::fs::write(&place.file, &text).unwrap();
    assert_eq!(place.install(&exe).unwrap().removed, ["hud-hook"]);
    assert_eq!(place.look(&exe), Hook::On);
    assert_eq!(place.uninstall_exe(&exe).unwrap().removed, ["hud-hook"]);
    assert_eq!((place.look(&exe), place.file.exists()), (Hook::Off, false));
}

#[test]
fn a_file_of_somebody_else_in_the_plug_ins_place_stays() {
    let home = tempfile::tempdir().unwrap();
    let place = Place::of(Agents::default().find("opencode").unwrap(), home.path()).unwrap();
    let exe = home.path().join("hud-hook");
    std::fs::write(&exe, "").unwrap();
    std::fs::create_dir_all(place.file.parent().unwrap()).unwrap();
    let theirs = "// starts hud-hook\nexport const Mine = async () => ({})\n";
    std::fs::write(&place.file, theirs).unwrap();
    assert!(matches!(place.look(&exe), Hook::Broken(why) if why == "hud.js is not the HUD's, or was changed by hand"));
    assert!(place.install(&exe).is_err());
    assert_eq!(place.uninstall().unwrap(), Change::default());
    assert_eq!(place.uninstall_exe(&exe).unwrap(), Change::default());
    assert_eq!(std::fs::read_to_string(&place.file).unwrap(), theirs);
}

#[test]
fn qwen_code_gets_its_hooks_beside_its_other_settings() {
    let home = tempfile::tempdir().unwrap();
    let place = Place::of(Agents::default().find("qwen").unwrap(), home.path()).unwrap();
    assert_eq!(place.file, home.path().join(".qwen").join("settings.json"));
    let exe = home.path().join("hud-hook");
    std::fs::write(&exe, "").unwrap();
    place.install(&exe).unwrap();
    let now = read(&place.file);
    for event in ["PermissionRequest", "Notification", "Stop", "SubagentStart", "SubagentStop", "SessionEnd"] {
        assert!(now["hooks"][event][0]["hooks"][0]["command"].as_str().unwrap().contains("--agent qwen"), "{event}");
    }
    assert_eq!(place.look(&exe), Hook::On);
}
