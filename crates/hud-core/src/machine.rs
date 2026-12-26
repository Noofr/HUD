//! This computer: its name and the user's home folder.

use crate::platform;
use std::io;
use std::path::PathBuf;
use sysinfo::System;

/// The OS host name up to the first dot, the default `sync.machine`.
pub fn host_name() -> String {
    short_host(System::host_name().ok()).unwrap_or_else(|| platform::DEFAULT_NAME.into())
}

fn short_host(name: Option<String>) -> Option<String> {
    let short = name?.split('.').next()?.trim().to_string();
    (!short.is_empty()).then_some(short)
}

/// The user's home folder, for a program that cannot go on without it.
pub fn home() -> io::Result<PathBuf> {
    let var = platform::HOME_VAR;
    std::env::var_os(var).map(PathBuf::from).ok_or_else(|| io::Error::other(format!("{var} is not set")))
}

pub(crate) fn real_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[cfg(test)]
mod host_tests {
    #[test]
    fn host_name_is_short_and_trimmed() {
        assert_eq!(super::short_host(Some(" peer-a.local\n".into())).as_deref(), Some("peer-a"));
        assert_eq!(super::short_host(Some(" ".into())), None);
        assert_eq!(super::short_host(None), None);
    }
}
