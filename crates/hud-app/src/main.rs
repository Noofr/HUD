#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use hud_app::commands::{self, tauri_cmds as t};
use hud_app::host::{self, App};
use hud_app::window::{NoopLayer, WindowLayer};
use hud_app::{platform, AppState};
use hud_core::config::Paths;
use hud_core::features::setup::Host;
use hud_core::logs::append_capped;
use hud_core::view::RegionKind;
use hud_core::{find_ui_dir, hook_setup, run, server_info, RunOptions, Started};
use std::sync::{Arc, OnceLock};
use tauri::{Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const USAGE: &str =
    "usage: hud-app [--dev] [--setup] [--show-region] | --install | --uninstall | --start | --version | --install-hook | --uninstall-hook";
/// A process started by the updater waits this long for the old one to exit.
const AFTER_UPDATE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// A web view that ends sooner than this after the start would do so again.
const SETTLED: std::time::Duration = std::time::Duration::from_secs(60);

/// How often to look whether the HUD is covered: often while it is, so it wakes as soon as it shows.
const LOOK_COVERED: std::time::Duration = std::time::Duration::from_millis(400);
const LOOK_SEEN: std::time::Duration = std::time::Duration::from_secs(1);

/// The layer handed to `AppState` before the window exists. It forwards to the native layer
/// attached right after the window is built (`WinLayer` on Windows, `MacLayer` on macOS);
/// elsewhere there is no clipping and `show` reveals the window.
#[derive(Default)]
struct HostLayer {
    window: OnceLock<tauri::WebviewWindow>,
    native: OnceLock<Arc<dyn WindowLayer>>,
}

impl WindowLayer for HostLayer {
    fn apply(&self, region: RegionKind, topmost: bool) {
        if let Some(l) = self.native.get() {
            l.apply(region, topmost);
        }
        NoopLayer.apply(region, topmost);
    }
    fn show(&self) {
        if let Some(l) = self.native.get() {
            l.show(); // never activates; Tauri's show() is not used with a native layer
            return;
        }
        if let Some(w) = self.window.get() {
            let _ = w.show();
        }
    }
    fn reapply_all(&self) {
        if let Some(l) = self.native.get() {
            l.reapply_all();
        }
    }
    fn reregion(&self, prev: Option<[f64; 2]>) {
        if let Some(l) = self.native.get() {
            l.reregion(prev);
        }
    }
    fn typing(&self, on: bool) {
        if let Some(l) = self.native.get() {
            l.typing(on);
        }
    }
    fn work_width_css(&self) -> f64 {
        if let Some(l) = self.native.get() {
            return l.work_width_css();
        }
        NoopLayer.work_width_css()
    }
    fn work_height_css(&self) -> f64 {
        if let Some(l) = self.native.get() {
            return l.work_height_css();
        }
        NoopLayer.work_height_css()
    }
    fn other_window(&self, raw: isize) {
        if let Some(l) = self.native.get() {
            l.other_window(raw);
        }
    }
    fn closing(&self) {
        if let Some(l) = self.native.get() {
            l.closing();
        }
    }
    fn covered(&self) -> bool {
        self.native.get().is_some_and(|l| l.covered())
    }
    fn cursor_in_widget(&self) -> bool {
        if let Some(l) = self.native.get() {
            return l.cursor_in_widget();
        }
        false
    }
}

fn main() -> anyhow::Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Some((code, said)) = hook_setup::cli(&argv) {
        platform::say(&said, false);
        std::process::exit(code);
    }
    let Ok(hud_app::Args {
        dev,
        show_region,
        after_update,
        setup,
        job,
    }) = hud_app::parse_args(&argv)
    else {
        platform::say(USAGE, false);
        std::process::exit(2);
    };
    if let Some(job) = job {
        std::process::exit(hud_app::install::cli(job));
    }
    let home = hud_core::machine::home()?;
    let paths = if dev { Paths::dev(&home) } else { Paths::live(&home) };
    // the program on Windows has nowhere to write to: without this nobody learns why it ended
    let (log, usual) = (paths.hud_log.clone(), std::panic::take_hook());
    std::panic::set_hook(Box::new(move |why| {
        append_capped(&log, &format!("broke down: {why}"));
        usual(why);
    }));
    let args = hud_app::Args { dev, show_region, after_update, setup, job };
    show(args, argv, home, &paths).inspect_err(|e| {
        append_capped(&paths.hud_log, &format!("ended: {e:#}"));
        platform::cannot_start(&format!("{e:#}"));
    })
}

