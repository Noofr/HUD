//! Continuing another machine's session: command recipes, quoting, config and the API routes.

use async_trait::async_trait;
use hud_core::agents::{Agents, Cli};
use hud_core::api::{router, AppState, PeerView, Peers};
use hud_core::broker::Broker;
use hud_core::config::{Config, Editor, Launch, Mode, Paths, Term};
use hud_core::features::{all, Parts};
use hud_core::features::launch::{apply_settings, custom_argv, found, msvc_escape, ps_quote, resume_remote, Launcher, Os, Remote};
use hud_core::tracker::Tracker;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

const SID: &str = "0a1b2c3d-1111-2222-3333-444455556666";

const CODEX: &str = "cccccccc-1111-2222-3333-444455556666";

fn claude() -> Cli {
    Agents::default().find("claude").unwrap().cli(SID).unwrap()
}
const UNIX: &str = "/home/me/it's a \"$x\" ;`y` & z";
const WIN: &str = r"C:\code\a & 'b' $c;`d`";

#[derive(Default)]
struct Fake {
    found: Vec<String>,
    ran: Mutex<Vec<Vec<String>>>,
    /// What `run` prints.
    output: String,
}

impl Launcher for Fake {
    fn which(&self, name: &str) -> Option<PathBuf> {
        self.found.iter().any(|f| f == name).then(|| format!("/bin/{name}").into())
    }
    fn spawn(&self, cmd: &[String], _: &Path) -> io::Result<()> {
        self.ran.lock().unwrap().push(cmd.to_vec());
        Ok(())
    }
    fn open(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
    fn run(&self, cmd: &[String]) -> io::Result<String> {
        self.ran.lock().unwrap().push(cmd.to_vec());
        Ok(self.output.clone())
    }
}

fn having(names: &[&str]) -> Fake {
    Fake {
        found: names.iter().map(|n| n.to_string()).collect(),
        output: "Created workspace x (ws-12ab)".into(),
        ..Fake::default()
    }
}

fn cmds(f: &Fake) -> Vec<Vec<String>> {
    f.ran.lock().unwrap().drain(..).collect()
}

fn go(cwd: &str, mode: Mode, terminal: Term, editor: Editor, os: Os, f: &Fake) -> Vec<Vec<String>> {
    let cfg = Launch { mode, terminal, editor, ..Launch::default() };
    resume_remote(&Remote::new("pc", &claude(), cwd).unwrap(), &cfg, os, f).unwrap();
    cmds(f)
}

fn term(cwd: &str, t: Term, os: Os) -> Vec<Vec<String>> {
    go(cwd, Mode::Terminal, t, Editor::Vscode, os, &having(&["cmux", "wmux", "wt", "osascript"]))
}

#[test]
fn remote_command_for_each_owner() {
    let unix = Remote::new("pc", &claude(), "/p/x y").unwrap().command();
    assert_eq!(unix, format!(r#"exec "$SHELL" -lc 'cd '\''/p/x y'\'' && claude --resume {SID}'"#));
    let win = Remote::new("pc", &claude(), WIN).unwrap().command();
    assert_eq!(win, format!(r#"cd /d "{WIN}" && claude --resume {SID}"#));
}

#[test]
fn terminal_recipes_for_each_owner() {
    for cwd in [UNIX, WIN] {
        let remote = Remote::new("pc", &claude(), cwd).unwrap().command();
        let line = format!("ssh -t pc '{}'", remote.replace('\'', r"'\''"));
        let name = cwd.rsplit(['/', '\\']).next().unwrap();

        let c = term(cwd, Term::Cmux, Os::Mac);
        assert_eq!(c, [["/bin/cmux", "new-workspace", "--name", name, "--command", &line].map(String::from)]);

        let c = term(cwd, Term::Wmux, Os::Windows);
        assert_eq!(c[0], ["/bin/wmux", "new-workspace", "--name", name]);
        assert_eq!(c[1], ["/bin/wmux", "focus-workspace", "ws-12ab"]);
        assert_eq!(c[2][..2], ["/bin/wmux", "send"]);
        assert_eq!(c[2][3..], ["--submit", "--active"]);
        let inner = ps_quote(&msvc_escape(&remote));
        assert_eq!(c[2][2], format!("& {{ $PSNativeCommandArgumentPassing='Legacy'; ssh -t 'pc' {inner} }}"));

        let c = term(cwd, Term::Wt, Os::Windows);
        assert_eq!(c[0][..5], ["/bin/wt", "new-tab", "ssh", "-t", "pc"]);
        assert_eq!(c[0].len(), 6);
        // every `;` and `"` is escaped for wt and for ssh's own argument parsing
        let sent = &c[0][5];
        assert_eq!(sent.matches(';').count(), sent.matches("\\;").count());
        assert_eq!(sent.matches('"').count(), sent.matches("\\\"").count());
        assert_eq!(sent.replace("\\;", ";").replace("\\\"", "\""), remote);

        let c = term(cwd, Term::Terminal, Os::Mac);
        assert_eq!(c[0][..2], ["/bin/osascript", "-e"]);
        let quoted = line.replace('\\', "\\\\").replace('"', "\\\"");
        assert_eq!(c[0][2], format!("tell application \"Terminal\" to do script \"{quoted}\""));
    }
}

#[test]
fn auto_picks_by_os_and_path() {
    let auto = |os, names: &[&str]| go("/p", Mode::Terminal, Term::Auto, Editor::Vscode, os, &having(names))[0][0].clone();
    assert_eq!(auto(Os::Mac, &["cmux", "wmux", "osascript"]), "/bin/cmux");
    assert_eq!(auto(Os::Mac, &["osascript"]), "/bin/osascript");
    assert_eq!(auto(Os::Windows, &["cmux", "wmux", "wt"]), "/bin/wmux");
    assert_eq!(auto(Os::Windows, &["wt"]), "/bin/wt");
    assert_eq!(auto(Os::Other, &["cmux", "wt"]), "ssh");
}

#[test]
fn missing_app_or_workspace_id_is_an_error() {
    let mut f = having(&["wmux"]);
    f.output = "error".into();
    let r = Remote::new("pc", &claude(), "/p").unwrap();
    let cfg = Launch { terminal: Term::Wmux, ..Launch::default() };
    assert!(resume_remote(&r, &cfg, Os::Windows, &f).is_err());
    assert_eq!(cmds(&f).len(), 1, "nothing may be typed");
    let cfg = Launch { terminal: Term::Cmux, ..Launch::default() };
    assert_eq!(resume_remote(&r, &cfg, Os::Mac, &f), Err("`cmux` was not found on this machine".into()));
}

#[test]
fn editor_recipes_for_each_owner() {
    let edit = |cwd, e| go(cwd, Mode::Editor, Term::Auto, e, Os::Mac, &having(&["code", "cursor", "zed"])).remove(0);
    for cwd in [UNIX, WIN] {
        assert_eq!(edit(cwd, Editor::Vscode), ["/bin/code", "--remote", "ssh-remote+pc", cwd]);
        assert_eq!(edit(cwd, Editor::Cursor), ["/bin/cursor", "--remote", "ssh-remote+pc", cwd]);
    }
    assert_eq!(edit("/p/a b#?", Editor::Zed), ["/bin/zed", "ssh://pc/p/a%20b%23%3F"]);
    assert_eq!(edit(r"C:\p\x", Editor::Zed), ["/bin/zed", "ssh://pc/C:/p/x"]);
}

#[test]
fn bad_id_alias_or_folder_is_refused() {
    let long = "a".repeat(65);
    for alias in ["", "a b", "a;b", "$(x)", "-Jevil.com", "a'b", &long] {
        assert!(Remote::new(alias, &claude(), "/p").is_err(), "{alias}");
    }
    assert!(Remote::new("me@pc.local", &claude(), "/p").is_ok());
    for id in ["", "short", "0a1b2c3d;rm -rf", "$(reboot)$(reboot)"] {
        assert!(Agents::default().find("claude").unwrap().cli(id).is_none(), "{id}");
    }
    for cwd in ["", "relative", "-x", "/p\nrm", r#"C:\a" & calc & ""#, r"C:\%PATH%", r"\\server\share"] {
        assert!(Remote::new("pc", &claude(), cwd).is_err(), "{cwd}");
    }
}

#[test]
fn powershell_quote_covers_curly_quotes() {
    assert_eq!(ps_quote("a'b\u{2019}c"), "'a''b\u{2019}\u{2019}c'");
}

#[test]
fn custom_template() {
    let r = Remote::new("pc", &claude(), "/p/x y").unwrap();
    let c = custom_argv(r#""/opt/my term" --dir {cwd} -e {cmd}"#, &r, Os::Mac).unwrap();
    assert_eq!(c, ["/opt/my term", "--dir", "/p/x y", "-e", "ssh", "-t", "pc", &r.command()]);
    let c = custom_argv(r#"t sh -c "{cmd}""#, &r, Os::Mac).unwrap();
    assert!(c[3].starts_with("ssh -t pc 'exec"));
    assert!(custom_argv("t -e", &r, Os::Mac).is_err());
    assert!(custom_argv(r#"t "{cmd}"#, &r, Os::Mac).is_err());
    assert!(custom_argv("cmd /c {cmd}", &r, Os::Windows).is_err());
    let nasty = Remote::new("pc", &claude(), UNIX).unwrap();
    assert!(custom_argv(r#"t sh -c "cd {cwd}; {cmd}""#, &nasty, Os::Mac).is_err());
}

/// A real shell reads the typed line and the remote command back: the folder name stays one word.
#[cfg(unix)]
#[test]
fn posix_quoting_survives_a_real_shell() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("it's \"$(touch pwned)\" ;`touch pwned` & z");
    std::fs::create_dir(&dir).unwrap();
    let cwd = dir.to_string_lossy().into_owned();
    // stands in for the owner's login shell: prints the script it was given
    let shell = tmp.path().join("shell");
    std::fs::write(&shell, "#!/bin/sh\nprintf %s \"$2\"\n").unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sh = |script: String| {
        let mut c = std::process::Command::new("/bin/sh");
        let out = c.arg("-c").arg(script).current_dir(tmp.path()).env("SHELL", &shell).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let line = term(&cwd, Term::Cmux, Os::Mac)[0][5].clone();
    let remote = sh(format!("ssh() {{ printf %s \"$3\"; }}; {line}"));
    let script = sh(remote);
    let ran_in = sh(format!("claude() {{ pwd -P; }}; {script}"));
    assert_eq!(ran_in.trim_end(), dir.canonicalize().unwrap().to_string_lossy());
    assert!(!tmp.path().join("pwned").exists() && !dir.join("pwned").exists());
}

#[test]
fn settings_body_is_validated() {
    let mut c = Config::defaults();
    c.sync.peers = serde_json::from_value(json!([{"name": "PC", "host": "h"}])).unwrap();
    let apply = |c: &mut Config, v: Value| apply_settings(c, v.as_object().unwrap());
    apply(&mut c, json!({"launch": {"mode": "editor", "terminal": "custom", "custom": "t {cmd}", "editor": "zed"}})).unwrap();
    assert_eq!((c.launch.mode, c.launch.terminal, c.launch.editor), (Mode::Editor, Term::Custom, Editor::Zed));
    for bad in [
        json!({"launch": 1}),
        json!({"launch": {"mode": "x"}}),
        json!({"launch": {"terminal": 1}}),
        json!({"launch": {"editor": "vim"}}),
        json!({"launch": {"custom": "no placeholder"}}),
        json!({"launch": {"custom": ""}}),
        json!({"peers": {}}),
        json!({"peers": [{"name": "nope", "ssh": "a"}]}),
        json!({"peers": [{"name": "PC", "ssh": "a b"}]}),
    ] {
        assert!(apply(&mut c.clone(), bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn found_lists_what_is_installed() {
    let f = having(&["cmux", "osascript", "code", "zed"]);
    assert_eq!(found(Os::Mac, &f), json!({"terminals": ["cmux", "terminal"], "editors": ["vscode", "zed"]}));
}

#[test]
fn launch_defaults_and_unknown_values_survive_a_save() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("config.json");
    let l = Config::defaults().launch;
    assert_eq!((l.mode, l.terminal, l.editor, l.custom.as_str()), (Mode::Terminal, Term::Auto, Editor::Vscode, ""));
    std::fs::write(
        &p,
        r#"{"launch": {"mode": "hologram", "terminal": "wt", "editor": 3, "new": true},
            "sync": {"peers": [{"name": "PC", "host": "h", "ssh": "pc"}, {"host": "j", "ssh": 7}]}}"#,
    )
    .unwrap();
    let c = Config::load(&p).config;
    assert_eq!((c.launch.mode, c.launch.terminal, c.launch.editor), (Mode::Terminal, Term::Wt, Editor::Vscode));
    assert_eq!(c.sync.peers[0].ssh.as_deref(), Some("pc"));
    assert_eq!(c.sync.peers[1].ssh, None);
    c.save(&p).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["launch"], json!({"mode": "hologram", "terminal": "wt", "editor": 3, "custom": "", "new": true}));
    assert_eq!(v["sync"]["peers"][0]["ssh"], "pc");
    assert_eq!(v["sync"]["peers"][1]["ssh"], 7);
}

// ---- routes ----

struct FakePeers;

#[async_trait]
impl Peers for FakePeers {
    fn machine(&self) -> String {
        "me".into()
    }
    fn views(&self) -> Vec<PeerView> {
        vec![]
    }
    async fn histories(&self) -> BTreeMap<String, Vec<Value>> {
        BTreeMap::new()
    }
    async fn remote_decide(&self, _: &str, _: &str, _: &str, _: Option<&Value>, _: Option<&Value>, _: Option<&Value>) -> bool {
        false
    }
    async fn session(&self, machine: &str, _agent: Option<&str>, id: &str) -> Option<(Option<String>, String)> {
        let agent = match id {
            SID => None,
            CODEX => Some("codex"),
            "ffffffff-hostile" => Some("$(reboot)"),
            _ => return None,
        };
        (machine == "box").then(|| (agent.map(String::from), "/srv/p".to_string()))
    }
}

#[tokio::test]
async fn launch_settings_round_trip_and_remote_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let launcher = Arc::new(having(&["code", "zed"]));
    let mut cfg = Config::defaults();
    cfg.sync.peers = serde_json::from_value(json!([{"name": "box", "host": "box.tail"}])).unwrap();
    let state = Arc::new(AppState {
        tracker: Mutex::new(Tracker::new(tmp.path().join("transcripts"), None)),
        broker: Arc::new(Broker::new()),
        agents: Default::default(),
        config: Arc::new(RwLock::new(cfg)),
        peers: Some(Arc::new(FakePeers)),
        features: all(Parts { launcher: Some(launcher.clone()), ..Default::default() }),
        wallpaper: Default::default(),
        limits: Default::default(),
        stop: Default::default(),
        token: "t".into(),
        paths: Paths::dev(tmp.path()),
        ui_dir: tmp.path().join("ui"),
        clock: Arc::new(|| 1000.0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });

    let client = reqwest::Client::new();
    let call = |path: &str, body: Option<Value>| {
        let url = format!("{base}{path}");
        let req = match body {
            Some(b) => client.post(url).json(&b),
            None => client.get(url),
        };
        async move {
            let r = req.header("x-hud-token", "t").send().await.unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap())
        }
    };

    let (code, got) = call("/api/launch", None).await;
    assert_eq!(code, 200);
    assert_eq!(got["launch"], json!({"mode": "terminal", "terminal": "auto", "custom": "", "editor": "vscode"}));
    assert_eq!(got["peers"], json!([{"name": "box", "ssh": ""}]));
    assert_eq!(got["found"]["editors"], json!(["vscode", "zed"]));

    let (code, got) = call("/api/launch", Some(json!({"launch": {"mode": "nope"}}))).await;
    assert_eq!((code, got["ok"].clone()), (400, json!(false)));
    let new = json!({"launch": {"mode": "editor", "editor": "zed"}, "peers": [{"name": "box", "ssh": "pc"}]});
    assert_eq!(call("/api/launch", Some(new)).await, (200, json!({"ok": true, "error": ""})));
    let saved = Config::load(&Paths::dev(tmp.path()).config).config;
    assert_eq!(saved.sync.peers[0].ssh.as_deref(), Some("pc"));
    assert_eq!(call("/api/launch", None).await.1["launch"]["mode"], "editor");

    // applies without a restart
    let (code, got) = call("/api/resume", Some(json!({"session_id": SID, "machine": "box"}))).await;
    let copy = format!("claude --resume {SID}");
    assert_eq!((code, got), (200, json!({"ok": true, "error": "", "mode": "editor", "copy": copy})));
    assert_eq!(cmds(&launcher), [["/bin/zed", "ssh://pc/srv/p"].map(String::from)]);

    // each agent's own command, and never one that the other computer names
    let (code, got) = call("/api/resume", Some(json!({"session_id": CODEX, "machine": "box"}))).await;
    assert_eq!((code, &got["copy"]), (200, &json!(format!("codex resume {CODEX}"))));
    let _ = cmds(&launcher);
    let (code, got) = call("/api/resume", Some(json!({"session_id": "ffffffff-hostile", "machine": "box"}))).await;
    assert_eq!((code, &got["copy"]), (400, &json!("")), "{got}");
    assert!(cmds(&launcher).is_empty());

    for (machine, id, error) in [("ghost", SID, "Unknown machine"), ("box", "11111111-0000", "Unknown session")] {
        let (code, got) = call("/api/resume", Some(json!({"session_id": id, "machine": machine}))).await;
        assert_eq!((code, got["error"].clone(), got["copy"].clone()), (400, json!(error), json!("")));
    }
    // our own name is the local path, unchanged
    let (code, got) = call("/api/resume", Some(json!({"session_id": SID, "machine": "me"}))).await;
    assert_eq!((code, got), (400, json!({"ok": false, "error": "Unknown session"})));
    assert!(cmds(&launcher).is_empty());
}
