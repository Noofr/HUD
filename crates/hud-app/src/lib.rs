//! The HUD app: Tauri host around the core. Logic lives in plain functions
//! (`commands`) so it can be tested without a display.
pub mod commands;
pub mod host;
pub mod install;
pub mod platform;
pub mod update;
pub mod window;

use hud_core::view::{Effect, RegionKind, Target, View, ViewMachine};
use hud_core::RunHandle;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use window::WindowLayer;

/// Command-line flags of the app (the hook flags are handled before this).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    /// Use `~/.hud-app-dev` and the dev ports.
    pub dev: bool,
    /// Diagnostics: the shell paints its background so the window region is visible.
    pub show_region: bool,
    /// Started by the updater: wait for the old process to exit instead of giving up at once.
    pub after_update: bool,
    /// Open the setup window.
    pub setup: bool,
    /// Do this instead of running; always the only argument.
    pub job: Option<Job>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Install,
    Uninstall,
    /// Start the installed HUD.
    Start,
    /// Say which version this is. The updater asks a new version this before it installs it.
    Version,
}

/// Parse the app's flags; `Err` names the first argument that is unknown or does not belong there.
pub fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args::default();
    for s in argv {
        let job = match s.as_str() {
            "--install" => Job::Install,
            "--uninstall" => Job::Uninstall,
            "--start" => Job::Start,
            "--version" => Job::Version,
            flag => {
                match flag {
                    "--dev" => a.dev = true,
                    "--show-region" => a.show_region = true,
                    "--after-update" => a.after_update = true,
                    "--setup" => a.setup = true,
                    other => return Err(other.to_string()),
                }
                continue;
            }
        };
        if argv.len() > 1 {
            return Err(s.clone());
        }
        a.job = Some(job);
    }
    Ok(a)
}

/// Tells the shell page which view state to show (emits the `"view"` event).
pub type Emitter = Arc<dyn Fn(View) + Send + Sync>;

pub struct AppState {
    pub core: RunHandle,
    pub view: Mutex<ViewMachine>,
    pub layer: Arc<dyn WindowLayer>,
    pub shown: AtomicBool,
    pub emit: Emitter,
    /// Last region/topmost handed to the layer; only touched while `view` is locked.
    win: Mutex<(RegionKind, bool)>,
    started: Instant,
    /// `now_ms` of the last `move_widget` / `request_view` / `save_settings` / `typing` (the updater's idle rule).
    last_touch: AtomicU64,
    /// Looks in a row that found the window covered, and whether the page was told (`commands::look_covered`).
    pub(crate) covered_looks: AtomicU32,
    pub(crate) resting: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    /// Starts the view machine from `ui.view` and `ui.on_top` in the config.
    pub fn new(core: RunHandle, layer: Arc<dyn WindowLayer>, emit: Emitter) -> AppState {
        let (start, on_top) = {
            let c = core.config.read().unwrap_or_else(|e| e.into_inner());
            (if c.ui.view == "dashboard" { Target::Dashboard } else { Target::Widget }, c.ui.on_top)
        };
        let mut machine = ViewMachine::new(start);
        machine.set_on_top(on_top);
        let region = if start == Target::Dashboard { RegionKind::Full } else { RegionKind::Widget };
        let topmost = start == Target::Widget && on_top;
        AppState {
            core,
            view: Mutex::new(machine),
            layer,
            shown: AtomicBool::new(false),
            emit,
            win: Mutex::new((region, topmost)),
            started: Instant::now(),
            last_touch: AtomicU64::new(0),
            covered_looks: AtomicU32::new(0),
            resting: AtomicBool::new(false),
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// The shell moved the widget, asked for a view or saved settings, or the user types.
    pub fn touch(&self) {
        self.last_touch.store(self.now_ms(), Ordering::SeqCst);
    }

    /// The user can see none of the HUD: the page rests and the loops run slowly.
    pub fn covered(&self) -> bool {
        self.resting.load(Ordering::SeqCst)
    }

    pub fn last_touch_ms(&self) -> u64 {
        self.last_touch.load(Ordering::SeqCst)
    }

    pub fn view_state(&self) -> View {
        lock(&self.view).state()
    }

    /// Locks the machine; callers hand the guard back to `apply_effects`.
    pub(crate) fn lock_view(&self) -> MutexGuard<'_, ViewMachine> {
        lock(&self.view)
    }

    /// Apply effects in order. Call while holding the view lock and do not await in between.
    pub(crate) fn apply_effects(&self, fx: Vec<Effect>) {
        let mut win = lock(&self.win);
        for e in fx {
            match e {
                Effect::Region(r) => {
                    win.0 = r;
                    self.layer.apply(win.0, win.1);
                }
                Effect::Topmost(t) => {
                    win.1 = t;
                    self.layer.apply(win.0, win.1);
                }
                Effect::Page(v) => (self.emit)(v),
                Effect::Save(t) => {
                    let mut c = self.core.config.write().unwrap_or_else(|e| e.into_inner());
                    c.ui.view = if t == Target::Dashboard { "dashboard" } else { "widget" }.into();
                    if let Err(err) = c.save(&self.core.paths.config) {
                        hud_core::logs::append_capped(&self.core.paths.hud_log, &format!("save config: {err}"));
                    }
                }
            }
        }
    }

    /// The region shown and whether the window stays on top.
    pub fn current_window(&self) -> (RegionKind, bool) {
        *lock(&self.win)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_flags() {
        assert_eq!(parse_args(&[]), Ok(Args::default()));
        assert_eq!(parse_args(&v(&["--show-region"])), Ok(Args { show_region: true, ..Args::default() }));
        assert_eq!(
            parse_args(&v(&["--dev", "--show-region"])),
            Ok(Args { dev: true, show_region: true, ..Args::default() })
        );
        assert_eq!(
            parse_args(&v(&["--dev", "--after-update"])),
            Ok(Args { dev: true, after_update: true, ..Args::default() })
        );
        assert_eq!(parse_args(&v(&["--dev", "--setup"])), Ok(Args { dev: true, setup: true, ..Args::default() }));
        for (flag, job) in [("--install", Job::Install), ("--uninstall", Job::Uninstall), ("--start", Job::Start), ("--version", Job::Version)] {
            assert_eq!(parse_args(&v(&[flag])), Ok(Args { job: Some(job), ..Args::default() }));
            assert_eq!(parse_args(&v(&["--dev", flag])), Err(flag.to_string()), "always the user's own HUD");
        }
        assert_eq!(parse_args(&v(&["--dev", "--bogus"])), Err("--bogus".to_string()));
    }
}
