//! The installed HUD on Windows: the program under `Programs`, shortcuts in the Start menu and in Startup, and its line
//! under Settings, Apps.
use super::Names;
use crate::install::{clear, ended, gone, names, same_folder, Shell, System};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Installed {
    /// `%LOCALAPPDATA%` and `%APPDATA%`.
    local: PathBuf,
    roaming: PathBuf,
    pub(crate) names: &'static Names,
    /// Added to the name of its registry key, for tests.
    key_end: &'static str,
    shell: Box<dyn Shell>,
}

fn programs(local: &Path, names: &Names) -> PathBuf {
    local.join("Programs").join(names.folder)
}

impl Installed {
    pub fn mine() -> Result<Installed, String> {
        let folder = |var: &str| std::env::var_os(var).map(PathBuf::from).ok_or_else(|| format!("{var} is not set"));
        let local = folder("LOCALAPPDATA")?;
        Ok(Installed { names: names(|n| programs(&local, n)), local, roaming: folder("APPDATA")?, key_end: "", shell: Box::new(System) })
    }

    /// For tests: folders of its own.
    #[doc(hidden)]
    pub fn under(root: &Path, shell: Box<dyn Shell>) -> Installed {
        let local = root.join("Local");
        Installed { names: names(|n| programs(&local, n)), local, roaming: root.join("Roaming"), key_end: " test", shell }
    }

    pub fn dir(&self) -> PathBuf {
        programs(&self.local, self.names)
    }
    fn menu(&self) -> PathBuf {
        self.roaming.join(r"Microsoft\Windows\Start Menu\Programs").join(self.names.entry)
    }
    fn at_login(&self) -> PathBuf {
        self.roaming.join(r"Microsoft\Windows\Start Menu\Programs\Startup").join(self.names.entry)
    }

    /// Does the HUD start when the user signs in? `None` when it is not installed.
    pub fn login(&self) -> Option<bool> {
        self.exe().exists().then(|| self.at_login().exists())
    }

    pub fn set_login(&self, on: bool) -> Result<(), String> {
        if on {
            self.shortcut(&self.at_login())
        } else {
            gone(fs::remove_file(self.at_login()))
        }
    }

    fn shortcut(&self, at: &Path) -> Result<(), String> {
        let failed = |e: &dyn std::fmt::Display| format!("creating the shortcut: {e}");
        fs::create_dir_all(at.parent().unwrap_or(at)).map_err(|e| failed(&e))?;
        let mut link = mslnk::ShellLink::new(self.exe()).map_err(|e| failed(&e))?;
        link.set_working_dir(Some(self.dir().to_string_lossy().into_owned()));
        link.create_lnk(at).map_err(|e| failed(&e))
    }

    /// Makes the shortcuts and the line under Settings, Apps. After the first time the user's choice about the login stays.
    pub fn enter(&self, first: bool) -> Result<(), String> {
        // Unpacking by hand marks the files as from the internet, and copying keeps the mark: SmartScreen may then stop the HUD
        // at sign-in. The user has already let this program run.
        for program in [self.exe(), self.hook()] {
            let _ = fs::remove_file(mark_of(&program));
        }
        self.shortcut(&self.menu())?;
        if first || self.at_login().exists() {
            self.shortcut(&self.at_login())?;
        }
        let (exe, dir) = (self.exe().to_string_lossy().into_owned(), self.dir().to_string_lossy().into_owned());
        let remove = format!("\"{exe}\" --uninstall");
        for (name, kind, value) in [
            ("DisplayName", "REG_SZ", "HUD"),
            ("DisplayIcon", "REG_SZ", exe.as_str()),
            ("InstallLocation", "REG_SZ", dir.as_str()),
            ("UninstallString", "REG_SZ", remove.as_str()),
            ("NoModify", "REG_DWORD", "1"),
            ("NoRepair", "REG_DWORD", "1"),
        ] {
            // without this line the HUD still runs, and `--uninstall` still removes it
            self.reg(&["add", &self.registry(), "/v", name, "/t", kind, "/d", value, "/f"]);
        }
        Ok(())
    }

    fn registry(&self) -> String {
        format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{}{}", self.names.folder, self.key_end)
    }

    fn reg(&self, args: &[&str]) -> bool {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        self.shell.run(&format!(r"{root}\System32\reg.exe"), args)
    }

