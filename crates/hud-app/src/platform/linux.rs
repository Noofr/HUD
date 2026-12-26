//! Linux, and any other system without a file of its own. What is not built yet says so.

mod installed;
mod window;

pub use self::installed::Installed;
pub use super::unix::*;

use super::{Compact, Names};
use crate::install::same_folder;
use crate::window::WindowLayer;
use hud_core::features::media::Media;
use hud_core::view::RegionKind;
use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder, Wry};
use webkit2gtk::{NetworkProxyMode, NetworkProxySettings, SettingsExt, WebViewExt, WebsiteDataManagerExt};

/// The release file for this system.
pub const ASSET: &str = "hud-linux-x86_64.zip";
/// A new install, and one from when it was called Claude HUD.
pub const NAMES: Names = Names { exe: EXE, folder: "hud-app", entry: "hud-app.desktop" };
pub const NAMES_BEFORE: Names = Names { exe: "claude-hud", folder: "claude-hud", entry: "claude-hud.desktop" };

/// The token stays in the settings file.
pub const TOKEN_FOR_ONE_VERSION: bool = false;

pub fn forget_entry(_: &str, _: &str) {}

/// Whether this copy may update itself; `Err` is the reason, for `update: off (...)`.
pub fn updater_gate(version: &str) -> Result<(), &'static str> {
    let installed = std::env::current_exe().ok().zip(Installed::mine().ok()).is_some_and(|(exe, hud)| same_folder(&exe, &hud.exe()));
    gate(version, std::env::consts::ARCH, installed)
}

/// Only an installed CI build (its version is not `0.0.0`), on a processor that there are releases for.
fn gate(version: &str, processor: &str, installed: bool) -> Result<(), &'static str> {
    match (version, processor, installed) {
        ("0.0.0", ..) => Err("local build"),
        (_, "x86_64", true) => Ok(()),
        (_, "x86_64", false) => Err("not the installed copy"),
        _ => Err("no releases for this processor"),
    }
}

/// Whether the system runs the installed HUD, and did not start this process: only the Mac does.
pub fn by_hand() -> bool {
    false
}

/// Starts the new version. One that ends at once with an error has not started: this system may lack a library that it
/// needs, or have one that is too old.
pub fn relaunch(exe: &Path, args: &[String]) -> io::Result<()> {
    let mut hud = spawn(exe, args)?;
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(end) = hud.try_wait()?.filter(|end| !end.success()) {
            return Err(io::Error::other(format!("it ended at once ({end})")));
        }
    }
    Ok(())
}

/// Puts `new` in the place of this program, which is at `exe`. Not with `self_replace`: that asks Linux where this program
/// is, and once it has been replaced, the answer is a file that does not exist. The way back is the second time.
pub fn replace_exe(exe: &Path, new: &Path) -> io::Result<()> {
    let beside = exe.with_extension("new");
    std::fs::copy(new, &beside).and_then(|_| std::fs::rename(&beside, exe)).inspect_err(|_| _ = std::fs::remove_file(&beside))
}

/// Whether there is a screen for the HUD; `Err` says what to do.
pub fn screen() -> Result<(), String> {
    gtk::init().map_err(|_| "There is no screen here. Run it in a terminal on the desktop, not over ssh.".into())
}

/// Loads the page again when its process has ended, for want of memory for example. `restart`: it ended again at once.
pub fn mend(window: &WebviewWindow, restart: impl Fn() + Send + 'static) -> tauri::Result<()> {
    const AT_ONCE: Duration = Duration::from_secs(10);
    window.with_webview(move |view| {
        let last = Cell::new(None::<Instant>);
        view.inner().connect_web_process_terminated(move |view, _| {
            if last.replace(Some(Instant::now())).is_none_or(|t| t.elapsed() > AT_ONCE) {
                view.reload();
            } else {
                restart();
            }
        });
    })
}

/// Tells the user how a job went.
pub fn say(text: &str, _alert: bool) {
    println!("{text}");
}

pub fn prepare(builder: tauri::Builder<Wry>) -> tauri::Builder<Wry> {
    // see `window`; without an X server GTK takes what there is
    gtk::gdk::set_allowed_backends("x11,*");
    // the setup window; the HUD's own is with its layer
    let setup = tauri::plugin::Builder::<Wry, ()>::new("setup-window").on_webview_ready(|page| {
        if page.label() == crate::host::WINDOW {
            let _ = page.with_webview(|view| window::draw(&view.inner(), || None));
        }
    });
    builder.plugin(setup.build())
}

