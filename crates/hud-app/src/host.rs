//! What the setup window and whoever installs ask of the app itself: the hook program beside it, start at login, ending,
//! starting again, and the window.
use crate::install::same_folder;
use crate::platform::{self, Installed};
use crate::update::relaunch_args;
use crate::window::WindowLayer;
use hud_core::features::setup::Host;
use hud_core::hook_setup::hook_beside;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::webview::Color;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};

/// Its name inside the app. The app's own commands are for the window `main` only.
pub const WINDOW: &str = "setup";
/// So long an answer has to go out before the app ends.
const ANSWER: Duration = Duration::from_millis(300);

/// Pages of this HUD's own server.
pub fn own_page(origin: &str, url: &Url) -> bool {
    url.as_str().strip_prefix(origin).is_some_and(|rest| rest.starts_with('/'))
}

/// What is known only once the server and the app run.
pub struct Running {
    pub app: AppHandle,
    pub layer: Arc<dyn WindowLayer>,
    /// `http://127.0.0.1:<port>`
    pub origin: String,
    pub token: String,
    /// The web view's folder.
    pub data: PathBuf,
}

pub struct App {
    argv: Vec<String>,
    dev: bool,
    running: OnceLock<Running>,
    /// One window, however fast the clicks are.
    opening: Mutex<()>,
    /// Ends the process where there is no app to ask yet.
    exit: fn(),
}

impl App {
    /// `argv` is what the program was started with, without its name.
    pub fn new(argv: Vec<String>, dev: bool) -> Arc<App> {
        Arc::new(App { argv, dev, running: OnceLock::new(), opening: Mutex::new(()), exit: || std::process::exit(0) })
    }

    pub fn runs(&self, r: Running) {
        let _ = self.running.set(r);
    }

    fn running(&self) -> Result<&Running, String> {
        self.running.get().ok_or_else(|| "The HUD is still starting".into())
    }

    /// The installed copy, when this is it.
    pub fn installed(&self) -> Option<Installed> {
        let (exe, hud) = (std::env::current_exe().ok()?, Installed::mine().ok()?);
        (!self.dev && same_folder(exe.parent()?, &hud.dir())).then_some(hud)
    }

    /// Also before the window exists: whoever installs must be able to end one that is stuck there.
    fn end(&self) -> Result<(), String> {
        let (app, exit) = (self.running.get().map(|r| r.app.clone()), self.exit);
        std::thread::spawn(move || {
            std::thread::sleep(ANSWER);
            match app {
                Some(app) => app.exit(0),
                None => exit(),
            }
        });
        Ok(())
    }
}

impl Host for App {
    fn hook(&self) -> Option<PathBuf> {
        let hook = hook_beside(&std::env::current_exe().ok()?);
        hook.is_file().then_some(hook)
    }

    fn login(&self) -> Option<bool> {
        self.installed()?.login()
    }

    fn set_login(&self, on: bool) -> Result<(), String> {
        self.installed().ok_or("This copy is not installed")?.set_login(on)
    }

    fn restart(&self) -> Result<(), String> {
        self.running()?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        platform::relaunch(&exe, &relaunch_args(&self.argv)).map_err(|e| format!("starting again: {e}"))?;
        self.end()
    }

    fn quit(&self) -> Result<(), String> {
        self.end()
    }

    /// Not on the app's own thread: on Windows a window that is made there waits for itself.
    fn window(&self, open: bool) -> Result<(), String> {
        let r = self.running()?;
        let _one = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        let there = r.app.get_webview_window(WINDOW);
        let failed = |e: tauri::Error| format!("the setup window: {e}");
        if !open {
            return there.map_or(Ok(()), |w| w.close()).map_err(failed);
        }
        let window = match there {
            Some(w) => w,
            None => {
                let origin = r.origin.clone();
                let page = format!("{}/setup.html#{}", r.origin, r.token).parse().map_err(|e| format!("the setup window: {e}"))?;
                let builder = WebviewWindowBuilder::new(&r.app, WINDOW, WebviewUrl::External(page))
                    .title("Set up HUD")
                    .inner_size(900.0, 640.0)
                    .min_inner_size(720.0, 520.0)
                    .center()
                    .visible(false)
                    .background_color(Color(17, 18, 21, 255)) // the page's own, so that nothing flashes
                    .on_navigation(move |u| own_page(&origin, u))
                    .data_directory(r.data.clone());
                let w = platform::dress_setup(builder).build().map_err(failed)?;
                r.layer.other_window(platform::raw_window(&w));
                let page = w.clone();
                // one whose page ends again and again is closed: the HUD itself is well
                platform::mend(&w, move || _ = page.close()).map_err(failed)?;
                w
            }
        };
        window.unminimize().and_then(|()| window.show()).and_then(|()| window.set_focus()).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_huds_own_pages_open_in_its_windows() {
        let own = |u: &str| own_page("http://127.0.0.1:47821", &u.parse().unwrap());
        assert!(own("http://127.0.0.1:47821/setup.html#x"));
        for other in ["http://127.0.0.1:47822/setup.html", "http://127.0.0.1:4782/", "http://127.0.0.1:47821@evil.example/", "https://example.com/", "about:blank"] {
            assert!(!own(other), "{other}");
        }
    }

    /// Whoever installs must be able to end a HUD that answers and never gets its window.
    #[test]
    fn a_hud_without_a_window_still_ends_when_asked() {
        static ENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut app = App::new(vec![], false);
        Arc::get_mut(&mut app).unwrap().exit = || ENDED.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(app.quit().is_ok());
        std::thread::sleep(ANSWER * 3);
        assert!(ENDED.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_copy_that_is_not_installed_offers_no_start_at_login() {
        let app = App::new(vec![], false);
        assert_eq!((app.login(), app.hook()), (None, None));
        assert!(app.set_login(true).is_err() && app.restart().is_err() && app.window(true).is_err(), "nothing runs yet");
    }
}