    pub fn start(&self) -> Result<(), String> {
        self.shell.start(&self.exe()).map_err(|e| format!("starting the HUD: {e}"))
    }

    pub fn stop(&self) -> Result<(), String> {
        // a hook that waits for an answer lives a little longer than the HUD
        [self.exe(), self.hook()].iter().try_for_each(|p| ended(p))
    }

    /// Removes what `enter` made.
    pub fn leave(&self) -> Result<(), String> {
        gone(fs::remove_file(self.at_login()))?;
        gone(fs::remove_file(self.menu()))?;
        self.reg(&["delete", &self.registry(), "/f"]);
        Ok(())
    }

    /// Removes the program, also when it is the one that runs this.
    pub fn clear(&self) -> Result<(), String> {
        let dir = self.dir();
        if std::env::current_exe().is_ok_and(|e| e.parent().is_some_and(|p| same_folder(p, &dir))) {
            // Windows deletes no folder that a program runs in, and the helper that waits for this one's end starts in the same
            let failed = |e: std::io::Error| format!("removing the program: {e}");
            std::env::set_current_dir(&self.local).map_err(failed)?;
            // nor a program that runs: that one is moved away, and deleted once it has ended
            self_replace::self_delete_outside_path(&dir).map_err(failed)?;
        }
        clear(&dir)
    }
}

/// The stream beside a file's bytes in which Windows keeps where the file is from.
fn mark_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(":Zone.Identifier");
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::{download, put, write, Heard};
    use crate::install::RUNNING;

    #[test]
    fn makes_the_shortcuts_and_the_line_in_settings() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(t.path(), Box::new(heard.clone()));
        put(&hud, &download(t.path(), "1")).unwrap();
        assert!(hud.menu().is_file() && hud.at_login().is_file());
        let ran = heard.take();
        let remove = format!("/v UninstallString /t REG_SZ /d \"{}\" --uninstall /f", hud.exe().display());
        assert!(ran.iter().any(|l| l.starts_with("reg.exe add") && l.contains(r"Uninstall\HUD test") && l.ends_with(&remove)), "{ran:?}");
        assert_eq!(ran.last().unwrap(), "start hud-app.exe");
        hud.set_login(false).unwrap();
        hud.set_login(false).unwrap();
        assert_eq!((hud.login(), hud.menu().is_file()), (Some(false), true));
        hud.set_login(true).unwrap();
        assert_eq!(hud.login(), Some(true));
    }

    /// The registry takes a value with quotes and spaces as it is.
    #[test]
    fn the_real_registry_keeps_the_line() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(System));
        write(&hud.exe(), "exe");
        hud.enter(false).unwrap();
        let out = std::process::Command::new("reg.exe").args(["query", &hud.registry(), "/v", "UninstallString"]).output().unwrap();
        hud.leave().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(text.contains(&format!("\"{}\" --uninstall", hud.exe().display())), "{text}");
        assert!(!hud.reg(&["query", &hud.registry()]), "gone again");
    }

    #[test]
    fn the_installed_programs_are_not_marked_as_from_the_internet() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        let src = download(t.path(), "1");
        for name in [super::super::EXE, super::super::HOOK] {
            fs::write(mark_of(&src.join(name)), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        }
        put(&hud, &src).unwrap();
        for name in [super::super::EXE, super::super::HOOK] {
            assert!(!mark_of(&hud.dir().join(name)).exists(), "{name}");
            assert!(mark_of(&src.join(name)).exists(), "the download is left as it is");
        }
    }

    #[test]
    fn waits_for_a_hook_that_still_runs() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(hud.dir().join(crate::platform::HOOK)).unwrap();
        let ends = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            drop(held);
        });
        put(&hud, &download(t.path(), "2")).unwrap();
        ends.join().unwrap();
        assert_eq!(fs::read_to_string(hud.exe()).unwrap(), "2");
    }

    #[test]
    fn a_program_that_runs_is_not_replaced() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        // held open for reading only, as Windows does with a program that runs
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(hud.exe()).unwrap();
        assert_eq!(put(&hud, &download(t.path(), "2")), Err(RUNNING.into()));
        drop(held);
        assert_eq!(fs::read_to_string(hud.exe()).unwrap(), "1");
    }
}
