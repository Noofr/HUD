//! The in-app updater: finds a newer GitHub release (of `update.repo`), downloads and
//! verifies its signed zip, waits until the user is not touching the HUD, swaps the files and
//! relaunches. `main` starts it on every system (each downloads its own platform's zip);
//! the file steps are plain std code so they are tested everywhere.
//!
//! On the Mac the HUD is the LaunchAgent `com.claudehud.app`, so the relaunch is launchd's job:
//! the HUD exits with `RELAUNCH_EXIT` and the agent's `KeepAlive.SuccessfulExit = false` starts
//! it again. The updater only runs for CI builds started by launchd (`platform::updater_gate`): local
//! builds never loop or get replaced.
//!
//! The token is never logged, printed or put in an error string: errors are reduced to a kind.
use crate::platform::{self, ASSET, EXE, HOOK};
use crate::AppState;
use hud_core::config::Paths;
use hud_core::hook_setup::hook_beside;
use hud_core::logs::append_capped;
use hud_core::update::{
    idle, newer, next_wait, parse_version, settings, token, Activity, AUTH_LOG_EVERY, CHECK_FIRST,
    IDLE_POLL,
};
use self_update::backends::github::ReleaseList;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

/// The repository this build was made from, `owner/name`, which GitHub Actions says in every step. Its releases are the
/// updates, unless `update.repo` names another one.
const BUILT_FROM: Option<&str> = option_env!("GITHUB_REPOSITORY");
/// The release verifying key (raw 32-byte ed25519).
pub const PUBKEY: [u8; 32] = *include_bytes!("../update-key.pub");
/// This build's version: `HUD_VERSION` from CI, `0.0.0` for local builds.
pub const VERSION: &str = match option_env!("HUD_VERSION") {
    Some(v) => v,
    None => "0.0.0",
};
/// Flag the relaunched process gets, so it waits for this one to exit.
pub const AFTER_UPDATE: &str = "--after-update";
/// A virus scanner may look at a new program for a while before it lets it run.
const STARTS_WITHIN: Duration = Duration::from_secs(60);

/// Exit code the Mac HUD quits with after installing an update. launchd restarts the job on any
/// non-zero exit (`KeepAlive.SuccessfulExit = false` in `tools/com.claudehud.app.plist`). A
/// helper process cannot do it: launchd kills every process the job started when it exits,
/// whatever its process group, and `AbandonProcessGroup` does not stop that.
pub const RELAUNCH_EXIT: i32 = 75;

static RELAUNCH: AtomicBool = AtomicBool::new(false);

/// Whether an installed update asked for the process to exit with `RELAUNCH_EXIT`.
pub fn relaunch_requested() -> bool {
    RELAUNCH.load(Ordering::SeqCst)
}

/// The process exits with `RELAUNCH_EXIT` when it next ends, for systems that start the HUD again by themselves.
pub fn exit_for_relaunch() {
    RELAUNCH.store(true, Ordering::SeqCst);
}

/// Check the zipsign signature embedded in `zip`. Releases are signed with an empty context.
pub fn verify(zip: &Path) -> Result<(), String> {
    verify_with(zip, &PUBKEY)
}

fn verify_with(zip: &Path, key: &[u8; 32]) -> Result<(), String> {
    use self_update::zipsign_api::verify::{collect_keys, verify_zip};
    let keys = collect_keys([Ok(*key)]).map_err(|_| "bad key".to_string())?;
    let mut f = fs::File::open(zip).map_err(|e| format!("open: {}", e.kind()))?;
    verify_zip(&mut f, &keys, Some(b""))
        .map(|_| ())
        .map_err(|_| "no matching signature".into())
}

/// Extract the (verified) zip into `into` and check it holds the exe, the hook and `ui/`.
pub fn stage(zip: &Path, into: &Path) -> Result<(), String> {
    let _ = fs::remove_dir_all(into);
    self_update::Extract::from_source(zip)
        .archive(self_update::ArchiveKind::Zip)
        .extract_into(into)
        .map_err(|e| format!("extract: {}", error_kind(&e)))?;
    for need in [EXE, HOOK] {
        if !into.join(need).is_file() {
            return Err(format!("zip has no {need}"));
        }
        platform::make_runnable(&into.join(need)).map_err(|e| format!("chmod {need}: {}", e.kind()))?;
    }
    if !into.join("ui").join("index.html").is_file() {
        return Err("zip has no ui/index.html".into());
    }
    Ok(())
}

/// Whether the new program runs here at all and is the version it is said to be. Asked while nothing has been touched:
/// one that cannot start could not put the old one back either.
pub fn starts(exe: &Path, version: &str) -> bool {
    let mut asked = Command::new(exe);
    asked.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let asked = platform::no_error_boxes(|| asked.spawn());
    let Ok(mut new) = asked else { return false };
    let end = Instant::now() + STARTS_WITHIN;
    while matches!(new.try_wait(), Ok(None)) {
        if Instant::now() > end {
            let _ = new.kill();
            let _ = new.wait();
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut said = String::new();
    new.stdout.take().is_some_and(|mut out| out.read_to_string(&mut said).is_ok()) && said.trim() == version
}

/// The relaunched process's arguments: ours (minus the program name) plus `--after-update`. The setup window was asked
/// for once.
pub fn relaunch_args(argv: &[String]) -> Vec<String> {
    let mut a: Vec<String> = argv
        .iter()
        .filter(|s| *s != AFTER_UPDATE && *s != "--setup")
        .cloned()
        .collect();
    a.push(AFTER_UPDATE.into());
    a
}

fn old(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".old");
    PathBuf::from(s)
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else {
            fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// The file operations `install` performs, so tests can make any one of them fail.
/// Rollback itself uses plain `std::fs` (plus `replace_exe` to put the running exe back).
pub trait InstallOps {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
    fn copy_dir(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        copy_dir(from, to)
    }
    fn copy_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::copy(from, to).map(|_| ())
    }
    /// Put `new` in place of the running exe (`platform::replace_exe` in production).
    fn replace_exe(&mut self, new: &Path) -> io::Result<()>;
    /// Start the new version.
    fn spawn(&mut self) -> io::Result<()>;
}

/// The real operations: the system's own ways to replace a running program, and to start again.
pub(crate) struct RealOps<'a> {
    pub(crate) exe: &'a Path,
    pub(crate) args: Vec<String>,
}

impl InstallOps for RealOps<'_> {
    fn replace_exe(&mut self, new: &Path) -> io::Result<()> {
        platform::replace_exe(self.exe, new)
    }

    fn spawn(&mut self) -> io::Result<()> {
        platform::relaunch(self.exe, &self.args)
    }
}

