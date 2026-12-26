//! macOS window layer: one transparent window over the primary screen's visible
//! frame (menu bar and Dock excluded), sitting just above the desktop icons, or at the floating
//! level while the folded widget is pinned. It joins every Space and every Stage Manager set
//! and stays put in Mission Control.
//!
//! macOS has no window regions, so the `Widget` region is done with click-through: a poll
//! thread (~30 Hz) reads the cursor (CoreGraphics, thread-safe) and makes the window ignore
//! mouse events whenever the cursor is outside the widget rectangle. While a mouse button is
//! held the state is left alone, so a drag that starts in the widget is never cut off and one
//! that starts on the desktop never lands on us. The `Full` region (the dashboard) takes every
//! click.
//!
//! Focus: the window is built non-focusable (`canBecomeKeyWindow` is false) and is only ever
//! ordered front with `orderFrontRegardless`, which neither activates the app nor makes the
//! window key. Only while the user types in one of its text boxes may it be key (`typing`): it
//! keeps its level, and afterwards the app the user came from has the keyboard again. The app
//! runs with the Accessory activation policy (no Dock icon).
//!
//! Coordinates: AppKit frames use a bottom-left origin; CoreGraphics' cursor location uses a
//! top-left origin on the primary screen. Both are in points, and CSS px are points (the
//! webview maps the backing scale to `devicePixelRatio`), so the widget rectangle the page
//! draws is used as is. Every AppKit call runs on the main thread; the poll thread only reads
//! the cursor and, when the click-through state looks wrong, hops to the main thread, which
//! decides again and sets it. Every set happens on the main thread, so a stale poll can never
//! land after `apply` and undo it.
use crate::window::WindowLayer;
use hud_core::geometry::{clamp_pos, widget_css};
use hud_core::view::RegionKind;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSBackingStoreType, NSColor, NSRunningApplication, NSScreen, NSWindow,
    NSWindowCollectionBehavior, NSWindowOcclusionState, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_graphics::{
    kCGDesktopIconWindowLevel, kCGFloatingWindowLevel, CGEvent, CGEventSource,
    CGEventSourceStateID, CGEventType, CGMouseButton,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(33);
/// The same while the HUD is covered: no click can reach it.
const POLL_HIDDEN: Duration = Duration::from_millis(250);
/// The round corners of other apps' windows, in points; measured on macOS 27, where 24 is too little.
const CORNER: f64 = 28.0;
const BEHAVIOR: NSWindowCollectionBehavior = NSWindowCollectionBehavior::CanJoinAllSpaces
    .union(NSWindowCollectionBehavior::Stationary)
    .union(NSWindowCollectionBehavior::IgnoresCycle)
    .union(NSWindowCollectionBehavior::CanJoinAllApplications);
/// The screen's visible frame is re-read every this many polls (~1 s): Dock or menu bar
/// changes, display changes.
const FRAME_EVERY: u32 = 30;

/// A rectangle in points with a top-left origin (y grows downwards), like CSS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PtRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl PtRect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// An AppKit rect (bottom-left origin, y up) as a top-left-origin rect; `primary_h` is the
/// height of the primary screen, whose top-left corner is CoreGraphics' origin.
pub fn flip(x: f64, y: f64, w: f64, h: f64, primary_h: f64) -> PtRect {
    PtRect {
        x,
        y: primary_h - (y + h),
        w,
        h,
    }
}

/// The widget rectangle inside the window in points (= CSS px): the same placement rule as
/// `widget_rect_json`, which tells the page where to draw it.
pub fn widget_pts(work_w: f64, work_h: f64, compact: bool, pos: Option<[f64; 2]>) -> PtRect {
    let (w, h) = widget_css(compact);
    let [fx, fy] = clamp_pos(pos);
    PtRect {
        x: fx * (work_w - w).max(0.0),
        y: fy * (work_h - h).max(0.0),
        w,
        h,
    }
}

/// Where in the window (bottom-left origin) something is drawn, less a border as wide as the round corners of other
/// apps' windows: the desktop always shows there, and the system calls that "visible".
fn drawn(full: bool, w: f64, h: f64, compact: bool, pos: Option<[f64; 2]>) -> PtRect {
    let r = if full { PtRect { x: 0.0, y: 0.0, w, h } } else { widget_pts(w, h, compact, pos) };
    PtRect { x: r.x + CORNER, y: h - (r.y + r.h) + CORNER, w: r.w - 2.0 * CORNER, h: r.h - 2.0 * CORNER }
}

thread_local! {
    /// The lookout, on the main thread: see `seen`.
    static LOOKOUT: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
    /// The program that had the keyboard before the user typed here, on the main thread: see `typing`.
    static BEFORE: RefCell<Option<Retained<NSRunningApplication>>> = const { RefCell::new(None) };
}

/// Can `area` (global, bottom-left origin) be seen at the level of `hud`? The system tells that only of whole windows,
/// so an empty one that takes no clicks lies there. It knows see-through windows and a locked or sleeping screen.
fn seen(hud: &NSWindow, area: NSRect, mtm: MainThreadMarker) -> bool {
    LOOKOUT.with_borrow_mut(|lookout| {
        let w = lookout.get_or_insert_with(|| {
            let (style, backing) = (NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered);
            // SAFETY: a plain window made on the main thread; `Retained` keeps it, so closing it must not free it as well.
            let w = unsafe {
                let w = NSWindow::initWithContentRect_styleMask_backing_defer(mtm.alloc(), area, style, backing, false);
                w.setReleasedWhenClosed(false);
                w
            };
            w.setOpaque(false);
            w.setBackgroundColor(Some(&NSColor::clearColor()));
            w.setHasShadow(false);
            w.setIgnoresMouseEvents(true);
            w.setCollectionBehavior(BEHAVIOR);
            w
        });
        if w.isVisible() && w.frame() == area && w.level() == hud.level() {
            return w.occlusionState().contains(NSWindowOcclusionState::Visible);
        }
        w.setLevel(hud.level());
        w.setFrame_display(area, false);
        w.orderFrontRegardless();
        true // the system needs a moment for the new place
    })
}

/// Is the cursor (global, top-left origin) over the widget? `frame` is the window's frame
/// (global, top-left origin) and `widget` is relative to the window.
pub fn hit(cursor: (f64, f64), frame: PtRect, widget: PtRect) -> bool {
    widget.contains(cursor.0 - frame.x, cursor.1 - frame.y)
}

/// Should the window let clicks through right now? `None` leaves it as it is (a mouse
/// button is held in `Widget`).
pub fn want_ignore(region: RegionKind, in_widget: bool, button_down: bool) -> Option<bool> {
    match region {
        RegionKind::Full => Some(false),
        RegionKind::Widget if button_down => None,
        RegionKind::Widget => Some(!in_widget),
    }
}

/// The click-through value to hand the window now, or `None` to leave it: `stored` is what
/// it was last given; `force` (from `apply`/`reapply_all`) sets it even when unchanged and
/// ignores a held button.
pub fn decide(
    region: RegionKind,
    in_widget: bool,
    button_down: bool,
    stored: Option<bool>,
    force: bool,
) -> Option<bool> {
    let want = want_ignore(region, in_widget, !force && button_down)?;
    (force || stored != Some(want)).then_some(want)
}

/// The window level: floating only for the pinned folded widget, otherwise just above the
/// desktop icons (below every normal app window).
pub fn level_for(region: RegionKind, topmost: bool) -> isize {
    if topmost && matches!(region, RegionKind::Widget) {
        kCGFloatingWindowLevel as isize
    } else {
        kCGDesktopIconWindowLevel as isize + 1
    }
}

struct Inner {
    region: RegionKind,
    topmost: bool,
    /// The window's frame, global, top-left origin.
    frame: PtRect,
    /// The click-through state last handed to the window (`None` before the first).
    ignoring: Option<bool>,
}

pub struct MacLayer {
    window: tauri::WebviewWindow,
    compact: Box<dyn Fn() -> (bool, Option<[f64; 2]>) + Send + Sync>,
    inner: Mutex<Inner>,
    closing: AtomicBool,
    /// A main-thread click-through update is queued (at most one at a time).
    pending: Arc<AtomicBool>,
    /// The last answer of `covered`: the cursor poll slows down meanwhile.
    hidden: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The cursor, global, top-left origin, in points (thread-safe).
fn cursor() -> Option<(f64, f64)> {
    let e = CGEvent::new(None)?;
    let p = CGEvent::location(Some(&e));
    Some((p.x, p.y))
}

fn button_down() -> bool {
    CGEventSource::button_state(
        CGEventSourceStateID::CombinedSessionState,
        CGMouseButton::Left,
    )
}

/// Has the user pressed this very window just now? WebKit cannot tell a page whether an add-on's frame was clicked or only
/// says so, and nothing may take the keyboard without a click.
pub fn just_pressed(ns: &NSWindow, mtm: MainThreadMarker) -> bool {
    let ago = |what| CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::CombinedSessionState, what);
    let cursor = ns.convertPointToScreen(ns.mouseLocationOutsideOfEventStream());
    ago(CGEventType::LeftMouseDown).min(ago(CGEventType::LeftMouseUp)) < 1.0
        && NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(cursor, 0, mtm) == ns.windowNumber()
}

/// The primary screen's visible frame (AppKit coordinates) and the same as a top-left rect.
fn visible_frame(mtm: MainThreadMarker) -> Option<(NSRect, PtRect)> {
    let screens = NSScreen::screens(mtm);
    let primary = screens.firstObject()?;
    let full = primary.frame();
    let v = primary.visibleFrame();
    let tl = flip(
        v.origin.x,
        v.origin.y,
        v.size.width,
        v.size.height,
        full.size.height,
    );
    Some((v, tl))
}

impl MacLayer {
    /// Attach to the (hidden) main window on the main thread; starts the cursor poll.
    pub fn attach(
        window: tauri::WebviewWindow,
        compact: impl Fn() -> (bool, Option<[f64; 2]>) + Send + Sync + 'static,
        start: (RegionKind, bool),
    ) -> Arc<MacLayer> {
        let layer = Arc::new(MacLayer {
            window,
            compact: Box::new(compact),
            inner: Mutex::new(Inner {
                region: start.0,
                topmost: start.1,
                frame: PtRect {
                    x: 0.0,
                    y: 0.0,
                    w: 1920.0,
                    h: 1080.0,
                },
                ignoring: None,
            }),
            closing: AtomicBool::new(false),
            pending: Arc::new(AtomicBool::new(false)),
            hidden: AtomicBool::new(false),
        });
        layer.reapply_all();
        // Ordered in now, not at `ready`: WebKit runs no animation frames for a window that is
        // not on screen, and the shell sends `ready` from one. The page is transparent until it
        // paints, so nothing shows early.
        layer.show();
        let weak = Arc::downgrade(&layer);
        std::thread::spawn(move || poll(weak));
        layer
    }

    /// Run `f` with the NSWindow, on the main thread (now if already there).
    fn with_ns(&self, f: impl FnOnce(&NSWindow, MainThreadMarker) + Send + 'static) {
        let Ok(ptr) = self.window.ns_window() else {
            return;
        };
        let ptr = ptr as usize;
        let run = move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            // SAFETY: Tauri hands out the live NSWindow of this window; used on the main thread.
            let ns = unsafe { &*(ptr as *const NSWindow) };
            f(ns, mtm);
        };
        if MainThreadMarker::new().is_some() {
            run();
        } else {
            let _ = self.window.run_on_main_thread(run);
        }
    }

    fn widget(&self, frame: PtRect) -> PtRect {
        let (compact, pos) = (self.compact)();
        widget_pts(frame.w, frame.h, compact, pos)
    }

    fn in_widget(&self, frame: PtRect) -> bool {
        match cursor() {
            Some(c) => hit(c, frame, self.widget(frame)),
            None => true, // unknown: keep the widget clickable
        }
    }

    /// Bring click-through in line with the cursor and region. Main thread only: the window
    /// is changed synchronously, so updates land in the order they are decided.
    fn update_ignore(&self, force: bool) {
        if MainThreadMarker::new().is_none() {
            return;
        }
        let mut i = lock(&self.inner);
        let in_widget = self.in_widget(i.frame);
        let Some(want) = decide(i.region, in_widget, button_down(), i.ignoring, force) else {
            return;
        };
        i.ignoring = Some(want);
        self.with_ns(move |ns, _| ns.setIgnoresMouseEvents(want));
    }

    /// Poll thread: if the state looks wrong, ask the main thread to decide and set it.
    fn check_ignore(self: &Arc<Self>) {
        let wrong = {
            let i = lock(&self.inner);
            let in_widget = self.in_widget(i.frame);
            decide(i.region, in_widget, button_down(), i.ignoring, false).is_some()
        };
        if !wrong || self.pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let l = self.clone();
        let queued = self.window.run_on_main_thread(move || {
            l.pending.store(false, Ordering::SeqCst);
            l.update_ignore(false);
        });
        if queued.is_err() {
            self.pending.store(false, Ordering::SeqCst);
        }
    }

    fn set_level(&self, region: RegionKind, topmost: bool) {
        let level = level_for(region, topmost);
        self.with_ns(move |ns, _| ns.setLevel(level));
    }

    /// Re-read the visible frame; on a change, cover it again (main thread).
    fn refresh_frame(self: &Arc<Self>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let changed = visible_frame(mtm).is_some_and(|(_, tl)| tl != lock(&self.inner).frame);
        if changed {
            self.reapply_all();
        }
    }
}

