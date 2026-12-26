//! Windows.

mod installed;
pub mod window;

pub use self::installed::Installed;

use super::{Compact, Names};
use crate::window::WindowLayer;
use hud_core::features::media::Media;
use hud_core::view::RegionKind;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, IsTerminal, Write};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder, Wry};

/// The release file for this system.
pub const ASSET: &str = "hud-windows.zip";
/// The programs in a download.
pub const EXE: &str = "hud-app.exe";
pub const HOOK: &str = "hud-hook.exe";
/// A new install, and one from when it was called Claude HUD.
pub const NAMES: Names = Names { exe: EXE, folder: "HUD", entry: "HUD.lnk" };
pub const NAMES_BEFORE: Names = Names { exe: "claude-hud.exe", folder: "Claude HUD", entry: "Claude HUD.lnk" };

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Every version can read what an earlier one stored.
pub const TOKEN_FOR_ONE_VERSION: bool = false;

pub fn forget_entry(_: &str, _: &str) {}

/// Whether this copy may update itself; `Err` is the reason, for `update: off (...)`.
pub fn updater_gate(version: &str) -> Result<(), &'static str> {
    if version == "0.0.0" {
        return Err("local build");
    }
    Ok(())
}

/// Whether the system runs the installed HUD, and did not start this process: only the Mac does.
pub fn by_hand() -> bool {
    false
}

/// Starts the new version, which outlives this one.
pub fn relaunch(exe: &Path, args: &[String]) -> io::Result<()> {
    let mut cmd = Command::new(exe);
    cmd.current_dir(exe.parent().unwrap_or(Path::new("."))); // or it would hold on to the folder this one was started in
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Leave a kill-on-close job (autostart, a terminal) so the new HUD outlives this
    // one; a job that forbids breakaway refuses the flag, so try again without it.
    cmd.creation_flags(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB);
    if cmd.spawn().is_ok() {
        return Ok(());
    }
    cmd.creation_flags(DETACHED_PROCESS);
    cmd.spawn().map(|_| ())
}

/// Puts `new` in the place of this program, which is at `exe`.
pub fn replace_exe(_exe: &Path, new: &Path) -> io::Result<()> {
    self_replace::self_replace(new)
}

/// Runs `start` while Windows keeps its own box about a program that cannot be loaded to itself: it would wait for a
/// click. A program started meanwhile inherits this.
pub fn no_error_boxes<T>(start: impl FnOnce() -> T) -> T {
    use ::windows::Win32::System::Diagnostics::Debug::{SetErrorMode, SEM_FAILCRITICALERRORS};
    // SAFETY: both calls only swap a flag word of this process, and the old one is put back.
    let before = unsafe { SetErrorMode(SEM_FAILCRITICALERRORS) };
    let done = start();
    // SAFETY: as above.
    unsafe { SetErrorMode(before) };
    done
}

/// Makes an unpacked file a program; here its name already does.
pub fn make_runnable(_file: &Path) -> io::Result<()> {
    Ok(())
}

pub fn prepare(builder: tauri::Builder<Wry>) -> tauri::Builder<Wry> {
    builder
}

pub fn setup(_app: &mut tauri::App, _player: Option<Arc<Media>>) {}

/// The HUD's pages load nothing from outside, so all that wants to go there is sent to a proxy that does not exist;
/// addresses of this machine never go through one. Calls need a word of their own, which had another name in older
/// versions. The first argument is what the window library sets when it gets none.
const ARGUMENTS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --proxy-server=http://127.0.0.1:9 --webrtc-ip-handling-policy=disable_non_proxied_udp --force-webrtc-ip-handling-policy=disable_non_proxied_udp";

/// The web view's own files. Their folder has another name for every set of `ARGUMENTS`: after an update the browser of
/// the HUD from before may still run on its folder, and a second one with other arguments does not start there.
pub fn web_folder(data: &Path) -> PathBuf {
    let mut arguments = DefaultHasher::new();
    ARGUMENTS.hash(&mut arguments);
    let mine = data.join(format!("webview-{:08x}", arguments.finish() as u32));
    for e in fs::read_dir(data).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with("webview") && e.path() != mine {
            let _ = fs::remove_dir_all(e.path()); // what is still in use goes at the next start
        }
    }
    mine
}

