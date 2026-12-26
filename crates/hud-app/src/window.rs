//! The native window layer: region (clipping), always-on-top and showing. Windows uses
//! `WinLayer`, macOS `MacLayer` (both in `platform`); everything else uses `NoopLayer`.
use hud_core::geometry::{is_covered, Rect};
use hud_core::view::RegionKind;

/// `apply`, `show`, `reapply_all`, `reregion` and `typing` are only ever called on the UI (main) thread.
pub trait WindowLayer: Send + Sync {
    fn apply(&self, region: RegionKind, topmost: bool);
    fn show(&self);
    fn reapply_all(&self);
    /// The widget moved: re-clip if the region is `Widget`; z-order untouched. Mid-drag `prev`
    /// is the position it moved from and the clip covers both rectangles, so the leading edge is
    /// never cut while the page catches up; `None` clips to exactly the widget.
    fn reregion(&self, _prev: Option<[f64; 2]>) {}
    /// The user has clicked into a text box of the window, or has left it. Only in between does the window have the keyboard;
    /// then it goes back to the program that had it.
    fn typing(&self, _on: bool) {}
    /// Width of the work area in CSS px (used to place the widget inside the dashboard page).
    fn work_width_css(&self) -> f64 {
        1920.0
    }
    /// Height of the work area in CSS px (used to place the widget inside the dashboard page).
    fn work_height_css(&self) -> f64 {
        1080.0
    }
    /// Can the user see none of the HUD now: ordinary windows cover it, or the screen is locked or asleep?
    /// (Any thread; a guess must be `false`.)
    fn covered(&self) -> bool {
        false
    }
    /// Another window of this program that counts as an app, so the HUD stays below it (`platform::raw_window`).
    fn other_window(&self, _raw: isize) {}
    /// The app is quitting: the window may now be hidden.
    fn closing(&self) {}
    /// Is the mouse cursor over the widget rectangle? (UI thread; the updater's idle rule.)
    fn cursor_in_widget(&self) -> bool {
        false
    }
}

/// At most `max` log lines per `window`; lines past that are counted and reported with the
/// first line of the next window. Time is passed in (ms) so it can be tested.
#[derive(Debug)]
pub struct RateLimit {
    max: u32,
    window_ms: u64,
    start: Option<u64>,
    sent: u32,
    dropped: u32,
}

impl RateLimit {
    pub const fn new(max: u32, window_ms: u64) -> RateLimit {
        RateLimit { max, window_ms, start: None, sent: 0, dropped: 0 }
    }

    /// `Some(dropped)` when a line may be written now (`dropped` lines were held back since the
    /// last written one); `None` when it must be dropped (and is counted).
    pub fn allow(&mut self, now_ms: u64) -> Option<u32> {
        if self.start.is_none_or(|s| now_ms.saturating_sub(s) >= self.window_ms) {
            self.start = Some(now_ms);
            self.sent = 0;
        }
        if self.sent >= self.max {
            self.dropped += 1;
            return None;
        }
        self.sent += 1;
        Some(std::mem::take(&mut self.dropped))
    }
}

pub struct NoopLayer;

impl WindowLayer for NoopLayer {
    fn apply(&self, _region: RegionKind, _topmost: bool) {}
    fn show(&self) {}
    fn reapply_all(&self) {}
}

const EX_TOPMOST: u32 = 0x0000_0008;
const EX_TRANSPARENT: u32 = 0x0000_0020;
const EX_LAYERED: u32 = 0x0008_0000;
const EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;

/// Whether a window covering the widget is worth a log line (the Phase 0 lesson: an invisible
/// layered or stray helper window above the widget eats clicks). Ordinary app windows cover a
/// desktop-layer widget all the time and are not logged.
pub fn covering_suspect(ex_style: u32, exe: &str, class: &str, we_topmost: bool) -> bool {
    if class == "tooltips_class32" || class == "IME" || class == "MSCTFIME UI" {
        return false;
    }
    let exe = exe.to_ascii_lowercase();
    let ours = exe == "pythonw.exe" || exe == "python.exe" || ["claude-hud", "hud-app", "hud-headless"].iter().any(|n| exe.starts_with(n));
    let layered_hit = ex_style & EX_LAYERED != 0 && ex_style & EX_TRANSPARENT == 0;
    let topmost_over_us = we_topmost && ex_style & EX_TOPMOST != 0;
    ours || layered_hit || topmost_over_us
}