fn poll(layer: Weak<MacLayer>) {
    let mut n: u32 = 0;
    loop {
        let Some(l) = layer.upgrade() else { return };
        std::thread::sleep(if l.hidden.load(Ordering::SeqCst) { POLL_HIDDEN } else { POLL });
        if l.closing.load(Ordering::SeqCst) {
            return;
        }
        l.check_ignore();
        n = n.wrapping_add(1);
        if n.is_multiple_of(FRAME_EVERY) {
            let l2 = l.clone();
            let _ = l.window.run_on_main_thread(move || l2.refresh_frame());
        }
    }
}

impl WindowLayer for MacLayer {
    fn apply(&self, region: RegionKind, topmost: bool) {
        let was = {
            let mut i = lock(&self.inner);
            i.topmost = topmost;
            std::mem::replace(&mut i.region, region)
        };
        self.set_level(region, topmost);
        self.update_ignore(true);
        if was != region {
            self.typing(false); // the text box is out of sight
        }
    }

    fn typing(&self, on: bool) {
        let window = self.window.clone();
        self.with_ns(move |ns, mtm| {
            if on && !just_pressed(ns, mtm) {
                return;
            }
            // Fails only if the window is gone, and then there is nothing to focus.
            let _ = window.set_focusable(on);
            if on {
                let hud = NSRunningApplication::currentApplication();
                if let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication().filter(|app| *app != hud) {
                    BEFORE.set(Some(app));
                }
                // Activation brings the key and the main window forward, each in its level: an open setup window stays where it is.
                ns.makeKeyWindow();
                ns.makeMainWindow();
                #[allow(deprecated)] // needed before macOS 14
                hud.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
            } else if let Some(app) = BEFORE.take().filter(|_| ns.isKeyWindow()) {
                // `NSApplication::deactivate` gives the keyboard to nobody.
                app.activateWithOptions(NSApplicationActivationOptions::empty());
            }
        });
    }