/// A step `install` completed (or, for the copies, started: the target may hold a partial copy).
enum Done {
    UiMoved,
    UiCopied,
    HookMoved,
    HookCopied,
    ExeBackedUp,
    ExeReplaced,
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

/// Swap the install next to `exe` for the files in `staged`, then spawn the new version. The programs keep the names
/// they have there: one installed as `claude-hud` stays that.
///
/// Order (deliberately ui, hook, exe — not the plan's ui, exe, hook — so the step that touches
/// the running image is last and the cheapest to undo): `ui` → `ui.old` then copy the new
/// `ui`; hook → `.old` then copy; exe copied to `.old` (verified) then replaced; spawn.
///
/// On any failure exactly the completed steps are undone in reverse: a target is only removed
/// when the original was moved away first (or never existed), and the exe is restored from its
/// verified `.old` copy when it is missing or no longer the old one. The install dir is then as
/// before; the error names the failed step (`ui` / `hook` / `exe` / `spawn`), plus
/// `, exe restore failed` if the old exe could not be put back.
pub fn install(exe: &Path, staged: &Path, ops: &mut dyn InstallOps) -> Result<(), String> {
    let dir = exe.parent().ok_or("exe")?;
    let (ui, ui_old) = (dir.join("ui"), dir.join("ui.old"));
    let hook = hook_beside(exe);
    let hook_old = old(&hook);
    let exe_old = old(exe);
    let mut done = Vec::new();

    let r = (|| -> Result<(), &'static str> {
        let _ = fs::remove_dir_all(&ui_old);
        if ui.exists() {
            ops.rename(&ui, &ui_old).map_err(|_| "ui")?;
            done.push(Done::UiMoved);
        }
        done.push(Done::UiCopied);
        ops.copy_dir(&staged.join("ui"), &ui).map_err(|_| "ui")?;

        let _ = fs::remove_file(&hook_old);
        if hook.exists() {
            ops.rename(&hook, &hook_old).map_err(|_| "hook")?;
            done.push(Done::HookMoved);
        }
        done.push(Done::HookCopied);
        ops.copy_file(&staged.join(HOOK), &hook)
            .map_err(|_| "hook")?;

        let _ = fs::remove_file(&exe_old);
        done.push(Done::ExeBackedUp);
        ops.copy_file(exe, &exe_old).map_err(|_| "exe")?;
        if !same_bytes(exe, &exe_old) {
            return Err("exe");
        }
        done.push(Done::ExeReplaced);
        ops.replace_exe(&staged.join(EXE)).map_err(|_| "exe")?;

        ops.spawn().map_err(|_| "spawn")
    })();
    let Err(step) = r else { return Ok(()) };

    let mut exe_ok = true;
    for d in done.into_iter().rev() {
        match d {
            Done::ExeReplaced => {
                if exe.exists() && !same_bytes(exe, &exe_old) {
                    let _ = ops.replace_exe(&exe_old);
                }
                if !exe.exists() {
                    let _ = fs::copy(&exe_old, exe);
                }
                exe_ok = same_bytes(exe, &exe_old);
            }
            Done::ExeBackedUp => {
                if exe_ok {
                    let _ = fs::remove_file(&exe_old);
                }
            }
            Done::HookCopied => {
                let _ = fs::remove_file(&hook);
            }
            Done::HookMoved => {
                let _ = fs::rename(&hook_old, &hook);
            }
            Done::UiCopied => {
                let _ = fs::remove_dir_all(&ui);
            }
            Done::UiMoved => {
                let _ = fs::rename(&ui_old, &ui);
            }
        }
    }
    Err(if exe_ok {
        step.to_string()
    } else {
        format!("{step}, exe restore failed")
    })
}

/// Delete what an earlier update left: the old copies next to the exe, and the work dir.
pub fn cleanup_leftovers(exe: &Path, work: &Path) {
    let Some(dir) = exe.parent() else { return };
    let _ = fs::remove_dir_all(dir.join("ui.old"));
    for program in [exe, &hook_beside(exe)] {
        let _ = fs::remove_file(old(program));
    }
    let _ = fs::remove_dir_all(work);
}

/// Where downloads are kept until installed: in the HUD's own folder. The one for temporary files belongs to everybody on
/// Linux, so another user could put a program of theirs in the place of the one that has been checked.
pub fn work_dir(paths: &Paths) -> PathBuf {
    paths.data.join("update")
}

/// A coarse, token-free name for an updater error.
fn error_kind(e: &self_update::Error) -> String {
    use self_update::Error as E;
    match e {
        E::Unauthorized { status, .. } => format!("http {status}"),
        E::NotFound { .. } => "http 404".into(),
        E::RateLimited { .. } => "rate limited".into(),
        E::HttpStatus { status, .. } => format!("http {status}"),
        E::Transport(_) => "network".into(),
        E::Io(err) => format!("io {}", err.kind()),
        E::Zip(_) => "zip".into(),
        E::Json(_) | E::InvalidResponse { .. } | E::MissingAssetField { .. } => {
            "bad response".into()
        }
        _ => "other".into(),
    }
}