/// One top-level window in z-order, as the Win32 layer reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinInfo {
    pub id: isize,
    pub class: String,
    pub ex_style: u32,
    pub visible: bool,
    pub iconic: bool,
    pub cloaked: bool,
    /// The window belongs to our own process, or is another HUD's.
    pub own: bool,
    /// (left, top, right, bottom) in screen px.
    pub rect: (i32, i32, i32, i32),
}

/// Where to put the HUD in the z-order.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Place {
    /// Leave the z-order alone (never returned while `me` is topmost).
    Keep,
    /// Go directly below this (non-topmost) window.
    After(isize),
    /// Go to the top of the non-topmost band.
    TopOfNormal,
    /// Go to the bottom of the z-order (drops topmost; used when there is no desktop target
    /// while `me` is topmost, since that is never above an app).
    Bottom,
}

fn is_desktop(w: &WinInfo) -> bool {
    !w.own && (w.class == "Progman" || w.class == "WorkerW")
}

/// Index of the highest visible, uncloaked, non-topmost desktop window (hidden WorkerW top-levels
/// exist anywhere in the z-order and must not become the target); `stack` is top to bottom.
fn target_index(stack: &[WinInfo]) -> Option<usize> {
    stack
        .iter()
        .position(|w| is_desktop(w) && w.visible && !w.cloaked && w.ex_style & EX_TOPMOST == 0)
}

/// Where `me` should sit so it is directly above the desktop but below every app window.
/// `stack` is top to bottom.
pub fn desktop_target(stack: &[WinInfo], me: isize) -> Place {
    let me_idx = stack.iter().position(|w| w.id == me);
    let me_topmost = me_idx.is_some_and(|m| stack[m].ex_style & EX_TOPMOST != 0);
    let Some(t) = target_index(stack) else {
        return if me_topmost { Place::Bottom } else { Place::Keep };
    };
    if let Some(m) = me_idx {
        if m < t && !me_topmost && stack[m + 1..t].iter().all(|w| w.own) {
            return Place::Keep;
        }
    }
    match stack[..t].iter().rev().find(|w| !w.own) {
        Some(x) if x.ex_style & EX_TOPMOST == 0 => Place::After(x.id),
        _ => Place::TopOfNormal,
    }
}

/// Where to go when Windows refused `Place::After(x)`. It refuses, with access denied, an
/// insert-after window that belongs to a process of higher integrity (an elevated app, a
/// service's helper window). With the desktop target as the last window of the z-order the
/// bottom is directly above it (Windows keeps the shell's desktop window bottom-most) and never
/// above an app. Under a raised desktop there is no such place: stay.
pub fn refused_target(stack: &[WinInfo]) -> Place {
    match target_index(stack) {
        Some(t) if t + 1 == stack.len() => Place::Bottom,
        _ => Place::Keep,
    }
}

/// Whether a z-order request for the HUD window passes the guard untouched: only while the
/// widget's pin is asked and either already applied (the window is topmost now) or this is our
/// own pin request. A pin Windows did not apply leaves a desktop-layer window, guarded like an
/// unpinned one.
pub fn guard_free(pin_asked: bool, topmost_now: bool, pinning: bool) -> bool {
    pin_asked && (topmost_now || pinning)
}

/// Indices of app windows sitting between us and the desktop that overlap `region`.
pub fn above_apps(stack: &[WinInfo], me: isize, region: (i32, i32, i32, i32)) -> Vec<usize> {
    let Some(m) = stack.iter().position(|w| w.id == me) else {
        return Vec::new();
    };
    let end = target_index(stack).unwrap_or(stack.len());
    let overlaps = |r: (i32, i32, i32, i32)| {
        r.2 > r.0
            && r.3 > r.1
            && r.0 < region.2
            && region.0 < r.2
            && r.1 < region.3
            && region.1 < r.3
    };
    (m + 1..end.max(m + 1))
        .filter(|&i| {
            let w = &stack[i];
            !w.own && !is_desktop(w) && w.visible && !w.iconic && !w.cloaked && overlaps(w.rect)
        })
        .collect()
}

