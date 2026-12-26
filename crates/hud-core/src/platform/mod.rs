//! What differs between the systems the HUD runs on. Each system's file offers the same names, so the rest of the
//! program uses them without asking which system it is on (`tests/one_place.rs` checks that). What a system does
//! not have yet answers "not available".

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

/// Which system this is, for code that writes different commands for each and is tested for all of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Os {
    Mac,
    Windows,
    Other,
}
