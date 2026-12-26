//! The installed HUD on Linux: the program in the user's data folder, an entry in the menu, and one in `autostart`.
use super::Names;
use crate::install::{clear, ended, gone, names, Shell, System};
use std::fs;
use std::path::{Path, PathBuf};

const ICON: &[u8] = include_bytes!("../../../icons/icon.png");

pub struct Installed {
    /// `~/.local/share` and `~/.config`, or where the user keeps them.
    data: PathBuf,
    config: PathBuf,
    pub(crate) names: &'static Names,
    shell: Box<dyn Shell>,
}

impl Installed {
    pub fn mine() -> Result<Installed, String> {
        let home = hud_core::machine::home().map_err(|e| e.to_string())?;
        // the rule for these is that a path that is not whole counts as none
        let folder = |var: &str, usual: &str| std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(usual));
        let data = folder("XDG_DATA_HOME", ".local/share");
        Ok(Installed { names: names(|n| data.join(n.folder).join("app")), data, config: folder("XDG_CONFIG_HOME", ".config"), shell: Box::new(System) })
    }

    /// For tests: folders of its own.
    #[doc(hidden)]
    pub fn under(root: &Path, shell: Box<dyn Shell>) -> Installed {
        let data = root.join("share");
        Installed { names: names(|n| data.join(n.folder).join("app")), data, config: root.join("config"), shell }
    }

    pub fn dir(&self) -> PathBuf {
        self.data.join(self.names.folder).join("app")
    }
    fn icon(&self) -> PathBuf {
        self.data.join(self.names.folder).join("icon.png")
    }
    fn menu(&self) -> PathBuf {
        self.data.join("applications").join(self.names.entry)
    }
    fn at_login(&self) -> PathBuf {
        self.config.join("autostart").join(self.names.entry)
    }

    /// Does the HUD start when the user signs in? `None` when it is not installed.
    pub fn login(&self) -> Option<bool> {
        // a desktop's own settings switch an entry off and leave it there
        let off = |line: &str| line == "Hidden=true" || line.ends_with("Autostart-enabled=false");
        self.exe().exists().then(|| fs::read_to_string(self.at_login()).is_ok_and(|text| !text.lines().any(off)))
    }

    pub fn set_login(&self, on: bool) -> Result<(), String> {
        if on {
            self.entry(&self.at_login())
        } else {
            gone(fs::remove_file(self.at_login()))
        }
    }

    fn entry(&self, at: &Path) -> Result<(), String> {
        // two rounds of quoting: that of a string in this file, and that of an argument in `Exec`
        let mut exe = String::new();
        for c in self.exe().to_string_lossy().chars() {
            match c {
                '"' | '`' | '$' => exe.extend(['\\', '\\', c]),
                '\\' => exe.push_str(r"\\\\"),
                '%' => exe.push_str("%%"),
                _ => exe.push(c),
            }
        }
        let icon = self.icon().to_string_lossy().replace('\\', r"\\");
        let text = format!("[Desktop Entry]\nType=Application\nName=HUD\nExec=\"{exe}\"\nIcon={icon}\nTerminal=false\nCategories=Utility;\n");
        fs::create_dir_all(at.parent().unwrap_or(at)).and_then(|()| fs::write(at, text)).map_err(|e| format!("writing {}: {e}", at.display()))
    }

    /// Makes the entries. After the first time the user's choice about the login stays.
    pub fn enter(&self, first: bool) -> Result<(), String> {
        fs::write(self.icon(), ICON).map_err(|e| format!("the icon: {e}"))?;
        self.entry(&self.menu())?;
        if first || self.login() == Some(true) {
            self.entry(&self.at_login())?;
        }
        Ok(())
    }

    pub fn start(&self) -> Result<(), String> {
        self.shell.start(&self.exe()).map_err(|e| format!("starting the HUD: {e}"))
    }

    pub fn stop(&self) -> Result<(), String> {
        ended(&self.exe())
    }

    /// Removes what `enter` made.
    pub fn leave(&self) -> Result<(), String> {
        [self.at_login(), self.menu(), self.icon()].iter().try_for_each(|f| gone(fs::remove_file(f)))
    }

    /// Removes the program.
    pub fn clear(&self) -> Result<(), String> {
        clear(&self.dir())?;
        let _ = fs::remove_dir(self.data.join(self.names.folder)); // only when nothing else is in it
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::{download, put, Heard};

    #[test]
    fn the_entries_start_the_installed_program() {
        let t = tempfile::tempdir().unwrap();
        let heard = Heard::default();
        let hud = Installed::under(&t.path().join(r"100% $HOME\1"), Box::new(heard.clone()));
        put(&hud, &download(t.path(), "1")).unwrap();
        let (text, root) = (fs::read_to_string(hud.menu()).unwrap(), t.path().display());
        let exec = format!(r#"Exec="{root}/100%% \\$HOME\\\\1/share/hud-app/app/hud-app""#);
        let icon = format!(r"Icon={root}/100% $HOME\\1/share/hud-app/icon.png");
        assert!(text.lines().any(|l| l == exec) && text.lines().any(|l| l == icon), "{text}");
        assert_eq!(fs::read_to_string(hud.at_login()).unwrap(), text);
        assert_eq!(heard.take(), ["start hud-app"]);
        hud.set_login(false).unwrap();
        assert_eq!((hud.login(), hud.menu().is_file()), (Some(false), true));
        hud.set_login(true).unwrap();
        assert_eq!(hud.login(), Some(true));
    }

    /// Desktops do not delete the entry when the user unticks it in their settings.
    #[test]
    fn the_choice_made_in_the_desktops_own_settings_stays() {
        let t = tempfile::tempdir().unwrap();
        let hud = Installed::under(t.path(), Box::new(Heard::default()));
        put(&hud, &download(t.path(), "1")).unwrap();
        for off in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            let text = fs::read_to_string(hud.menu()).unwrap() + off + "\n";
            fs::write(hud.at_login(), &text).unwrap();
            assert_eq!(hud.login(), Some(false), "{off}");
            put(&hud, &download(t.path(), "2")).unwrap();
            assert_eq!(fs::read_to_string(hud.at_login()).unwrap(), text, "{off}");
        }
        hud.set_login(true).unwrap();
        assert_eq!(hud.login(), Some(true));
    }
}