/// A private repo answers 404 to a token without access, 401/403 to a bad one.
fn is_auth(e: &self_update::Error) -> bool {
    use self_update::Error as E;
    match e {
        E::Unauthorized { .. } | E::NotFound { .. } => true,
        E::HttpStatus { status, .. } => matches!(status, 401 | 403 | 404),
        _ => false,
    }
}

enum CheckErr {
    Auth,
    Signature(String),
    Other(String),
}

/// A newer verified release, extracted and ready to install.
struct Staged {
    version: String,
    files: PathBuf,
}

fn check_and_stage(
    (owner, name): (&str, &str),
    tok: Option<&str>,
    work: &Path,
    log: &dyn Fn(&str),
) -> Result<Option<Staged>, CheckErr> {
    let fail = |e: self_update::Error| {
        if is_auth(&e) {
            CheckErr::Auth
        } else {
            CheckErr::Other(error_kind(&e))
        }
    };
    let mut list = ReleaseList::configure();
    list.repo_owner(owner).repo_name(name);
    list.timeout(Duration::from_secs(60));   // it has none of its own, and a computer may fall asleep in between
    if let Some(tok) = tok {
        list.auth_token(tok);
    }
    let releases = list
        .build()
        .map_err(fail)?
        .fetch()
        .map_err(fail)?;
    let best = releases
        .all()
        .iter()
        .filter_map(|r| {
            let asset = r.assets().iter().find(|a| a.name() == ASSET)?;
            Some((
                parse_version(r.version())?,
                r.version().to_string(),
                asset.download_url().to_string(),
            ))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((_, version, url)) = best.filter(|b| newer(VERSION, &b.1)) else {
        log(&format!("update: checked, none newer than v{VERSION}"));
        return Ok(None);
    };
    log(&format!(
        "update: checked, v{version} is newer than v{VERSION}"
    ));

    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work).map_err(|e| CheckErr::Other(format!("io {}", e.kind())))?;
    let zip = work.join(ASSET);
    let file = fs::File::create(&zip).map_err(|e| CheckErr::Other(format!("io {}", e.kind())))?;
    // Private-repo assets come from the API URL with Accept: octet-stream; the redirect to
    // the CDN drops the Authorization header (ureq never forwards it to another host).
    let mut download = self_update::Download::from_url(url);
    download.request_header(
        self_update::http::header::ACCEPT,
        "application/octet-stream",
    );
    if let Some(tok) = tok {
        download.request_header(
            self_update::http::header::AUTHORIZATION,
            format!("token {tok}"),
        );
    }
    download
        .timeout(Duration::from_secs(600))
        .max_download_size(500 * 1024 * 1024)
        .download_to(io::BufWriter::new(file))
        .map_err(|e| {
            let _ = fs::remove_dir_all(work);
            fail(e)
        })?;
    log(&format!("update: downloaded v{version}"));

    let files = work.join("files");
    unpack(&zip, &files, &PUBKEY, &version).inspect_err(|_| _ = fs::remove_dir_all(work))?;
    log(&format!("update: verified v{version}"));
    if !starts(&files.join(EXE), &version) {
        let _ = fs::remove_dir_all(work);
        return Err(CheckErr::Other(format!("v{version} does not run on this computer")));
    }
    Ok(Some(Staged { version, files }))
}

/// Unpacks a download, but only one that `key` has signed.
fn unpack(zip: &Path, into: &Path, key: &[u8; 32], version: &str) -> Result<(), CheckErr> {
    verify_with(zip, key).map_err(|_| CheckErr::Signature(version.into()))?;
    stage(zip, into).map_err(CheckErr::Other)
}

/// The idle rule's inputs, read now. The cursor is asked on the UI thread.
fn activity(s: &Arc<AppState>, app: &tauri::AppHandle) -> Activity {
    let (tx, rx) = std::sync::mpsc::channel();
    let s2 = s.clone();
    let asked = app
        .run_on_main_thread(move || {
            let _ = tx.send(s2.layer.cursor_in_widget());
        })
        .is_ok();
    let cursor_in_widget = !asked || rx.recv_timeout(Duration::from_secs(2)).unwrap_or(true);
    Activity {
        view: s.view_state().as_str().to_string(),
        last_touch_ms: s.last_touch_ms(),
        now_ms: s.now_ms(),
        cursor_in_widget,
        permission_pending: !s.core.broker.pending().is_empty(),
    }
}

/// Where the updater keeps its GitHub token: the login Keychain on the Mac, Credential Manager
/// on Windows; on Linux it stays in `config.json`. `get` is `None` for a missing, empty or
/// unreadable entry; `set` reports success.
pub trait TokenStore {
    fn get(&self) -> Option<String>;
    fn set(&self, token: &str) -> bool;
}

/// The real store; `None` when there is none, or it could not be opened (every call then fails).
struct Keyring {
    entry: Option<keyring::Entry>,
    user: &'static str,
}

const SERVICE: &str = "claude-hud"; // of before it was called HUD: the tokens lie there

impl Keyring {
    fn open(dev: bool) -> Self {
        Self::of(if dev { "update-token-dev" } else { "update-token" })
    }

    fn of(user: &'static str) -> Self {
        // without a store of the system the library has a stand-in, which forgets the token when the HUD ends
        let lasts = matches!(
            keyring::default::default_credential_builder().persistence(),
            keyring::credential::CredentialPersistence::UntilDelete
        );
        Keyring { entry: keyring::Entry::new(SERVICE, user).ok().filter(|_| lasts), user }
    }
}

impl TokenStore for Keyring {
    fn get(&self) -> Option<String> {
        let t = self.entry.as_ref()?.get_password().ok()?;
        let t = t.trim();
        (!t.is_empty()).then(|| t.to_string())
    }
    fn set(&self, token: &str) -> bool {
        self.entry.as_ref().is_some_and(|e| {
            platform::forget_entry(SERVICE, self.user);
            e.set_password(token).is_ok()
        })
    }
}

/// What `take_token` did, for the log (never contains the token).
#[derive(Debug, PartialEq)]
pub enum TokenSource {
    /// Read from the store.
    Store,
    /// Found in `config.json`, copied into the store and removed from the config (save it).
    Moved,
    /// Found in `config.json`, but the store refused it, so it stays there.
    ConfigOnly,
    /// No token anywhere.
    None,
}

/// The updater token. A token still in `config.json` (`update.token`) is moved into `store`;
/// the config copy is removed only after the store reads it back, so a failing store never
/// loses it. Other `update` keys stay, and an emptied `update` object is dropped.
pub fn take_token(
    cfg: &mut hud_core::config::Config,
    store: &dyn TokenStore,
) -> (Option<String>, TokenSource) {
    let Some(t) = token(cfg) else {
        return match store.get() {
            Some(t) => (Some(t), TokenSource::Store),
            None => (None, TokenSource::None),
        };
    };
    if !(store.set(&t) && store.get().as_deref() == Some(t.as_str())) {
        return (Some(t), TokenSource::ConfigOnly);
    }
    drop_token(cfg);
    (Some(t), TokenSource::Moved)
}

fn drop_token(cfg: &mut hud_core::config::Config) {
    if let Some(serde_json::Value::Object(u)) = cfg.extra.get_mut("update") {
        u.remove("token");
        if u.is_empty() {
            cfg.extra.remove("update");
        }
    }
}

/// Puts the token into `config.json`, which only the user can read, for the next version to store as its own.
/// If that fails the next version asks the store, and macOS the user.
fn hand_over(config: &RwLock<hud_core::config::Config>, path: &Path, token: &str) {
    let mut c = config.write().unwrap_or_else(|e| e.into_inner());
    if let Some(u) = c.extra.entry("update").or_insert_with(|| serde_json::json!({})).as_object_mut() {
        u.insert("token".into(), token.into());
    }
    if c.save(path).is_err() {
        drop_token(&mut c);
    }
}

/// `take_token` on the shared config. The lock is not held while the store is asked: a Keychain
/// prompt can block for as long as the user leaves it open.
fn load_token(
    config: &RwLock<hud_core::config::Config>,
    path: &Path,
    store: &dyn TokenStore,
    log: &dyn Fn(&str),
) -> Option<String> {
    let mut copy = config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let (tok, source) = take_token(&mut copy, store);
    match source {
        TokenSource::Moved => {
            let mut c = config.write().unwrap_or_else(|e| e.into_inner());
            if token(&c) == tok {
                drop_token(&mut c);
                match c.save(path) {
                    Ok(()) => log("update: token moved from config.json to the system credential store"),
                    Err(_) => log("update: token copied to the credential store, but config.json could not be saved"),
                }
            }
        }
        TokenSource::ConfigOnly => {
            log("update: credential store refused the token; it stays in config.json")
        }
        TokenSource::Store | TokenSource::None => {}
    }
    tok
}

fn repo_of(configured: Option<(String, String)>, built_from: Option<&str>) -> Option<(String, String)> {
    configured.or_else(|| built_from?.split_once('/').map(|(owner, name)| (owner.into(), name.into())))
}

/// Start the updater thread, where this copy may update itself. `argv` is the process's arguments minus the program.
pub fn start(s: Arc<AppState>, app: tauri::AppHandle, argv: Vec<String>) {
    let log_path = s.core.paths.hud_log.clone();
    let log = move |line: &str| append_capped(&log_path, line);
    if let Err(why) = platform::updater_gate(VERSION) {
        log(&format!("update: off ({why})"));
        return;
    }
    // This version has its window up, so the files of the one before it are no longer the way back.
    if let Ok(exe) = std::env::current_exe() {
        cleanup_leftovers(&exe, &work_dir(&s.core.paths));
        let _ = fs::remove_dir_all(std::env::temp_dir().join("claude-hud-update")); // where older versions put their downloads
    }
    let set = settings(&s.core.config.read().unwrap_or_else(|e| e.into_inner()));
    if !set.enabled {
        log("update: off (disabled)");
        return;
    }
    let Ok(repo) = set.repo else {
        log("update: off (update.repo is not owner/name)");
        return;
    };
    let Some((owner, name)) = repo_of(repo, BUILT_FROM) else {
        log("update: off (built without a repository, and update.repo names none)");
        return;
    };
    let every = set.every;
    let thread_log = s.core.paths.hud_log.clone();
    // Everything from here runs on the updater's own thread: reading the credential store can
    // wait on a prompt, and the window and server must not.
    let spawned = std::thread::Builder::new()
        .name("updater".into())
        .spawn(move || {
            let store = Keyring::open(s.core.paths.dev);
            let tok = load_token(&s.core.config, &s.core.paths.config, &store, &log);
            let Some(exe) = std::env::current_exe().ok().map(|p| absolute(&p)) else {
                log("update: off (no exe path)");
                return;
            };
            if !exe.with_file_name("ui").join("index.html").is_file() {
                log("update: off (not an installed copy: no ui folder beside the exe)");
                return;
            }
            let work = work_dir(&s.core.paths);
            std::thread::sleep(CHECK_FIRST);
            let mut auth_logged: Option<Instant> = None;
            let mut wait = every;
            loop {
                let checked = check_and_stage((&owner, &name), tok.as_deref(), &work, &log);
                wait = next_wait(wait, every, checked.is_err());
                match checked {
                    Ok(None) => {}
                    Ok(Some(st)) => {
                        log("update: waiting for idle");
                        while !idle(&activity(&s, &app)) || tauri::Manager::get_webview_window(&app, crate::host::WINDOW).is_some() {
                            std::thread::sleep(IDLE_POLL);
                        }
                        log(&format!("update: installing v{}", st.version));
                        let given = tok.as_deref().filter(|_| platform::TOKEN_FOR_ONE_VERSION);
                        if let Some(t) = given {
                            hand_over(&s.core.config, &s.core.paths.config, t);
                        }
                        let mut ops = RealOps {
                            exe: &exe,
                            args: relaunch_args(&argv),
                        };
                        match install(&exe, &st.files, &mut ops) {
                            Ok(()) => {
                                // the normal quit path: layer.closing(), exit → quit_cleanup
                                let (s2, app2) = (s.clone(), app.clone());
                                let quit = app.run_on_main_thread(move || {
                                    s2.layer.closing();
                                    app2.exit(0);
                                });
                                if quit.is_err() {
                                    log("update: installed but could not quit; the new version starts next time");
                                }
                                return;
                            }
                            Err(kind) => {
                                log(&format!("update: rolled back: {kind}"));
                                if given.is_some() {
                                    load_token(&s.core.config, &s.core.paths.config, &store, &log);
                                }
                                let _ = fs::remove_dir_all(&work);
                            }
                        }
                    }
                    Err(CheckErr::Auth) => {
                        if auth_logged.is_none_or(|t| t.elapsed() >= AUTH_LOG_EVERY) {
                            log("update: auth failed");
                            auth_logged = Some(Instant::now());
                        }
                    }
                    Err(CheckErr::Signature(v)) => {
                        log(&format!("update: signature check failed for v{v}"))
                    }
                    Err(CheckErr::Other(kind)) => log(&format!("update: check failed: {kind}")),
                }
                std::thread::sleep(wait);
            }
        });
    if spawned.is_err() {
        append_capped(&thread_log, "update: off (cannot start thread)");
    }
}

/// `p` made absolute (against the current dir).
fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hud_core::config::Config;
    use serde_json::json;
    use std::cell::RefCell;

    /// An in-memory store; `refuse` makes every `set` fail.
    #[derive(Default)]
    struct FakeStore {
        value: RefCell<Option<String>>,
        refuse: bool,
    }

    impl TokenStore for FakeStore {
        fn get(&self) -> Option<String> {
            self.value.borrow().clone()
        }
        fn set(&self, token: &str) -> bool {
            if !self.refuse {
                *self.value.borrow_mut() = Some(token.to_string());
            }
            !self.refuse
        }
    }

    fn cfg_with_update(u: serde_json::Value) -> Config {
        let mut c = Config::defaults();
        c.extra.insert("update".into(), u);
        c
    }

    #[test]
    fn config_token_moves_to_the_store_and_leaves_the_config() {
        let store = FakeStore::default();
        let mut c = cfg_with_update(json!({"token": " abc "}));
        assert_eq!(
            take_token(&mut c, &store),
            (Some("abc".into()), TokenSource::Moved)
        );
        assert_eq!(store.get().as_deref(), Some("abc"));
        assert!(
            c.extra.get("update").is_none(),
            "emptied update object dropped"
        );
        // next start reads it from the store
        assert_eq!(
            take_token(&mut c, &store),
            (Some("abc".into()), TokenSource::Store)
        );
    }

    #[test]
    fn other_update_keys_stay_when_the_token_moves() {
        let store = FakeStore::default();
        let mut c = cfg_with_update(json!({"token": "abc", "channel": "beta"}));
        assert_eq!(take_token(&mut c, &store).1, TokenSource::Moved);
        assert_eq!(c.extra["update"], json!({"channel": "beta"}));
    }

    #[test]
    fn a_refusing_store_keeps_the_token_in_the_config() {
        let store = FakeStore {
            refuse: true,
            ..Default::default()
        };
        let mut c = cfg_with_update(json!({"token": "abc"}));
        assert_eq!(
            take_token(&mut c, &store),
            (Some("abc".into()), TokenSource::ConfigOnly)
        );
        assert_eq!(c.extra["update"], json!({"token": "abc"}));
    }

    /// Another program's entry stands for one that an earlier version stored. Without the fix macOS asks the user, and this waits.
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "uses the login Keychain; run it by hand"]
    fn an_entry_of_an_earlier_version_is_replaced_without_a_question() {
        let store = Keyring::of("update-token-test");
        let add = ["add-generic-password", "-s", SERVICE, "-a", "update-token-test", "-w", "old"];
        assert!(std::process::Command::new("/usr/bin/security").args(add).status().unwrap().success());
        assert!(store.set("new"));
        assert_eq!(store.get().as_deref(), Some("new"));
        platform::forget_entry(SERVICE, "update-token-test");
        assert_eq!(store.get(), None);
    }

    /// The library's stand-in takes the token and forgets it when the HUD ends.
    #[test]
    #[cfg(target_os = "linux")]
    fn without_a_store_the_token_stays_in_the_config() {
        let mut c = cfg_with_update(json!({"token": "abc"}));
        assert_eq!(take_token(&mut c, &Keyring::open(true)), (Some("abc".into()), TokenSource::ConfigOnly));
        assert_eq!(c.extra["update"], json!({"token": "abc"}));
    }

    #[test]
    fn a_new_config_token_replaces_the_stored_one() {
        let store = FakeStore::default();
        store.set("old");
        let mut c = cfg_with_update(json!({"token": "new"}));
        assert_eq!(
            take_token(&mut c, &store),
            (Some("new".into()), TokenSource::Moved)
        );
        assert_eq!(store.get().as_deref(), Some("new"));
    }

    #[test]
    fn no_token_anywhere_is_none() {
        let mut c = Config::defaults();
        assert_eq!(
            take_token(&mut c, &FakeStore::default()),
            (None, TokenSource::None)
        );
    }

    #[test]
    fn the_config_lock_is_free_while_the_store_is_asked() {
        struct Probe<'a>(&'a RwLock<Config>, FakeStore);
        impl TokenStore for Probe<'_> {
            fn get(&self) -> Option<String> {
                assert!(self.0.try_write().is_ok());
                self.1.get()
            }
            fn set(&self, token: &str) -> bool {
                assert!(self.0.try_write().is_ok());
                self.1.set(token)
            }
        }
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.json");
        let config = RwLock::new(cfg_with_update(json!({"token": "abc", "check_secs": 60})));
        let got = load_token(&config, &path, &Probe(&config, FakeStore::default()), &|_| {});
        assert_eq!(got.as_deref(), Some("abc"));
        assert_eq!(config.read().unwrap().extra["update"], json!({"check_secs": 60}));
        assert!(!read(&path).contains("abc"));
    }

    #[test]
    fn the_next_version_finds_the_token_in_the_config_and_stores_it_itself() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.json");
        for update in [json!({"check_secs": 60}), json!(null)] {
            let mut c = Config::defaults();
            if !update.is_null() {
                c = cfg_with_update(update.clone());
            }
            hand_over(&RwLock::new(c), &path, "abc");
            let (next, its) = (RwLock::new(Config::load(&path).config), FakeStore::default());
            assert_eq!(load_token(&next, &path, &its, &|_| {}).as_deref(), Some("abc"));
            assert_eq!(its.get().as_deref(), Some("abc"));
            assert!(!read(&path).contains("abc"));
            assert_eq!(read(&path).contains("check_secs"), !update.is_null());
        }
    }

    #[test]
    fn a_token_that_cannot_be_handed_over_is_not_left_in_the_settings() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.json");
        fs::create_dir(&path).unwrap(); // nothing can be written there
        let config = RwLock::new(Config::defaults());
        hand_over(&config, &path, "abc");
        assert_eq!(token(&config.read().unwrap()), None);
    }

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    /// An install dir (`exe`, hook, `ui/index.html` = "old") and a staged dir with "new".
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let inst = d.path().join("inst");
        let st = d.path().join("staged");
        for (dir, v) in [(&inst, "old"), (&st, "new")] {
            write(&dir.join(EXE), v);
            write(&dir.join(HOOK), v);
            write(&dir.join("ui").join("index.html"), v);
        }
        write(&st.join("ui").join("js").join("a.js"), "new");
        (d, inst.join(EXE), st)
    }

    /// Real file operations with one step made to fail (after doing part of its work, the way
    /// a real failure can), counting spawns.
    struct TestOps {
        exe: PathBuf,
        fail: Option<&'static str>,
        spawned: u32,
        replaced: u32,
    }

    impl TestOps {
        fn new(exe: &Path, fail: Option<&'static str>) -> TestOps {
            TestOps {
                exe: exe.to_path_buf(),
                fail,
                spawned: 0,
                replaced: 0,
            }
        }
        fn failing(&mut self, step: &str) -> bool {
            // only the first call fails, so rollback's own calls go through
            if self.fail == Some(step) {
                self.fail = None;
                return true;
            }
            false
        }
    }

    impl InstallOps for TestOps {
        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            let step = if from.ends_with("ui") {
                "rename ui"
            } else {
                "rename hook"
            };
            if self.failing(step) {
                return Err(io::Error::other("in use"));
            }
            fs::rename(from, to)
        }
        fn copy_dir(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            if self.failing("copy ui") {
                write(&to.join("index.html"), "partial");
                return Err(io::Error::other("disk full"));
            }
            copy_dir(from, to)
        }
        fn copy_file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            let step = if to == hook_beside(&self.exe) {
                "copy hook"
            } else {
                "backup exe"
            };
            if self.failing(step) {
                write(to, "partial");
                return Err(io::Error::other("disk full"));
            }
            fs::copy(from, to).map(|_| ())
        }
        fn replace_exe(&mut self, new: &Path) -> io::Result<()> {
            self.replaced += 1;
            if self.failing("replace exe: missing") {
                fs::remove_file(&self.exe)?; // renamed away, new one never landed
                return Err(io::Error::other("copy failed"));
            }
            if self.failing("replace exe: new in place") {
                fs::copy(new, &self.exe)?; // landed, then the helper spawn failed
                return Err(io::Error::other("helper failed"));
            }
            fs::copy(new, &self.exe).map(|_| ())
        }
        fn spawn(&mut self) -> io::Result<()> {
            if self.failing("spawn") {
                return Err(io::Error::other("no"));
            }
            self.spawned += 1;
            Ok(())
        }
    }

    /// Every file under `dir` (relative path → contents), to compare whole trees.
    fn tree(dir: &Path) -> std::collections::BTreeMap<String, String> {
        fn walk(root: &Path, d: &Path, out: &mut std::collections::BTreeMap<String, String>) {
            for e in fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else {
                    let rel = p
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.insert(rel, read(&p));
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    #[test]
    fn relaunch_keeps_args_and_adds_the_flag_once() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            relaunch_args(&v(&["--dev"])),
            v(&["--dev", "--after-update"])
        );
        assert_eq!(
            relaunch_args(&v(&["--after-update", "--setup", "--dev"])),
            v(&["--dev", "--after-update"])
        );
        assert_eq!(relaunch_args(&[]), v(&["--after-update"]));
    }

    #[test]
    fn this_build_has_a_version() {
        assert!(parse_version(VERSION).is_some());
    }

    /// Under another name nobody would get the update.
    #[test]
    fn the_release_jobs_make_the_files_the_updaters_look_for() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let makes = |job: &str, zip: &str| job.split(|c: char| !(c.is_alphanumeric() || "-_.".contains(c))).any(|word| word == zip);
        let jobs: Vec<_> = [".github/workflows", "tools/public-ci"]
            .iter()
            .filter_map(|d| fs::read_dir(root.join(d)).ok())
            .flatten()
            .map(|f| f.unwrap().path())
            .collect();
        assert!(jobs.iter().any(|f| makes(&read(f), ASSET)), "{ASSET}");
        // a release job that serves installs from before the rename makes both names
        for job in jobs.iter().filter(|f| f.ends_with(".github/workflows/windows.yml")).map(|f| read(f)) {
            for zip in ["hud-windows.zip", "hud-macos-arm64.zip"] {
                assert!(makes(&job, zip) && makes(&job, &format!("claude-{zip}")), "{zip}");
            }
        }
    }

    #[test]
    fn install_swaps_everything_and_spawns() {
        let (_d, exe, st) = setup();
        let dir = exe.parent().unwrap().to_path_buf();
        let mut ops = TestOps::new(&exe, None);
        assert_eq!(install(&exe, &st, &mut ops), Ok(()));
        assert_eq!(ops.spawned, 1);
        assert_eq!(read(&exe), "new");
        assert_eq!(read(&dir.join(HOOK)), "new");
        assert_eq!(read(&dir.join("ui/index.html")), "new");
        assert_eq!(read(&dir.join("ui/js/a.js")), "new");
        assert_eq!(read(&dir.join("ui.old/index.html")), "old");
        assert_eq!(read(&dir.join(format!("{HOOK}.old"))), "old");
        assert_eq!(read(&dir.join(format!("{EXE}.old"))), "old");

        cleanup_leftovers(&exe, &dir.join("no-work"));
        assert!(!dir.join("ui.old").exists());
        assert!(!dir.join(format!("{HOOK}.old")).exists());
        assert!(!dir.join(format!("{EXE}.old")).exists());
        assert_eq!(read(&exe), "new");
        assert_eq!(read(&dir.join("ui/index.html")), "new");
    }

    /// An install from when it was called Claude HUD: everything that starts it names its files.
    fn setup_before() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let (d, exe, st) = setup();
        let before = exe.with_file_name(platform::NAMES_BEFORE.exe);
        fs::rename(&exe, &before).unwrap();
        fs::rename(hook_beside(&exe), hook_beside(&before)).unwrap();
        (d, before, st)
    }

    #[test]
    fn an_install_from_before_the_name_is_updated_under_its_own() {
        let (_d, exe, st) = setup_before();
        let dir = exe.parent().unwrap();
        assert_eq!(install(&exe, &st, &mut TestOps::new(&exe, None)), Ok(()));
        cleanup_leftovers(&exe, &dir.join("no-work"));
        let mut names: Vec<_> = tree(dir).into_iter().map(|(name, text)| (name.replace(".exe", ""), text)).collect();
        names.sort();
        assert_eq!(names, ["claude-hud", "claude-hud-hook", "ui/index.html", "ui/js/a.js"].map(|f| (f.into(), "new".into())));
    }

    /// A failure at `step` leaves the install dir exactly as it was before the update.
    fn rolls_back_at(step: &'static str, kind: &str) {
        for (_d, exe, st) in [setup(), setup_before()] {
            rolls_back((exe, st), step, kind);
        }
    }

    fn rolls_back((exe, st): (PathBuf, PathBuf), step: &'static str, kind: &str) {
        let dir = exe.parent().unwrap().to_path_buf();
        let before = tree(&dir);
        let mut ops = TestOps::new(&exe, Some(step));
        assert_eq!(
            install(&exe, &st, &mut ops),
            Err(kind.to_string()),
            "{step}"
        );
        assert_eq!(ops.fail, None, "{step} was never reached");
        assert_eq!(ops.spawned, 0, "{step}");
        assert_eq!(tree(&dir), before, "{step}");
    }

    #[test]
    fn failed_ui_rename_keeps_the_live_ui() {
        rolls_back_at("rename ui", "ui");
    }

    #[test]
    fn failed_ui_copy_restores_the_old_ui() {
        rolls_back_at("copy ui", "ui");
    }

    #[test]
    fn failed_hook_rename_keeps_the_live_hook() {
        rolls_back_at("rename hook", "hook");
    }

    #[test]
    fn failed_hook_copy_restores_the_old_hook() {
        rolls_back_at("copy hook", "hook");
    }

    #[test]
    fn failed_exe_backup_rolls_back() {
        rolls_back_at("backup exe", "exe");
    }

    #[test]
    fn exe_removed_by_a_failed_replace_is_restored() {
        rolls_back_at("replace exe: missing", "exe");
    }

    #[test]
    fn new_exe_left_by_a_failed_replace_is_swapped_back() {
        rolls_back_at("replace exe: new in place", "exe");
    }

    #[test]
    fn failed_spawn_puts_the_old_version_back() {
        rolls_back_at("spawn", "spawn");
    }

    #[test]
    fn install_without_an_old_ui_or_hook_rolls_back_to_nothing() {
        let (_d, exe, st) = setup();
        let dir = exe.parent().unwrap().to_path_buf();
        fs::remove_dir_all(dir.join("ui")).unwrap();
        fs::remove_file(dir.join(HOOK)).unwrap();
        let before = tree(&dir);
        let mut ops = TestOps::new(&exe, Some("spawn"));
        assert_eq!(install(&exe, &st, &mut ops), Err("spawn".to_string()));
        assert_eq!(tree(&dir), before);
    }

    #[test]
    fn missing_staged_parts_roll_back() {
        for (part, kind) in [("ui", "ui"), (HOOK, "hook")] {
            let (_d, exe, st) = setup();
            let dir = exe.parent().unwrap().to_path_buf();
            let p = st.join(part);
            if p.is_dir() {
                fs::remove_dir_all(p).unwrap();
            } else {
                fs::remove_file(p).unwrap();
            }
            let before = tree(&dir);
            let mut ops = TestOps::new(&exe, None);
            assert_eq!(install(&exe, &st, &mut ops), Err(kind.to_string()));
            assert_eq!(ops.replaced, 0);
            assert_eq!(tree(&dir), before, "{part}");
        }
    }

    /// A zip with the three parts, written with self_update's zip dependency.
    fn make_zip(path: &Path, with_hook: bool) {
        use std::io::Write;
        let f = fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let o = zip::write::SimpleFileOptions::default();
        let mut files = vec![(EXE, "exe"), ("ui/index.html", "<html>")];
        if with_hook {
            files.push((HOOK, "hook"));
        }
        for (name, body) in files {
            z.start_file(name, o).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }

    /// Sign `zip` into `out` with a test key and `context`, as `zipsign sign zip -c ...` does.
    fn sign(zip: &Path, out: &Path, context: &[u8]) -> [u8; 32] {
        let key = zipsign_api::SigningKey::from_bytes(&[7u8; 32]);
        let mut input = fs::File::open(zip).unwrap();
        let mut output = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(out)
            .unwrap();
        zipsign_api::sign::copy_and_sign_zip(
            &mut input,
            &mut output,
            std::slice::from_ref(&key),
            Some(context),
        )
        .unwrap();
        key.verifying_key().to_bytes()
    }

    #[test]
    fn empty_context_signature_verifies_and_the_signed_zip_extracts() {
        let d = tempfile::tempdir().unwrap();
        let plain = d.path().join("plain.zip");
        make_zip(&plain, true);
        let signed = d.path().join(ASSET);
        let pubkey = sign(&plain, &signed, b"");
        assert_eq!(verify_with(&signed, &pubkey), Ok(()));
        assert!(
            verify(&signed).is_err(),
            "the release key did not sign this"
        );
        let out = d.path().join("files");
        assert_eq!(stage(&signed, &out), Ok(()));
        assert_eq!(read(&out.join(EXE)), "exe");

        // signed for another context (e.g. the file name) is rejected
        let other = d.path().join("other.zip");
        let pubkey = sign(&plain, &other, ASSET.as_bytes());
        assert!(verify_with(&other, &pubkey).is_err());

        // a tampered byte after signing is rejected
        let mut bytes = fs::read(&signed).unwrap();
        let n = bytes.len();
        bytes[n - 30] ^= 0xff;
        let tampered = d.path().join("tampered.zip");
        fs::write(&tampered, bytes).unwrap();
        assert!(verify_with(&tampered, &sign(&plain, &d.path().join("x.zip"), b"")).is_err());
    }

    #[test]
    fn asks_the_releases_of_the_repository_it_was_built_from() {
        let of = |o: &str, n: &str| Some((o.to_string(), n.to_string()));
        assert_eq!(repo_of(None, Some("someone/HUD")), of("someone", "HUD"));
        assert_eq!(repo_of(of("a", "b"), Some("someone/HUD")), of("a", "b"), "update.repo wins");
        assert_eq!((repo_of(None, None), repo_of(None, Some("nonsense"))), (None, None), "built elsewhere: it asks nobody");
    }

    #[test]
    fn a_download_signed_with_another_key_is_not_unpacked() {
        let d = tempfile::tempdir().unwrap();
        let (plain, signed, out) = (d.path().join("plain.zip"), d.path().join(ASSET), d.path().join("files"));
        make_zip(&plain, true);
        let theirs = sign(&plain, &signed, b"");
        assert!(matches!(unpack(&signed, &out, &PUBKEY, "0.1.9"), Err(CheckErr::Signature(v)) if v == "0.1.9"));
        assert!(!out.exists(), "nothing of it is unpacked");
        assert!(unpack(&signed, &out, &theirs, "0.1.9").is_ok() && out.join(EXE).is_file());
    }

    #[test]
    fn unsigned_zip_fails_verification_and_stage_checks_contents() {
        let d = tempfile::tempdir().unwrap();
        let zip = d.path().join(ASSET);
        make_zip(&zip, true);
        assert!(verify(&zip).is_err());
        let out = d.path().join("files");
        assert_eq!(stage(&zip, &out), Ok(()));
        assert_eq!(read(&out.join("ui/index.html")), "<html>");

        let bad = d.path().join("bad.zip");
        make_zip(&bad, false);
        assert!(stage(&bad, &d.path().join("files2"))
            .unwrap_err()
            .contains(HOOK));
    }

    #[test]
    fn launch_agent_restarts_the_hud_after_a_relaunch_exit() {
        // whitespace-free, so a CRLF checkout (Windows CI) compares the same
        let plist: String = include_str!("../../../tools/com.claudehud.app.plist")
            .split_whitespace()
            .collect();
        assert!(plist.contains("<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/>"));
        assert_ne!(RELAUNCH_EXIT, 0);
    }

    #[test]
    #[cfg(unix)]
    fn stage_makes_both_binaries_executable() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let zip = d.path().join(ASSET);
        make_zip(&zip, true); // zip entries carry no unix mode
        let out = d.path().join("files");
        assert_eq!(stage(&zip, &out), Ok(()));
        for f in [EXE, HOOK] {
            assert_eq!(
                fs::metadata(out.join(f)).unwrap().permissions().mode() & 0o111,
                0o111,
                "{f}"
            );
        }
    }
}