pub fn dress<M: Manager<Wry>>(builder: WebviewWindowBuilder<'_, Wry, M>) -> WebviewWindowBuilder<'_, Wry, M> {
    builder.additional_browser_args(ARGUMENTS).initialization_script(super::CLOSED)
}

/// The setup window is an ordinary one. All windows that share a data folder need the same arguments.
pub fn dress_setup<M: Manager<Wry>>(builder: WebviewWindowBuilder<'_, Wry, M>) -> WebviewWindowBuilder<'_, Wry, M> {
    builder.additional_browser_args(ARGUMENTS)
}

/// The layer that clips and places the window; `None` where the window is shown as it is.
pub fn attach(window: &WebviewWindow, compact: Compact, start: (RegionKind, bool), hud_log: PathBuf) -> anyhow::Result<Option<Arc<dyn WindowLayer>>> {
    let hwnd = window.hwnd()?.0 as isize;
    Ok(Some(window::WinLayer::attach(hwnd, compact, start, hud_log)))
}

/// Loads the page again when its process has ended, and calls `restart` when that did not help or the whole browser is gone:
/// the user would see an error page, and has nothing but the pages to end the HUD with.
pub fn mend(window: &WebviewWindow, restart: impl Fn() + Send + 'static) -> tauri::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    };
    use webview2_com::ProcessFailedEventHandler;
    const AT_ONCE: Duration = Duration::from_secs(10);
    let page = window.clone();
    window.with_webview(move |view| {
        let mut last: Option<Instant> = None;
        let heard = ProcessFailedEventHandler::create(Box::new(move |_, what| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            if let Some(what) = what {
                // SAFETY: `what` is good for the length of this call, and `kind` is ours to write to.
                unsafe { what.ProcessFailedKind(&mut kind)? };
            }
            let page_gone = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED;
            if page_gone && last.replace(Instant::now()).is_none_or(|t| t.elapsed() > AT_ONCE) {
                let page = page.clone();
                std::thread::spawn(move || page.reload()); // not from within the web view's own call
            } else if page_gone || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                restart();
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: called on the window's own thread, which `with_webview` sees to; the web view keeps the handler.
        let _ = unsafe { view.controller().CoreWebView2().and_then(|web| web.add_ProcessFailed(&heard, &mut token)) };
    })
}

/// Whether the HUD can show a window here: without Microsoft's web view it would run unseen. `Err` says what to do.
pub fn screen() -> Result<(), String> {
    tauri::webview_version().ok().filter(|v| !v.is_empty()).map(|_| ()).ok_or_else(|| {
        "Microsoft's WebView2 is missing, so the HUD cannot show anything. Install it from https://developer.microsoft.com/microsoft-edge/webview2/consumer/ and try again.".into()
    })
}

/// Tells the user how a job went. The program has no console of its own, so this goes to
/// the one of the shell that started it, or into a window when there is none (Settings, Apps).
pub fn say(text: &str, _alert: bool) {
    use ::windows::core::HSTRING;
    use ::windows::Win32::Foundation::HANDLE;
    use ::windows::Win32::Storage::FileSystem::{GetFileType, FILE_TYPE_DISK, FILE_TYPE_PIPE};
    use ::windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    use ::windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let out = io::stdout();
    // SAFETY: only asks what kind of handle this is; one that is none has no kind.
    let kind = unsafe { GetFileType(HANDLE(out.as_raw_handle())) };
    if out.is_terminal() || [FILE_TYPE_PIPE, FILE_TYPE_DISK].contains(&kind) {
        println!("{text}"); // a debug build, or a script that reads it
        return;
    }
    // SAFETY: a plain call that says whether there was a console.
    let console = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok();
    if let Some(mut out) = console.then(|| fs::OpenOptions::new().write(true).open("CONOUT$").ok()).flatten() {
        let _ = writeln!(out, "{text}");
        return;
    }
    // SAFETY: both texts live until the call returns.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("HUD"), MB_OK | MB_ICONINFORMATION) };
}

/// Says why the HUD ends: a double click would otherwise show nothing at all.
pub fn cannot_start(why: &str) {
    say(&format!("The HUD could not start: {why}"), true);
}

pub fn raw_window(window: &WebviewWindow) -> isize {
    window.hwnd().map_or(0, |h| h.0 as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_never_shares_the_folder_of_the_hud_from_before() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("webview/EBWebView")).unwrap();
        fs::write(d.path().join("config.json"), "{}").unwrap();
        let mine = web_folder(d.path());
        assert_ne!(mine, d.path().join("webview"));
        fs::create_dir_all(&mine).unwrap();
        assert_eq!(web_folder(d.path()), mine);
        assert!(mine.exists() && d.path().join("config.json").exists() && !d.path().join("webview").exists());
    }
}