/// Do ordinary app windows above `me` hide all of `area` (left, top, right, bottom)?
pub fn stack_covers(stack: &[WinInfo], me: isize, area: (i32, i32, i32, i32)) -> bool {
    let Some(m) = stack.iter().position(|w| w.id == me) else {
        return false;
    };
    let rect = |(l, t, r, b): (i32, i32, i32, i32)| Rect { x: l, y: t, w: r - l, h: b - t };
    // helpers that may lie over everything unseen, and windows that draw their own see-through background
    let see_through = EX_TOPMOST | EX_LAYERED | EX_TRANSPARENT | EX_NOREDIRECTIONBITMAP;
    let over: Vec<Rect> = stack[..m]
        .iter()
        .filter(|w| !w.own && !is_desktop(w) && w.visible && !w.iconic && !w.cloaked && w.ex_style & see_through == 0)
        .map(|w| rect(w.rect))
        .collect();
    is_covered(rect(area), &over)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_caps_and_counts() {
        let mut r = RateLimit::new(2, 10_000);
        assert_eq!(r.allow(0), Some(0));
        assert_eq!(r.allow(10), Some(0));
        assert_eq!(r.allow(20), None);
        assert_eq!(r.allow(9_999), None);
        assert_eq!(r.allow(10_000), Some(2)); // new window: reports the two held back
        assert_eq!(r.allow(10_001), Some(0));
        assert_eq!(r.allow(10_002), None);
        assert_eq!(r.allow(30_000), Some(1));
    }

    #[test]
    fn only_ordinary_windows_above_us_cover_us() {
        let area = (10, 10, 90, 90);
        let me = || w(9, "Tauri", false, true);
        let desktop = || w(3, "Progman", false, false);
        let over = |x: WinInfo| stack_covers(&[x, me(), desktop()], 9, area);
        assert!(over(w(1, "Chrome", false, false)));
        assert!(!stack_covers(&[me(), w(1, "Chrome", false, false), desktop()], 9, area), "below us");
        assert!(!stack_covers(&[w(1, "Chrome", false, false), desktop()], 9, area), "we are not in the list");
        assert!(!over(WinInfo { visible: false, ..w(1, "Chrome", false, false) }));
        assert!(!over(WinInfo { iconic: true, ..w(1, "Chrome", false, false) }));
        assert!(!over(WinInfo { cloaked: true, ..w(1, "Chrome", false, false) }));
        assert!(!over(WinInfo { own: true, ..w(1, "Chrome", false, false) }));
        assert!(!over(WinInfo { rect: (0, 0, 80, 100), ..w(1, "Chrome", false, false) }));
        // see-through or always-on-top helpers can lie over everything without hiding anything
        assert!(!over(WinInfo { ex_style: EX_LAYERED, ..w(1, "Overlay", false, false) }));
        assert!(!over(WinInfo { ex_style: EX_TRANSPARENT, ..w(1, "Overlay", false, false) }));
        assert!(!over(WinInfo { ex_style: EX_NOREDIRECTIONBITMAP, ..w(1, "CASCADIA_HOSTING_WINDOW_CLASS", false, false) }));
        assert!(!over(w(1, "Overlay", true, false)));
        assert!(!over(w(1, "WorkerW", false, false)));
        let halves = [WinInfo { rect: (0, 0, 50, 100), ..w(1, "A", false, false) }, WinInfo { rect: (50, 0, 100, 100), ..w(2, "B", false, false) }, me()];
        assert!(stack_covers(&halves, 9, area));
    }

    #[test]
    fn covering_suspects() {
        // Ordinary app window: not logged.
        assert!(!covering_suspect(
            0x100,
            "chrome.exe",
            "Chrome_WidgetWin_1",
            false
        ));
        // The first HUD, which was a Python program, or another copy of ours.
        assert!(covering_suspect(0, "pythonw.exe", "TkTopLevel", false));
        assert!(covering_suspect(0, "Python.exe", "TkTopLevel", false));
        assert!(covering_suspect(0, "claude-hud-headless.exe", "X", false));
        assert!(covering_suspect(0, "hud-app.exe", "X", false));
        // Layered and hit-testable: logged; layered but click-through: not.
        assert!(covering_suspect(EX_LAYERED, "foo.exe", "Overlay", false));
        assert!(!covering_suspect(
            EX_LAYERED | EX_TRANSPARENT,
            "foo.exe",
            "Overlay",
            false
        ));
        // Topmost only matters while we are topmost.
        assert!(covering_suspect(EX_TOPMOST, "foo.exe", "Bar", true));
        assert!(!covering_suspect(EX_TOPMOST, "foo.exe", "Bar", false));
        // Tooltips and IME windows never count.
        assert!(!covering_suspect(
            EX_LAYERED,
            "pythonw.exe",
            "tooltips_class32",
            true
        ));
        assert!(!covering_suspect(
            EX_LAYERED | EX_TOPMOST,
            "foo.exe",
            "IME",
            true
        ));
        assert!(!covering_suspect(
            EX_LAYERED,
            "foo.exe",
            "MSCTFIME UI",
            true
        ));
    }

    fn w(id: isize, class: &str, topmost: bool, own: bool) -> WinInfo {
        WinInfo {
            id,
            class: class.to_string(),
            ex_style: if topmost { EX_TOPMOST } else { 0 },
            visible: true,
            iconic: false,
            cloaked: false,
            own,
            rect: (0, 0, 100, 100),
        }
    }

    #[test]
    fn sits_above_progman() {
        let s = [
            w(1, "Chrome", false, false),
            w(9, "Tauri", false, true),
            w(2, "Explorer", false, false),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::After(2));
    }
    #[test]
    fn keeps_when_already_above_desktop() {
        let s = [
            w(1, "Chrome", false, false),
            w(9, "Tauri", false, true),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::Keep);
    }
    #[test]
    fn show_desktop_raised_workerw_wins() {
        let s = [
            w(5, "WorkerW", false, false),
            w(1, "Chrome", false, false),
            w(9, "Tauri", false, true),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::TopOfNormal);
        let s = [
            w(7, "Shell_TrayWnd", true, false),
            w(5, "WorkerW", false, false),
            w(9, "Tauri", false, true),
            w(1, "Chrome", false, false),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::TopOfNormal); // never After(a topmost window): that would make us topmost
    }
    #[test]
    fn never_after_a_topmost_window() {
        let s = [
            w(7, "Shell_TrayWnd", true, false),
            w(9, "Tauri", true, true),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::TopOfNormal);
    }
    #[test]
    fn no_desktop_means_keep() {
        let s = [w(1, "Chrome", false, false), w(9, "Tauri", false, true)];
        assert_eq!(desktop_target(&s, 9), Place::Keep);
    }
    #[test]
    fn no_desktop_while_topmost_goes_to_the_bottom() {
        // Explorer restarting: no Progman/WorkerW. A topmost HUD must still lose topmost, and
        // the bottom is the only place that is never above an app.
        let s = [w(1, "Chrome", false, false), w(9, "Tauri", true, true)];
        assert_eq!(desktop_target(&s, 9), Place::Bottom);
        let mut hidden = w(5, "WorkerW", false, false);
        hidden.visible = false;
        let s = [w(9, "Tauri", true, true), w(1, "Chrome", false, false), hidden];
        assert_eq!(desktop_target(&s, 9), Place::Bottom);
    }
    #[test]
    fn guard_is_off_only_for_an_applied_pin_or_our_own_pin_request() {
        // (pin asked, topmost now, our own pin request in flight)
        assert!(!guard_free(false, false, false)); // not pinned: desktop layer, guarded
        assert!(!guard_free(false, true, false)); // topmost nobody asked for: guarded
        assert!(!guard_free(false, false, true));
        assert!(guard_free(true, true, false)); // pinned and applied: free
        assert!(guard_free(true, false, true)); // our own pin request must pass

        // Pin asked but Windows did not apply it: still a desktop-layer window, so lifts are
        // refused and our own placing is rewritten (never left under a raised desktop).
        assert!(!guard_free(true, false, false));
    }
    #[test]
    fn refused_after_goes_to_the_bottom_only_under_a_bottom_desktop() {
        // Windows refused After(elevated window): the desktop is the last window, so the bottom
        // is directly above it.
        let s = [
            w(1, "Chrome", false, false),
            w(9, "Tauri", false, true),
            w(2, "Elevated", false, false),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::After(2));
        assert_eq!(refused_target(&s), Place::Bottom);
        // Show desktop raised a WorkerW: the bottom would be under it (and under the wallpaper).
        let s = [
            w(2, "Elevated", false, false),
            w(5, "WorkerW", false, false),
            w(1, "Chrome", false, false),
            w(9, "Tauri", false, true),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::After(2));
        assert_eq!(refused_target(&s), Place::Keep);
        // Something below the desktop window (not seen in practice): stay.
        let s = [
            w(9, "Tauri", false, true),
            w(2, "Elevated", false, false),
            w(3, "Progman", false, false),
            w(8, "Below", false, false),
        ];
        assert_eq!(refused_target(&s), Place::Keep);
        // No desktop at all: stay.
        let s = [w(1, "Chrome", false, false), w(9, "Tauri", false, true)];
        assert_eq!(refused_target(&s), Place::Keep);
    }
    #[test]
    fn above_apps_finds_covered_app_windows_only() {
        let mut hidden = w(4, "Hidden", false, false);
        hidden.visible = false;
        let mut far = w(6, "Far", false, false);
        far.rect = (500, 500, 600, 600);
        let s = [
            w(9, "Tauri", false, true),
            w(1, "Chrome", false, false),
            hidden,
            far,
            w(3, "Progman", false, false),
            w(8, "Below", false, false),
        ];
        assert_eq!(above_apps(&s, 9, (0, 0, 100, 100)), vec![1]);
        assert!(above_apps(&s, 42, (0, 0, 100, 100)).is_empty());
    }

    #[test]
    fn invisible_workerw_is_not_the_target() {
        let mut hidden = w(5, "WorkerW", false, false);
        hidden.visible = false;
        let s = [
            hidden,
            w(1, "Chrome", false, false),
            w(9, "Tauri", false, true),
            w(2, "Explorer", false, false),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::After(2));
        let mut cloaked = w(5, "WorkerW", false, false);
        cloaked.cloaked = true;
        let s = [
            cloaked,
            w(9, "Tauri", false, true),
            w(2, "Explorer", false, false),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::After(2));
    }
    #[test]
    fn absent_me_never_keeps() {
        let s = [w(1, "Chrome", false, false), w(3, "Progman", false, false)];
        assert_eq!(desktop_target(&s, 9), Place::After(1));
    }
    #[test]
    fn own_windows_between_still_keep() {
        let s = [
            w(9, "Tauri", false, true),
            w(10, "Own1", false, true),
            w(11, "Own2", false, true),
            w(3, "Progman", false, false),
        ];
        assert_eq!(desktop_target(&s, 9), Place::Keep);
    }
    #[test]
    fn above_apps_skips_iconic_cloaked_own() {
        let mut iconic = w(4, "I", false, false);
        iconic.iconic = true;
        let mut cloaked = w(5, "C", false, false);
        cloaked.cloaked = true;
        let s = [
            w(9, "Tauri", false, true),
            iconic,
            cloaked,
            w(6, "Own", false, true),
            w(1, "Chrome", false, false),
            w(3, "Progman", false, false),
        ];
        assert_eq!(above_apps(&s, 9, (0, 0, 100, 100)), vec![4]);
    }
}
