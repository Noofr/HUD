//! What differs between the systems the app runs on: the window, starting again after an update, installing.
//! Each system's file offers the same names; see `hud_core::platform` for the rest.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use self::macos::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(not(any(target_os = "macos", windows)))]
mod linux;
#[cfg(not(any(target_os = "macos", windows)))]
pub use self::linux::*;

#[cfg(unix)]
mod unix;

/// What an installed HUD is called on this system. The hook program goes by the name of `exe` (`hook_beside`).
pub struct Names {
    pub exe: &'static str,
    /// The program's folder.
    pub folder: &'static str,
    /// What the user starts it with.
    pub entry: &'static str,
}

/// Tells the pages that nothing gets out of an add-on's frame. The page rules (`module_csp`) keep it from asking websites,
/// but neither from a video call nor from connecting early, so each system closes these in its web view, and the page
/// shows an installed add-on less where nobody has. `tools/ways-out` tries them all.
const CLOSED: &str = "window.hudClosed = true";

/// Whether the widget is compact, and where the user put it.
pub type Compact = Box<dyn Fn() -> (bool, Option<[f64; 2]>) + Send + Sync>;