/// Runs the HUD until it ends.
fn show(args: hud_app::Args, argv: Vec<String>, home: std::path::PathBuf, paths: &Paths) -> anyhow::Result<()> {
    let hud_app::Args { dev, show_region, after_update, setup, .. } = args;
    let ui_dir = find_ui_dir(&std::env::current_exe().unwrap_or_default())
        .ok_or_else(|| anyhow::anyhow!("cannot find the ui folder; set HUD_UI"))?;
    let hud = App::new(argv.clone(), dev);
    if let Some(installed) = hud.installed().filter(|_| setup && platform::by_hand()) {
        return hud_app::install::open_setup(&installed, paths).map_err(anyhow::Error::msg);
    }
    // before other threads run: on Linux it sets what the web view reads from the environment
    let builder = platform::prepare(tauri::Builder::default());
    if let Err(why) = platform::screen() {
        // one that runs already has a screen, and opens its setup window there
        anyhow::ensure!(tauri::async_runtime::block_on(server_info::already_running(&paths.server_info)), why);
    }
    let deadline = std::time::Instant::now() + AFTER_UPDATE_WAIT;
    let core = loop {
        let opts = RunOptions {
            dev,
            home: home.clone(),
            ui_dir: ui_dir.clone(),
            host: Some(hud.clone()),
        };
        match tauri::async_runtime::block_on(run(opts))? {
            Started::Running(h) => break h,
            // Relaunched by the updater: the old process may still be exiting.
            Started::AlreadyRunning if after_update && std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Started::AlreadyRunning => {
                if setup {
                    return hud_app::install::show_setup(paths).map_err(anyhow::Error::msg);
                }
                if after_update {
                    append_capped(&paths.hud_log, "update: relaunched copy gave up: the old HUD did not exit within 15 s");
                }
                println!("HUD is already running.");
                return Ok(());
            }
        }
    };
    let origin = format!("http://127.0.0.1:{}", core.port);
    // Diagnostics: `?show-region=1` makes the shell paint what the window region covers.
    let query = if show_region { "?show-region=1" } else { "" };
    let url = format!("{origin}/shell.html{query}#{}", core.token);
    let data_dir = platform::web_folder(&core.paths.data);
    let (token, setup) = (core.token.clone(), setup || core.fresh);

    let handle: Arc<OnceLock<tauri::AppHandle>> = Arc::new(OnceLock::new());
    let h2 = handle.clone();
    let emit = Arc::new(move |v: hud_core::view::View| {
        if let Some(app) = h2.get() {
            let _ = app.emit_to("main", "view", serde_json::json!({"state": v.as_str()}));
        }
    });
    let layer = Arc::new(HostLayer::default());
    let state = Arc::new(AppState::new(core, layer.clone(), emit));

    let state2 = state.clone();
    builder
        .manage(state.clone())
        .invoke_handler(tauri::generate_handler![
            t::get_settings,
            t::save_settings,
            t::widget_rect,
            t::move_widget,
            t::request_view,
            t::view_done,
            t::view_state,
            t::typing,
            t::ready,
            t::quit,
            t::hud_log
        ])
        .setup(move |app| {
            let _ = handle.set(app.handle().clone());
            // Only the shell served by our own core may call the app's commands.
            let mut cap = tauri::ipc::CapabilityBuilder::new("shell")
                .local(false)
                .remote(origin.clone())
                .window("main")
                .permission("core:default");
            for c in [
                "get-settings",
                "save-settings",
                "widget-rect",
                "move-widget",
                "request-view",
                "view-done",
                "view-state",
                "typing",
                "ready",
                "quit",
                "hud-log",
            ] {
                cap = cap.permission(format!("allow-{c}"));
            }
            app.add_capability(cap)?;
            let nav_origin = origin.clone();
            let (start_region, start_topmost) = state.current_window();
            platform::setup(app, state.core.player.clone());
            let builder =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse()?))
                    .title("HUD")
                    .transparent(true)
                    .decorations(false)
                    .shadow(false)
                    .resizable(false)
                    .skip_taskbar(true)
                    .focused(false)
                    .visible(false)
                    // A pinned widget is created topmost: raising it later needs foreground rights,
                    // which a HUD started by autostart or from a terminal does not have.
                    .always_on_top(start_topmost)
                    // Our own origin only; about:blank is how the dashboard unloads its Brain frame.
                    .on_navigation(move |u| u.as_str() == "about:blank" || host::own_page(&nav_origin, u))
                    .data_directory(data_dir.clone());
            let window = platform::dress(builder).build()?;
            let config = state.core.config.clone();
            let compact = Box::new(move || {
                let c = config.read().unwrap_or_else(|e| e.into_inner());
                (c.ui.compact, c.ui.widget_pos)
            });
            if let Some(native) = platform::attach(&window, compact, (start_region, start_topmost), state.core.paths.hud_log.clone())? {
                let _ = layer.native.set(native);
            }
            let (hud2, log, born) = (hud.clone(), state.core.paths.hud_log.clone(), std::time::Instant::now());
            platform::mend(&window, move || {
                append_capped(&log, "window: the web view ended");
                // again right after the start: without a window it would only keep requests waiting
                let done = if born.elapsed() > SETTLED { hud2.restart() } else { hud2.quit() };
                if let Err(e) = done {
                    append_capped(&log, &e);
                }
            })?;
            let _ = layer.window.set(window.clone());
            commands::init(&state);
            hud.runs(host::Running { app: app.handle().clone(), layer: layer.clone(), origin: origin.clone(), token, data: data_dir });
            hud_app::install::has_window(&state.core.paths); // whoever installs waits for this
            if setup {
                let (hud, log) = (hud.clone(), state.core.paths.hud_log.clone());
                std::thread::spawn(move || {
                    if let Err(e) = hud.window(true) {
                        append_capped(&log, &e);
                    }
                });
            }
            hud_app::update::start(state.clone(), app.handle().clone(), argv.clone());
            let s = state.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(if s.covered() { LOOK_COVERED } else { LOOK_SEEN });
                let before = s.covered();
                if let Some(on) = commands::look_covered(&s) {
                    if on != before {
                        let line = if on { "window: covered, resting" } else { "window: can be seen again" };
                        append_capped(&s.core.paths.hud_log, line);
                    }
                    let _ = window.eval(format!("window.hudCovered && window.hudCovered({on})"));
                }
            });
            let s = state.clone();
            let app_h = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use std::sync::atomic::{AtomicBool, Ordering};
                let pending = std::sync::Arc::new(AtomicBool::new(false));
                loop {
                    let wait = if s.covered() { 1000 } else { 100 }; // nobody can see a view change while covered
                    tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                    // The layer's Win32 calls must come from the UI thread; at most one tick waits for it.
                    if pending.swap(true, Ordering::SeqCst) {
                        continue;
                    }
                    let (s, p) = (s.clone(), pending.clone());
                    let _ = app_h.run_on_main_thread(move || {
                        commands::tick(&s);
                        commands::follow_settings(&s);
                        p.store(false, Ordering::SeqCst);
                    });
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())?
        .run(move |app, ev| {
            // Closed by the desktop: nobody would see what the HUD asks, though it may still have the setup window.
            if matches!(&ev, RunEvent::WindowEvent { label, event: WindowEvent::Destroyed, .. } if label == "main") {
                app.exit(0);
            }
            if matches!(ev, RunEvent::ExitRequested { .. } | RunEvent::Exit) {
                // From here on the window may be hidden or minimised without a fight.
                state2.layer.closing();
            }
            if let RunEvent::Exit = ev {
                commands::quit_cleanup(&state2);
                if hud_app::update::relaunch_requested() {
                    std::process::exit(hud_app::update::RELAUNCH_EXIT);
                }
            }
        });
    Ok(())
}