    fn show(&self) {
        // Never activates the app and never makes the window key (Tauri's show() would).
        self.with_ns(|ns, _| ns.orderFrontRegardless());
    }

    fn reapply_all(&self) {
        let (region, topmost) = {
            let i = lock(&self.inner);
            (i.region, i.topmost)
        };
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if let Some((v, tl)) = visible_frame(mtm) {
            lock(&self.inner).frame = tl;
            self.with_ns(move |ns, _| {
                // CanJoinAllApplications keeps Stage Manager from shrinking the window into the
                // stage (its visual frame would no longer match the frame the cursor is tested
                // against).
                ns.setCollectionBehavior(BEHAVIOR);
                ns.setHasShadow(false);
                ns.setFrame_display(v, true);
            });
        }
        self.set_level(region, topmost);
        self.update_ignore(true);
    }

    fn work_width_css(&self) -> f64 {
        lock(&self.inner).frame.w
    }

    fn work_height_css(&self) -> f64 {
        lock(&self.inner).frame.h
    }

    /// Only the main thread may ask the system; when it is busy, the answer is "seen".
    fn covered(&self) -> bool {
        let full = matches!(lock(&self.inner).region, RegionKind::Full);
        let (compact, pos) = (self.compact)();
        let (tell, answer) = std::sync::mpsc::channel();
        self.with_ns(move |ns, mtm| {
            let f = ns.frame();
            let r = drawn(full, f.size.width, f.size.height, compact, pos);
            let at = NSPoint::new(f.origin.x + r.x, f.origin.y + r.y);
            let _ = tell.send(seen(ns, NSRect::new(at, NSSize::new(r.w, r.h)), mtm));
        });
        let hidden = !answer.recv_timeout(Duration::from_millis(500)).unwrap_or(true);
        self.hidden.store(hidden, Ordering::SeqCst);
        hidden
    }

