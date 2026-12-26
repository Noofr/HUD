//! macOS.

mod installed;
pub mod window;

pub use self::installed::Installed;
pub use super::unix::*;

use super::{Compact, Names};
use crate::window::WindowLayer;
use hud_core::features::media::Media;
use hud_core::view::RegionKind;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{msg_send, sel, MainThreadMarker};
use objc2_core_foundation::{CFDictionary, CFNotificationCenter, CFNotificationSuspensionBehavior, CFString};
use objc2_foundation::{NSArray, NSString};
use std::ffi::c_void;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder, Wry};

/// The release file for this system.
pub const ASSET: &str = "hud-macos-arm64.zip";
/// A new install, and one from when it was called Claude HUD.
pub const NAMES: Names = Names { exe: EXE, folder: "HUD", entry: "HUD.app" };
pub const NAMES_BEFORE: Names = Names { exe: "claude-hud", folder: "claude-hud", entry: "Claude HUD.app" };
/// The LaunchAgent that runs the HUD (`tools/com.claudehud.app.plist`).
const LAUNCHD_LABEL: &str = "com.claudehud.app";

/// The Keychain gives a token only to the version that stored it: for any other, after each update, it waits for the
/// user's answer.
pub const TOKEN_FOR_ONE_VERSION: bool = true;

/// Removes what an earlier version stored. Changing it would wait for the user's answer; the system's own tool may remove it.
pub fn forget_entry(service: &str, user: &str) {
    let mut tool = Command::new("/usr/bin/security");
    tool.args(["delete-generic-password", "-s", service, "-a", user]);
    let _ = tool.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Whether this copy may update itself; `Err` is the reason, for `update: off (...)`.
pub fn updater_gate(version: &str) -> Result<(), &'static str> {
    gate(version, std::env::var("XPC_SERVICE_NAME").ok().as_deref())
}

/// Only a CI build (its version is not `0.0.0`) that the LaunchAgent started (`XPC_SERVICE_NAME` is its label).
fn gate(version: &str, xpc_service: Option<&str>) -> Result<(), &'static str> {
    if version == "0.0.0" {
        return Err("local build");
    }
    if xpc_service != Some(LAUNCHD_LABEL) {
        return Err("not started by launchd");
    }
    Ok(())
}

/// Whether the system runs the installed HUD, and did not start this process.
pub fn by_hand() -> bool {
    std::env::var("XPC_SERVICE_NAME").map_or(true, |name| name != LAUNCHD_LABEL)
}

/// Starts the new version. For an installed copy launchd does it, with the arguments it knows, when this one exits with
/// `RELAUNCH_EXIT`.
pub fn relaunch(exe: &Path, args: &[String]) -> io::Result<()> {
    if !by_hand() {
        crate::update::exit_for_relaunch();
        return Ok(());
    }
    spawn(exe, args).map(|_| ())
}

/// Puts `new` in the place of this program, which is at `exe`.
pub fn replace_exe(_exe: &Path, new: &Path) -> io::Result<()> {
    self_replace::self_replace(new)
}

/// The window library loads a page again by itself when its process has ended.
pub fn mend(_: &tauri::WebviewWindow, _: impl Fn() + Send + 'static) -> tauri::Result<()> {
    Ok(())
}

/// Whether the HUD can show a window here; a Mac always can.
pub fn screen() -> Result<(), String> {
    Ok(())
}

