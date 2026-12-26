//! The installed HUD on a Mac: the program in Application Support, a LaunchAgent that runs it, and an app to start it by hand.
//!
//! The HUD always runs under launchd, which starts it again after an update. launchd also starts whatever lies in
//! `LaunchAgents` when the user signs in (`KeepAlive` in the job implies that), so while the user does not want that, the
//! job's file rests beside the program, and is loaded from there.
use super::{Names, LAUNCHD_LABEL};
use crate::install::{clear, gone, names, Shell, System};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const JOB: &str = include_str!("../../../../../tools/com.claudehud.app.plist");
const ICON: &[u8] = include_bytes!("../../../icons/icon.icns");
/// How the app that only starts the HUD is told from another one of that name.
const STARTER: &str = "com.claudehud.starter";

pub struct Installed {
    home: PathBuf,
    /// The job's name.
    label: String,
    pub(crate) names: &'static Names,
    shell: Box<dyn Shell>,
}

fn said(what: &str) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

fn xml(p: &Path) -> String {
    p.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn support(home: &Path, names: &Names) -> PathBuf {
    home.join("Library/Application Support").join(names.folder)
}

impl Installed {
    pub fn mine() -> Result<Installed, String> {
        let home = hud_core::machine::home().map_err(|e| e.to_string())?;
        Ok(Installed { names: names(|n| support(&home, n).join("app")), home, label: LAUNCHD_LABEL.into(), shell: Box::new(System) })
    }

    /// For tests: a home folder of its own.
    #[doc(hidden)]
    pub fn under(home: &Path, shell: Box<dyn Shell>) -> Installed {
        Installed { names: names(|n| support(home, n).join("app")), home: home.into(), label: "com.claudehud.test".into(), shell }
    }

    fn support(&self) -> PathBuf {
        support(&self.home, self.names)
    }
    pub fn dir(&self) -> PathBuf {
        self.support().join("app")
    }
    fn at_login(&self) -> PathBuf {
        self.home.join("Library/LaunchAgents").join(format!("{}.plist", self.label))
    }
    fn resting(&self) -> PathBuf {
        self.support().join(format!("{}.plist", self.label))
    }
    fn starter(&self) -> PathBuf {
        self.home.join("Applications").join(self.names.entry)
    }
    fn log(&self) -> PathBuf {
        self.home.join("Library/Logs").join(format!("{}.log", self.names.folder))
    }

    /// Does the HUD start when the user signs in? `None` when it is not installed.
    pub fn login(&self) -> Option<bool> {
        let on = self.at_login().exists();
        (on || self.resting().exists()).then_some(on)
    }

    pub fn set_login(&self, on: bool) -> Result<(), String> {
        match self.login() {
            None => return Err("This copy is not installed".into()),
            Some(now) if now == on => return Ok(()),
            _ => {}
        }
        let (from, to) = if on { (self.resting(), self.at_login()) } else { (self.at_login(), self.resting()) };
        fs::create_dir_all(to.parent().unwrap_or(&to)).and_then(|()| fs::rename(from, to)).map_err(said("start at login"))
    }

    /// Writes the job and the app that starts it. The user's choice about the login stays.
    pub fn enter(&self, _first: bool) -> Result<(), String> {
        let (dir, job) = (self.dir(), if self.login() == Some(false) { self.resting() } else { self.at_login() });
        let text = JOB
            .replace(LAUNCHD_LABEL, &self.label)
            .replace("__BIN__", &xml(&self.exe()))
            .replace("__APPDIR__", &xml(&dir))
            .replace("__LOG__", &xml(&self.log()))
            .replace("__HOME__", &xml(&self.home));
        // The user has already let this program run, so its parts need not be allowed one by one.
        self.shell.run("/usr/bin/xattr", &["-dr", "com.apple.quarantine", &dir.to_string_lossy()]);
        let write = |p: &Path, bytes: &[u8]| {
            fs::create_dir_all(p.parent().unwrap_or(p))?;
            let tmp = p.with_extension("tmp");
            fs::write(&tmp, bytes)?;
            fs::rename(&tmp, p)
        };
        fs::create_dir_all(self.log().parent().unwrap_or(&dir)).map_err(said("the log folder"))?;
        write(&job, text.as_bytes()).map_err(said("start at login"))?;
        let app = self.starter();
        if app.exists() && !self.is_ours(&app) {
            return Ok(()); // somebody else's: the HUD runs without it
        }
        let info = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>{STARTER}</string>
  <key>CFBundleName</key><string>HUD</string>
  <key>CFBundleExecutable</key><string>start</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSUIElement</key><true/>
  <key>LSArchitecturePriority</key><array><string>arm64</string></array>
</dict></plist>
"#
        );
        let quoted = self.exe().to_string_lossy().replace('\'', r"'\''");
        let start = app.join("Contents/MacOS/start");
        write(&app.join("Contents/Info.plist"), info.as_bytes())
            .and_then(|()| write(&app.join("Contents/Resources/icon.icns"), ICON))
            .and_then(|()| write(&start, format!("#!/bin/sh\nexec '{quoted}' --start\n").as_bytes()))
            .and_then(|()| super::make_runnable(&start))
            .map_err(said("the app in Applications"))
    }

    fn is_ours(&self, app: &Path) -> bool {
        fs::read_to_string(app.join("Contents/Info.plist")).is_ok_and(|t| t.contains(STARTER))
    }

    /// The session of the user whose home folder this is.
    fn session(&self) -> Result<String, String> {
        Ok(format!("gui/{}", fs::metadata(&self.home).map_err(said("the home folder"))?.uid()))
    }

    fn launchctl(&self, args: &[&str]) -> bool {
        self.shell.run("/bin/launchctl", args)
    }

    pub fn start(&self) -> Result<(), String> {
        let session = self.session()?;
        let job = format!("{session}/{}", self.label);
        let done = if self.launchctl(&["print", &job]) {
            self.launchctl(&["kickstart", &job])
        } else {
            let file = if self.login() == Some(false) { self.resting() } else { self.at_login() };
            self.launchctl(&["bootstrap", &session, &file.to_string_lossy()])
        };
        done.then_some(()).ok_or_else(|| "macOS did not start the HUD. Sign out and in again, then try once more.".into())
    }

    /// Ends the HUD and waits until launchd has let it go.
    pub fn stop(&self) -> Result<(), String> {
        let job = format!("{}/{}", self.session()?, self.label);
        let loaded = || self.launchctl(&["print", &job]);
        if !loaded() {
            return Ok(());
        }
        self.launchctl(&["bootout", &job]);
        for _ in 0..40 {
            if !loaded() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Err("The running HUD did not end".into())
    }

    /// Removes what `enter` made.
    pub fn leave(&self) -> Result<(), String> {
        for f in [self.at_login(), self.resting(), self.log()] {
            gone(fs::remove_file(f))?;
        }
        if self.is_ours(&self.starter()) {
            gone(fs::remove_dir_all(self.starter()))?;
        }
        Ok(())
    }

    /// Removes the program.
    pub fn clear(&self) -> Result<(), String> {
        clear(&self.dir())?;
        let _ = fs::remove_dir(self.support()); // only when nothing else is in it
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::{download, put, write, Heard};
    use crate::install::uninstall;
    use std::process::Command;

    fn plist(file: &Path, key: &str) -> String {
        let out = Command::new("/usr/bin/plutil").args(["-extract", key, "raw", "-o", "-"]).arg(file).output().unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn the_job_and_the_starter_name_the_installed_program() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("A & B's <home>");
        fs::create_dir_all(&home).unwrap();
        let hud = Installed::under(&home, Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let exe = hud.dir().join("hud-app").to_string_lossy().into_owned();
        assert_eq!(plist(&hud.at_login(), "ProgramArguments.0"), exe);
        assert_eq!((plist(&hud.at_login(), "Label"), plist(&hud.at_login(), "KeepAlive.SuccessfulExit")), ("com.claudehud.test".into(), "false".into()));
        assert_eq!(plist(&hud.at_login(), "StandardErrorPath"), home.join("Library/Logs/HUD.log").to_string_lossy());
        assert_eq!(plist(&hud.starter().join("Contents/Info.plist"), "CFBundleExecutable"), "start");
        // the script starts the program, whatever the folder is called
        write(Path::new(&exe), "#!/bin/sh\necho \"started $1\"\n");
        let out = Command::new(hud.starter().join("Contents/MacOS/start")).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "started --start\n");
    }

    #[test]
    fn the_places_of_a_new_install_and_of_one_from_before() {
        let t = tempfile::tempdir().unwrap();
        let mut hud = Installed::under(t.path(), Box::new(Heard::default()));
        for (names, places) in [
            (&super::super::NAMES, ["Library/Application Support/HUD/app", "Applications/HUD.app", "Library/Logs/HUD.log"]),
            (&super::super::NAMES_BEFORE, ["Library/Application Support/claude-hud/app", "Applications/Claude HUD.app", "Library/Logs/claude-hud.log"]),
        ] {
            hud.names = names;
            assert_eq!([hud.dir(), hud.starter(), hud.log()], places.map(|p| t.path().join(p)));
        }
    }

    #[test]
    fn launchd_loads_the_job_from_where_it_rests() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(t.path(), Box::new(heard.clone()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let (job, last) = (|| format!("{}/com.claudehud.test", hud.session().unwrap()), || heard.take().pop().unwrap());
        assert_eq!(last(), format!("launchctl bootstrap {} {}", hud.session().unwrap(), hud.at_login().display()));
        hud.start().unwrap();
        assert_eq!(last(), format!("launchctl kickstart {}", job()), "it is loaded already");
        hud.set_login(false).unwrap();
        assert_eq!((hud.at_login().exists(), hud.resting().exists()), (false, true));
        hud.stop().unwrap();
        assert_eq!(last(), format!("launchctl bootout {}", job()));
        hud.start().unwrap();
        assert_eq!(last(), format!("launchctl bootstrap {} {}", hud.session().unwrap(), hud.resting().display()));
        hud.set_login(true).unwrap();
        hud.set_login(true).unwrap();
        assert_eq!((hud.at_login().exists(), hud.resting().exists()), (true, false));
    }

    #[test]
    fn an_app_of_that_name_that_is_not_ours_stays() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        let theirs = hud.starter().join("Contents/Info.plist");
        write(&theirs, "theirs");
        put(&hud, &download(t.path(), "1")).unwrap();
        uninstall(&hud, &t.path().join("none.json"), || (), || false).unwrap();
        assert_eq!(fs::read_to_string(theirs).unwrap(), "theirs");
    }

    /// With the real launchd, under a name of its own: `cargo test -p hud-app -- --ignored launchd`.
    #[test]
    #[ignore = "starts a job in the user's session for a few seconds"]
    fn the_real_launchd_starts_restarts_and_lets_go() {
        let t = tempfile::tempdir().unwrap();
        let (hud, src) = (Installed::under(t.path(), Box::new(System)), download(t.path(), "1"));
        let runs = t.path().join("runs");
        // the first run ends as an update does, the second goes on
        write(&src.join("hud-app"), &format!("#!/bin/sh\necho run >> '{0}'\n[ $(wc -l < '{0}') -gt 1 ] && exec sleep 60\nexit 75\n", runs.display()));
        let wait = |n: usize| {
            for _ in 0..80 {
                if fs::read_to_string(&runs).is_ok_and(|t| t.lines().count() >= n) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            panic!("no run number {n}");
        };
        put(&hud, &src).unwrap();
        wait(2); // launchd waits ten seconds between two starts
        hud.set_login(false).unwrap();
        hud.stop().unwrap();
        hud.start().unwrap();
        wait(3);
        uninstall(&hud, &t.path().join("none.json"), || (), || false).unwrap();
        let job = format!("{}/com.claudehud.test", hud.session().unwrap());
        assert!(!System.run("/bin/launchctl", &["print", &job]));
    }
}