    fn closing(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    fn cursor_in_widget(&self) -> bool {
        let frame = lock(&self.inner).frame;
        match cursor() {
            Some(c) => hit(c, frame, self.widget(frame)),
            None => true, // unknown counts as touching: never install on a guess
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flips_appkit_rects_to_top_left() {
        // 1512x982 pt screen; visible frame below a 33 pt menu bar, above a 70 pt Dock.
        let r = flip(0.0, 70.0, 1512.0, 879.0, 982.0);
        assert_eq!(
            r,
            PtRect {
                x: 0.0,
                y: 33.0,
                w: 1512.0,
                h: 879.0
            }
        );
        // A screen with no Dock: the visible frame ends at the bottom.
        assert_eq!(flip(0.0, 0.0, 100.0, 50.0, 80.0).y, 30.0);
    }

    #[test]
    fn looks_where_the_hud_draws_and_not_at_the_screens_corners() {
        let (w, h) = (1800.0, 1130.0);
        assert_eq!(drawn(true, w, h, false, None), PtRect { x: 28.0, y: 28.0, w: 1744.0, h: 1074.0 });
        // the folded widget at the top right, seen from the window's bottom left
        assert_eq!(drawn(false, w, h, false, None), PtRect { x: 1376.0 + 28.0, y: 1130.0 - 712.0 + 28.0, w: 368.0, h: 656.0 });
        assert_eq!(drawn(false, w, h, false, Some([0.0, 1.0])), PtRect { x: 28.0, y: 28.0, w: 368.0, h: 656.0 });
    }

    #[test]
    fn widget_defaults_to_top_right_and_follows_fractions() {
        let r = widget_pts(1512.0, 879.0, false, None);
        assert_eq!(
            r,
            PtRect {
                x: 1512.0 - 424.0,
                y: 0.0,
                w: 424.0,
                h: 712.0
            }
        );
        let r = widget_pts(1512.0, 879.0, true, Some([0.0, 1.0]));
        assert_eq!(
            r,
            PtRect {
                x: 0.0,
                y: 879.0 - 150.0,
                w: 150.0,
                h: 150.0
            }
        );
        let r = widget_pts(1000.0, 500.0, true, Some([0.5, 0.5]));
        assert_eq!((r.x, r.y), (425.0, 175.0));
        // A work area smaller than the widget pins it to the origin.
        assert_eq!(widget_pts(300.0, 300.0, false, None).x, 0.0);
    }

    #[test]
    fn widget_matches_what_the_page_is_told() {
        for (compact, pos) in [
            (false, None),
            (true, Some([0.3, 0.7])),
            (false, Some([2.0, -1.0])),
        ] {
            let r = widget_pts(1440.0, 870.0, compact, pos);
            let j = hud_core::geometry::widget_rect_json(1440.0, 870.0, compact, pos);
            assert_eq!(j["x"].as_f64(), Some(r.x));
            assert_eq!(j["y"].as_f64(), Some(r.y));
            assert_eq!(j["w"].as_f64(), Some(r.w));
            assert_eq!(j["h"].as_f64(), Some(r.h));
        }
    }

    #[test]
    fn hit_tests_in_global_top_left_points() {
        let frame = flip(0.0, 70.0, 1512.0, 879.0, 982.0); // window starts 33 pt down
        let w = widget_pts(frame.w, frame.h, true, None); // x 1362..1512, y 0..150 in the window
        assert!(hit((1400.0, 33.0), frame, w));
        assert!(hit((1511.9, 182.9), frame, w));
        assert!(!hit((1400.0, 32.9), frame, w)); // in the menu bar
        assert!(!hit((1400.0, 183.0), frame, w)); // just below
        assert!(!hit((1361.9, 100.0), frame, w)); // just left
                                                  // A window on a screen left of the primary one (negative global x).
        let left = PtRect {
            x: -1000.0,
            y: 0.0,
            w: 1000.0,
            h: 800.0,
        };
        let w = widget_pts(left.w, left.h, true, Some([0.0, 0.0]));
        assert!(hit((-1000.0, 0.0), left, w));
        assert!(!hit((0.0, 0.0), left, w));
    }

    #[test]
    fn click_through_rules() {
        assert_eq!(want_ignore(RegionKind::Full, false, false), Some(false));
        assert_eq!(want_ignore(RegionKind::Full, false, true), Some(false));
        assert_eq!(want_ignore(RegionKind::Widget, true, false), Some(false));
        assert_eq!(want_ignore(RegionKind::Widget, false, false), Some(true));
        assert_eq!(want_ignore(RegionKind::Widget, false, true), None);
        assert_eq!(want_ignore(RegionKind::Widget, true, true), None);
    }

    #[test]
    fn decide_sets_only_changes_unless_forced() {
        use RegionKind::{Full, Widget};
        // The poll's stale "ignore" must not survive apply(Full): apply forces false, and a
        // later decide with the stored false leaves it alone.
        assert_eq!(decide(Widget, false, false, Some(false), false), Some(true));
        assert_eq!(decide(Full, false, false, Some(true), true), Some(false));
        assert_eq!(decide(Full, false, false, Some(false), false), None);
        // A stored true in Full (whatever put it there) is corrected on the next decide.
        assert_eq!(decide(Full, false, false, Some(true), false), Some(false));
        // Unchanged: nothing to do; forced: set again.
        assert_eq!(decide(Widget, true, false, Some(false), false), None);
        assert_eq!(decide(Widget, true, false, Some(false), true), Some(false));
        assert_eq!(decide(Widget, false, false, None, false), Some(true));
        // A held button freezes the poll, but apply still sets.
        assert_eq!(decide(Widget, false, true, Some(false), false), None);
        assert_eq!(decide(Widget, false, true, Some(false), true), Some(true));
    }

    #[test]
    fn only_the_pinned_widget_floats() {
        let desktop = kCGDesktopIconWindowLevel as isize + 1;
        assert_eq!(level_for(RegionKind::Widget, true), 3);
        assert_eq!(level_for(RegionKind::Widget, false), desktop);
        assert_eq!(level_for(RegionKind::Full, true), desktop);
        assert_eq!(level_for(RegionKind::Full, false), desktop);
        assert!(desktop < 0); // below kCGNormalWindowLevel: under every app window
    }
}