pub fn setup(_app: &mut tauri::App, _player: Option<Arc<Media>>) {}

pub fn dress<M: Manager<Wry>>(builder: WebviewWindowBuilder<'_, Wry, M>) -> WebviewWindowBuilder<'_, Wry, M> {
    builder.focusable(false).initialization_script(super::CLOSED)
}

/// Closes the ways out of an add-on's frame, as on Windows: the HUD's pages load nothing from outside, so all that wants to
/// go there is sent to a proxy that does not exist; and there are no video calls. All windows share this.
fn close_ways_out(window: &WebviewWindow) -> anyhow::Result<()> {
    let (done, closed) = std::sync::mpsc::channel();
    window.with_webview(move |view| {
        let view = view.inner();
        let parts = WebViewExt::settings(&view).zip(view.website_data_manager());
        if let Some((settings, data)) = &parts {
            settings.set_enable_webrtc(false);
            let mut nowhere = NetworkProxySettings::new(Some("http://127.0.0.1:9"), &["127.0.0.1"]);
            data.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut nowhere));
        }
        let _ = done.send(parts.is_some());
    })?;
    // the window has just been made on this thread, so the answer is there
    anyhow::ensure!(closed.try_recv() == Ok(true), "the web view cannot be kept from the network");
    Ok(())
}

pub fn dress_setup<M: Manager<Wry>>(builder: WebviewWindowBuilder<'_, Wry, M>) -> WebviewWindowBuilder<'_, Wry, M> {
    builder
}

/// The layer that clips and places the window.
pub fn attach(window: &WebviewWindow, compact: Compact, start: (RegionKind, bool), _hud_log: PathBuf) -> anyhow::Result<Option<Arc<dyn WindowLayer>>> {
    close_ways_out(window)?;
    Ok(Some(window::LinuxLayer::attach(window.clone(), compact, start)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::{all, write};
    use crate::update::{install, RealOps};

    #[test]
    fn names_match_the_ci_zip() {
        assert_eq!((ASSET, EXE, HOOK), ("hud-linux-x86_64.zip", "hud-app", "hud-hook"));
    }

    #[test]
    fn only_an_installed_release_updates_itself() {
        assert_eq!(gate("0.1.42", "x86_64", true), Ok(()));
        assert_eq!(gate("0.0.0", "x86_64", true), Err("local build"));
        assert_eq!(gate("0.1.42", "x86_64", false), Err("not the installed copy"));
        assert_eq!(gate("0.1.42", "aarch64", true), Err("no releases for this processor"));
        assert!(updater_gate("0.1.42").is_err(), "a test is not the installed copy");
    }

    /// With real files and real programs.
    #[test]
    fn an_update_that_does_not_start_gives_way_to_the_version_from_before() {
        let t = tempfile::tempdir().unwrap();
        let (app, new) = (t.path().join("app"), t.path().join("new"));
        let version = |dir: &Path, script: &str| {
            for f in [EXE, HOOK, "ui/index.html"] {
                write(&dir.join(f), script);
                make_runnable(&dir.join(f)).unwrap();
            }
        };
        let exe = app.join(EXE);
        let update = || install(&exe, &new, &mut RealOps { exe: &exe, args: vec!["--after-update".into()] });
        version(&app, "old");
        let before = all(&app);
        // no program at all; and twice one that lacks a library, which ends like this
        for script in ["not a program", "#!/bin/sh\nexit 127", "#!/bin/sh\nexit 127"] {
            version(&new, script);
            assert_eq!(update(), Err("spawn".to_string()), "{script}");
            assert_eq!((std::fs::read_to_string(&exe).unwrap(), all(&app)), ("old".into(), before.clone()), "{script}");
        }
        version(&new, "#!/bin/sh\necho \"$PWD $*\" > ran");
        assert_eq!(update(), Ok(()));
        assert_eq!(std::fs::read_to_string(app.join("ran")).unwrap(), format!("{} --after-update\n", app.canonicalize().unwrap().display()));
    }
}