/// Tells the user how a job went; `alert`: in a message too, unless a terminal shows it.
pub fn say(text: &str, alert: bool) {
    println!("{text}");
    if alert && !io::stdout().is_terminal() {
        let ask = ["-e", "on run what", "-e", "display alert \"HUD\" message (item 1 of what)", "-e", "end run", text];
        // it outlives this program, so it must not hold on to what whoever started this reads
        let _ = Command::new("/usr/bin/osascript").args(ask).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

/// Launching must not pull the foreground away from whatever app the user is in.
pub fn prepare(builder: tauri::Builder<Wry>) -> tauri::Builder<Wry> {
    builder.activate_ignoring_other_apps(false)
}

/// No Dock icon or app menu: the HUD is a desktop widget, not an app.
pub fn setup(app: &mut tauri::App, player: Option<Arc<Media>>) {
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    if let Some(p) = player {
        hear(p, &ANNOUNCED);
    }
}

/// What Spotify and Music tell every program when a song starts, stops or changes.
const ANNOUNCED: [&str; 2] = ["com.spotify.client.PlaybackStateChanged", "com.apple.Music.playerInfo"];

/// Passes these announcements on for as long as the app runs. They arrive on the main thread, while its loop runs.
pub fn hear(player: Arc<Media>, names: &[&str]) {
    unsafe extern "C-unwind" fn heard(_: *mut CFNotificationCenter, player: *mut c_void, _: *const CFString, _: *const c_void, _: *const CFDictionary) {
        // SAFETY: the pointer given to `add_observer` below, which is never freed.
        unsafe { &*player.cast::<Media>() }.announced();
    }
    let Some(center) = CFNotificationCenter::distributed_center() else { return };
    let player = Arc::into_raw(player).cast::<c_void>();
    for name in names {
        // SAFETY: `heard` has the type the system calls, and `player` lives as long as the program.
        // At once: the system holds these back from a program that is not in front, which the HUD never is.
        unsafe { center.add_observer(player, Some(heard), Some(&CFString::from_str(name)), std::ptr::null(), CFNotificationSuspensionBehavior::DeliverImmediately) };
    }
}

/// WebKit's switches for connecting early and for video calls.
const SWITCHES: [&str; 2] = ["LinkPreconnect", "PeerConnectionEnabled"];

/// Those switches, when this macOS has them all. They are not part of WebKit's public interface, so this asks for each
/// step before taking it. WebKit ends a program that asks for them on another thread than the main one.
pub fn switches(_: MainThreadMarker) -> Option<Vec<Retained<AnyObject>>> {
    let prefs = AnyClass::get(c"WKPreferences")?;
    // SAFETY: both only ask whether a method is there.
    let there: (bool, bool) = unsafe { (msg_send![prefs, respondsToSelector: sel!(_features)], msg_send![prefs, instancesRespondToSelector: sel!(_setEnabled:forFeature:)]) };
    if there != (true, true) {
        return None;
    }
    // SAFETY: a list of objects that each have a `key`, since WebKit has this method.
    let all: Retained<NSArray<AnyObject>> = unsafe { msg_send![prefs, _features] };
    let of = |name: &str| {
        all.iter().find(|f| {
            // SAFETY: as above.
            let key: Option<Retained<NSString>> = unsafe { msg_send![&**f, key] };
            key.is_some_and(|k| k.to_string() == name)
        })
    };
    SWITCHES.iter().map(|name| of(name)).collect()
}

/// Switches them off for this window.
fn close_ways_out(window: &WebviewWindow) -> tauri::Result<()> {
    window.with_webview(|view| {
        let view = view.inner().cast::<AnyObject>();
        for switch in MainThreadMarker::new().and_then(switches).unwrap_or_default() {
            // SAFETY: Tauri hands out this window's live WKWebView on the main thread; its configuration shares its
            // preferences, and `switches` made sure that they have this method.
            unsafe {
                let config: Retained<AnyObject> = msg_send![view, configuration];
                let prefs: Retained<AnyObject> = msg_send![&*config, preferences];
                let _: () = msg_send![&*prefs, _setEnabled: false, forFeature: &*switch];
            }
        }
    })
}

/// Never key (no focus stealing); the first click on the inactive widget still lands.
pub fn dress<M: Manager<Wry>>(builder: WebviewWindowBuilder<'_, Wry, M>) -> WebviewWindowBuilder<'_, Wry, M> {
    let builder = if MainThreadMarker::new().and_then(switches).is_some() { builder.initialization_script(super::CLOSED) } else { builder };
    builder
        .focusable(false)
        .accept_first_mouse(true)
        // The HUD sits below other apps' windows, so WebKit thinks it is hidden and stops animation
        // frames: the music gradient never drew. Keep it running (macOS 14+).
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
}

/// The setup window is an ordinary one.
pub fn dress_setup<M: Manager<Wry>>(builder: WebviewWindowBuilder<'_, Wry, M>) -> WebviewWindowBuilder<'_, Wry, M> {
    builder
}

/// The layer that clips and places the window; `None` where the window is shown as it is. `start` is what the app
/// starts with, so a pinned start is never ordered in at desktop level.
pub fn attach(window: &WebviewWindow, compact: Compact, start: (RegionKind, bool), _hud_log: PathBuf) -> anyhow::Result<Option<Arc<dyn WindowLayer>>> {
    close_ways_out(window)?;
    Ok(Some(window::MacLayer::attach(window.clone(), compact, start)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_ci_zip() {
        assert_eq!((ASSET, EXE, HOOK), ("hud-macos-arm64.zip", "hud-app", "hud-hook"));
    }

    #[test]
    fn only_ci_builds_under_launchd_update_themselves() {
        assert_eq!(gate("0.1.42", Some("com.claudehud.app")), Ok(()));
        assert_eq!(gate("0.0.0", Some("com.claudehud.app")), Err("local build"));
        assert_eq!(gate("0.1.42", None), Err("not started by launchd"));
        assert_eq!(gate("0.1.42", Some("com.apple.Terminal")), Err("not started by launchd"));
    }
}
