//! Windows window layer: a desktop-layer window over the work area, clipped to the widget
//! with a window region, active only while the user types in one of its text boxes.
//!
//! Threads: `apply`, `show`, `reapply_all` and the subclass run on the window's (UI) thread,
//! and only they change visibility or z-order. The keeper thread posts `WM_HUD_KEEP` every
//! 0.5 s (handled on the UI thread) and runs the read-only covering scan; it never waits on
//! the UI thread.
//!
//! The z-order guard: the subclass rewrites every `WM_WINDOWPOSCHANGING` so the window stays
//! directly above the desktop (`desktop_target`), never topmost unless the folded widget has
//! on-top, and never hidden after `show` until `closing`. A foreground/minimize WinEvent hook
//! re-places the window inside its callback (posting `WM_HUD_KEEP` instead if the callback
//! arrives while we are already placing). Activation hands the foreground straight back to the
//! window that had it, or, for a text box, when the user has finished typing. Dropping on-top
//! goes via `HWND_BOTTOM`, never through the app band. Evidence goes to hud.log, rate-limited.
//!
//! Our own z-order moves carry `SWP_NOOWNERZORDER` (see `set_z`): the windows this window owns
//! (IME helpers of our and WebView2's UI threads) must never decide whether a pin is applied.
//!
//! The work area is the primary monitor's (`SPI_GETWORKAREA`) only.
use crate::window::{
    above_apps, covering_suspect, desktop_target, guard_free, refused_target, stack_covers, Place, RateLimit,
    WinInfo, WindowLayer,
};
use ::windows::core::PWSTR;
use ::windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use ::windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED,
    DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE,
};
use ::windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRectRgn, DeleteObject, GetWindowRgnBox, SetWindowRgn, RGN_ERROR,
};
use ::windows::Win32::System::StationsAndDesktops::{CloseDesktop, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS};
use ::windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use ::windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use ::windows::Win32::UI::Controls::MARGINS;
use ::windows::Win32::UI::HiDpi::GetDpiForWindow;
use ::windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use ::windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use ::windows::Win32::UI::WindowsAndMessaging::*;
use hud_core::geometry::{union, widget_region, Rect};
use hud_core::view::RegionKind;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

const WM_DPICHANGED_: u32 = 0x02E0;
const MA_NOACTIVATE_: isize = 3;
const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
const SUBCLASS_ID: usize = 0x0048_5544; // "HUD"
const KEEPER_TICK: Duration = Duration::from_millis(500);
const COVER_EVERY: Duration = Duration::from_secs(30);
const COVER_LOG_CAP: usize = 64;
const STACK_CAP: usize = 4096;
const REFUSE_LOG_EVERY: Duration = Duration::from_secs(60);
const ACTIVATE_LOG_EVERY: Duration = Duration::from_secs(10);
const REFUSED: [&str; 3] = ["lift", "topmost", "hide"];
const LIFT: usize = 0;
const TOPMOST: usize = 1;
const HIDE: usize = 2;
/// Posted by the keeper thread; the UI thread re-shows and restores the z-order.
pub const WM_HUD_KEEP: u32 = WM_APP + 0x48;
/// Posted on activation and after typing: hand the foreground back, then re-place.
const WM_HUD_FOCUS: u32 = WM_APP + 0x49;
/// Timer that hands the foreground back a moment after activation, so a pin clicked in the
/// widget (which arrives over IPC just after the click) is applied while we may still raise.
const FOCUS_TIMER_ID: usize = 0x0048_5546;
const FOCUS_BACK_DELAY_MS: u32 = 250;

thread_local! {
    /// The layer whose window lives on this (UI) thread. Out-of-context WinEvent callbacks run
    /// on the thread that installed the hook, so the callback finds its layer here.
    static LAYER: RefCell<Weak<WinLayer>> = const { RefCell::new(Weak::new()) };
    /// Set while our own code moves, shows or re-places the window. A WinEvent callback that
    /// arrives then (re-entered from inside our own SetWindowPos) posts instead of placing.
    static PLACING: Cell<bool> = const { Cell::new(false) };
}

/// Run `f` with `PLACING` set (nesting keeps the outer value).
fn placing<R>(f: impl FnOnce() -> R) -> R {
    let was = PLACING.with(|p| p.replace(true));
    let r = f();
    PLACING.with(|p| p.set(was));
    r
}

/// The last foreground window that is not ours (from the hook or the activation message): where
/// the foreground goes back to.
static LAST_FG: AtomicIsize = AtomicIsize::new(0);
/// The last WinEvent seen, for the evidence lines.
static LAST_EVENT: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);
/// Diagnostics: the last desktop-window event (show/hide/reorder) and when, for the evidence lines.
static LAST_DESKTOP: Mutex<Option<(&'static str, String, Instant)>> = Mutex::new(None);
/// Diagnostics: at most 20 desktop-event lines per 10 s.
static DESKTOP_LINES: Mutex<RateLimit> = Mutex::new(RateLimit::new(20, 10_000));
/// Diagnostics: at most 20 focus-back lines per 10 s.
static FOCUS_LINES: Mutex<RateLimit> = Mutex::new(RateLimit::new(20, 10_000));
/// Clock for the rate limiters.
static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn now_ms() -> u64 {
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// " (N more)" when a rate limiter held lines back.
fn more(n: u32) -> String {
    if n == 0 {
        String::new()
    } else {
        format!(" ({n} more)")
    }
}

/// Set by the hook when the desktop (Progman/WorkerW) became the foreground; the next keep logs
/// what it did about it.
static DESKTOP_FG: Mutex<Option<&'static str>> = Mutex::new(None);

struct Inner {
    region: RegionKind,
    topmost: bool,
    shown: bool,
    closing: bool,
    /// The user types in a text box of ours: we keep the foreground.
    typing: bool,
}

/// Refusals of one kind since the last log line.
#[derive(Default)]
struct Tally {
    count: u32,
    last: Option<Instant>,
}

impl Tally {
    /// Count one; Some(n) when a line is due (at most one per `REFUSE_LOG_EVERY`).
    fn hit(&mut self, now: Instant) -> Option<u32> {
        self.count += 1;
        if self
            .last
            .is_some_and(|t| now.duration_since(t) < REFUSE_LOG_EVERY)
        {
            return None;
        }
        let n = self.count;
        self.count = 0;
        self.last = Some(now);
        Some(n)
    }
}

#[derive(Default)]
struct Evidence {
    refused: [Tally; 3],
    activated: Option<Instant>,
    desktop_fg: Option<Instant>,
    pin_refused: Option<Instant>,
    place_refused: Option<Instant>,
    above: HashSet<(String, String)>,
    /// Diagnostics: the last region line, so an unchanged clip is not logged again.
    region_line: String,
}

pub struct WinLayer {
    hwnd: isize,
    /// Windows of our own process that the z-order rules treat as another app's: the setup window, and what tests name.
    foreign: Mutex<Vec<isize>>,
    /// Test seam: the window focus falls back to instead of the shell's desktop window.
    shell: Option<isize>,
    compact: Box<dyn Fn() -> (bool, Option<[f64; 2]>) + Send + Sync>,
    hud_log: PathBuf,
    inner: Mutex<Inner>,
    ev: Mutex<Evidence>,
    /// Set while our own code moves or shows the window (its refusals are not counted).
    ours: AtomicBool,
    /// Set while our own pin request (`pin`) is inside `SetWindowPos`: the guard lets it pass.
    pinning: AtomicBool,
}

/// What the subclass owns (freed on WM_NCDESTROY).
struct Sub {
    layer: Weak<WinLayer>,
    hooks: Vec<HWINEVENTHOOK>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn to_rect(r: Rect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn hwnd_of(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

unsafe fn work_area() -> RECT {
    let mut r = RECT::default();
    let _ = SystemParametersInfoW(
        SPI_GETWORKAREA,
        0,
        Some(&mut r as *mut RECT as *mut c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    );
    r
}

unsafe fn scale(h: HWND) -> f64 {
    match GetDpiForWindow(h) {
        0 => 1.0,
        dpi => dpi as f64 / 96.0,
    }
}

/// Work-area height in CSS px.
pub fn work_area_css_height(hwnd: isize) -> f64 {
    unsafe {
        let wa = work_area();
        (wa.bottom - wa.top) as f64 / scale(hwnd_of(hwnd))
    }
}

/// Work-area width in CSS px (physical width / (dpi / 96)).
pub fn work_area_css_width(hwnd: isize) -> f64 {
    unsafe {
        let wa = work_area();
        (wa.right - wa.left) as f64 / scale(hwnd_of(hwnd))
    }
}

unsafe fn set_dwm(h: HWND, attr: i32, value: u32) {
    let _ = DwmSetWindowAttribute(
        h,
        DWMWINDOWATTRIBUTE(attr),
        &value as *const u32 as *const c_void,
        4,
    );
}

unsafe fn backdrop(h: HWND) {
    let m = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(h, &m);
    set_dwm(h, 38, 1); // DWMWA_SYSTEMBACKDROP_TYPE = none
    set_dwm(h, 33, 1); // DWMWA_WINDOW_CORNER_PREFERENCE = do not round
    set_dwm(h, 34, 0xFFFF_FFFE); // DWMWA_BORDER_COLOR = none
}

unsafe fn is_topmost(h: HWND) -> bool {
    GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
}

/// Insert-after handle for `Place::TopOfNormal`. `HWND_NOTOPMOST` does nothing for a window that
/// is already not topmost (so after Show desktop raised a WorkerW we would stay below it);
/// `HWND_TOP` never makes a window topmost.
fn top_of_normal(topmost: bool) -> HWND {
    if topmost {
        HWND_NOTOPMOST
    } else {
        HWND_TOP
    }
}

impl WinLayer {
    /// Take over an existing window (call once per window, on its UI thread): styles, subclass,
    /// size, backdrop, keeper. `compact` (compact flag and saved position) is read whenever the widget region is computed.
    /// `start`: what the window shows first; a pinned one was made topmost and must not lose that here.
    pub fn attach(
        hwnd: isize,
        compact: impl Fn() -> (bool, Option<[f64; 2]>) + Send + Sync + 'static,
        start: (RegionKind, bool),
        hud_log: PathBuf,
    ) -> Arc<WinLayer> {
        Self::attach_with(hwnd, Vec::new(), None, Box::new(compact), start, hud_log)
    }

    fn attach_with(
        hwnd: isize,
        foreign: Vec<isize>,
        shell: Option<isize>,
        compact: Box<dyn Fn() -> (bool, Option<[f64; 2]>) + Send + Sync>,
        (region, topmost): (RegionKind, bool),
        hud_log: PathBuf,
    ) -> Arc<WinLayer> {
        let layer = Arc::new(WinLayer {
            hwnd,
            foreign: Mutex::new(foreign),
            shell,
            compact,
            hud_log,
            inner: Mutex::new(Inner {
                region,
                topmost,
                shown: false,
                closing: false,
                typing: false,
            }),
            ev: Mutex::new(Evidence::default()),
            ours: AtomicBool::new(false),
            pinning: AtomicBool::new(false),
        });
        let h = layer.h();
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let ex = (ex | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex as isize);
            // Out-of-context hooks call back on this (the UI) thread while it pumps messages.
            // Not WINEVENT_SKIPOWNPROCESS: the callback skips our own windows itself (`is_ours`),
            // so the test seam's `foreign` windows count as apps.
            LAYER.with(|l| *l.borrow_mut() = Arc::downgrade(&layer));
            let flags = WINEVENT_OUTOFCONTEXT;
            let hooks: Vec<HWINEVENTHOOK> = [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                // Diagnostics only (logged, never re-placed on): desktop windows shown, hidden, reordered.
                (EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER),
            ]
            .into_iter()
            .map(|(lo, hi)| SetWinEventHook(lo, hi, None, Some(win_event), 0, 0, flags))
            .filter(|k| !k.is_invalid())
            .collect();
            // The subclass owns one boxed `Sub`; it is freed on WM_NCDESTROY.
            let data = Box::into_raw(Box::new(Sub {
                layer: Arc::downgrade(&layer),
                hooks,
            })) as usize;
            if !SetWindowSubclass(h, Some(subclass), SUBCLASS_ID, data).as_bool() {
                let sub = Box::from_raw(data as *mut Sub);
                for k in &sub.hooks {
                    let _ = UnhookWinEvent(*k);
                }
            }
        }
        layer.reapply_all();
        let weak = Arc::downgrade(&layer);
        std::thread::spawn(move || keeper(weak));
        layer
    }

    fn h(&self) -> HWND {
        hwnd_of(self.hwnd)
    }

    fn log(&self, line: &str) {
        hud_core::logs::append_capped(&self.hud_log, line);
    }

    /// The widget rectangle in window-relative physical px.
    unsafe fn widget_rect(&self) -> RECT {
        let (compact, pos) = (self.compact)();
        to_rect(self.widget_region_at(compact, pos))
    }

    unsafe fn widget_region_at(&self, compact: bool, pos: Option<[f64; 2]>) -> Rect {
        let wa = work_area();
        widget_region(
            wa.right - wa.left,
            wa.bottom - wa.top,
            scale(self.h()),
            compact,
            pos,
        )
    }

    /// Run our own window call (refusals inside it are not counted; WinEvent callbacks during
    /// it post instead of placing).
    unsafe fn as_ours<R>(&self, f: impl FnOnce() -> R) -> R {
        self.ours.store(true, Ordering::SeqCst);
        let r = placing(f);
        self.ours.store(false, Ordering::SeqCst);
        r
    }

    /// Our own window, or another window of our process that the test seam does not mark as an app.
    unsafe fn is_ours(&self, w: HWND) -> bool {
        let id = w.0 as isize;
        if id == self.hwnd {
            return true;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, Some(&mut pid));
        pid == std::process::id() && !lock(&self.foreign).contains(&id)
    }

    /// Ours, or another HUD's on this computer. The keyboard is never given back to one: it would hand it on to us.
    unsafe fn is_hud(&self, w: HWND) -> bool {
        self.is_ours(w) || class_of(w) == class_of(self.h()) && titled(w, &title_of(self.h()))
    }

    /// Re-place now, or post `WM_HUD_KEEP` if we are already inside our own placing (UI thread).
    unsafe fn keep_or_post(&self) {
        if PLACING.with(|p| p.get()) {
            let _ = PostMessageW(Some(self.h()), WM_HUD_KEEP, WPARAM(0), LPARAM(0));
        } else {
            self.keep_now();
        }
    }

    /// Drop topmost without ever passing over an app: to the bottom first (`HWND_BOTTOM` drops
    /// topmost and is below everything), then `place` lifts it to directly above the desktop.
    /// For a moment it may be under the wallpaper, never over an app. Never `HWND_NOTOPMOST`.
    unsafe fn unpin(&self) {
        self.set_z(HWND_BOTTOM);
    }

    /// Move in z-order only (UI thread; no lock held); false when Windows refused the call.
    ///
    /// `SWP_NOOWNERZORDER`: only this window moves. Without it Windows moves an owner together
    /// with the windows it owns, and when one of those is already topmost while the owner is not
    /// (WebView2's IME helper, left there by an earlier pin), it turns `HWND_TOPMOST` for the
    /// owner into "stay where you are", reports success and re-stacks the owned windows instead:
    /// the pin that did nothing, retried by every keep.
    unsafe fn set_z(&self, after: HWND) -> bool {
        let h = self.h();
        self.as_ours(|| {
            SetWindowPos(
                h,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
            .is_ok()
        })
    }

    /// Ask Windows for topmost (UI thread; no lock held). The guard lets exactly this request
    /// pass while the pin is asked but not applied yet.
    unsafe fn pin(&self) {
        self.pinning.store(true, Ordering::SeqCst);
        self.set_z(HWND_TOPMOST);
        self.pinning.store(false, Ordering::SeqCst);
    }

    /// Every top-level window, top to bottom (at most `STACK_CAP`).
    unsafe fn stack(&self) -> Vec<WinInfo> {
        let pid_self = std::process::id();
        let hud = (class_of(self.h()), title_of(self.h()));
        let mut out = Vec::new();
        let mut cur = GetTopWindow(None);
        while let Ok(w) = cur {
            if out.len() >= STACK_CAP {
                break;
            }
            let id = w.0 as isize;
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut pid));
            let mut r = RECT::default();
            let _ = GetWindowRect(w, &mut r);
            let visible = IsWindowVisible(w).as_bool();
            let class = class_of(w);
            // another HUD on this computer wants the same place: each would put itself below the other
            let own = pid == pid_self && !lock(&self.foreign).contains(&id) || class == hud.0 && titled(w, &hud.1);
            out.push(WinInfo {
                id,
                class,
                ex_style: GetWindowLongPtrW(w, GWL_EXSTYLE) as u32,
                visible,
                iconic: IsIconic(w).as_bool(),
                cloaked: visible && cloaked(w),
                own,
                rect: (r.left, r.top, r.right, r.bottom),
            });
            cur = GetWindow(w, GW_HWNDNEXT);
        }
        out
    }

    /// Put the window directly above the desktop, below every app (UI thread; no lock held).
    unsafe fn place_in(&self, stack: &[WinInfo]) {
        self.place_at(stack, desktop_target(stack, self.hwnd));
    }

    /// Go to `place` (chosen from `stack`). Windows refuses `After(x)` with access denied when
    /// `x` belongs to a process of higher integrity; `refused_target` says where to go instead.
    unsafe fn place_at(&self, stack: &[WinInfo], place: Place) {
        match place {
            Place::Keep => {}
            Place::After(x) => {
                if !self.set_z(hwnd_of(x)) {
                    let instead = refused_target(stack);
                    if instead == Place::Bottom {
                        self.set_z(HWND_BOTTOM);
                    }
                    self.place_refused(hwnd_of(x), instead);
                }
            }
            Place::TopOfNormal => {
                self.set_z(top_of_normal(is_topmost(self.h())));
            }
            Place::Bottom => {
                self.set_z(HWND_BOTTOM);
            }
        }
    }

    /// Windows refused to put us after `x`: one line per `REFUSE_LOG_EVERY`.
    unsafe fn place_refused(&self, x: HWND, instead: Place) {
        let now = Instant::now();
        {
            let mut e = lock(&self.ev);
            if e.place_refused
                .is_some_and(|t| now.duration_since(t) < REFUSE_LOG_EVERY)
            {
                return;
            }
            e.place_refused = Some(now);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(x, Some(&mut pid));
        self.log(&format!(
            "window layer: place after {} ({}) refused by Windows; {instead:?} instead",
            class_of(x),
            exe_of(pid)
        ));
    }

    unsafe fn place(&self) {
        self.place_in(&self.stack());
    }

    /// `WM_WINDOWPOSCHANGING`: refuse lifts, unwanted topmost and hides (see the module doc).
    unsafe fn guard_pos(&self, wp: &mut WINDOWPOS) {
        let (region, topmost, shown, closing) = {
            let i = lock(&self.inner);
            (i.region, i.topmost, i.shown, i.closing)
        };
        let ours = self.ours.load(Ordering::SeqCst);
        let mut refused = Vec::new();
        // Our own move to the bottom (unpin) is never above an app: let it through as asked.
        let ours_bottom = ours && wp.hwndInsertAfter == HWND_BOTTOM;
        // On top asked: free once the window is topmost, and for our own pin request (flagged,
        // because Windows passes a topmost raise here as a concrete insert-after window, not
        // HWND_TOPMOST). Asked but not applied: still a desktop-layer window, guarded, so that
        // Windows cannot bend our own placing (a lift without foreground rights goes behind the
        // foreground window, which after Show desktop is the desktop itself).
        let free = guard_free(
            region == RegionKind::Widget && topmost,
            is_topmost(self.h()),
            self.pinning.load(Ordering::SeqCst),
        );
        if !free && !ours_bottom {
            let to_top = wp.hwndInsertAfter == HWND_TOPMOST;
            let z = wp.flags.0 & SWP_NOZORDER.0 == 0;
            if z || to_top {
                let before = (wp.hwndInsertAfter, wp.flags);
                let stack = self.stack();
                let me_topmost = stack
                    .iter()
                    .any(|w| w.id == self.hwnd && w.ex_style & WS_EX_TOPMOST.0 != 0);
                match desktop_target(&stack, self.hwnd) {
                    Place::After(x) => wp.hwndInsertAfter = hwnd_of(x),
                    Place::TopOfNormal => wp.hwndInsertAfter = top_of_normal(me_topmost),
                    Place::Bottom => wp.hwndInsertAfter = HWND_BOTTOM,
                    Place::Keep => wp.flags |= SWP_NOZORDER,
                }
                if z && !ours && (to_top || before != (wp.hwndInsertAfter, wp.flags)) {
                    refused.push(if to_top { TOPMOST } else { LIFT });
                }
            }
        }
        if wp.flags.0 & SWP_HIDEWINDOW.0 != 0 && shown && !closing {
            wp.flags = SET_WINDOW_POS_FLAGS(wp.flags.0 & !SWP_HIDEWINDOW.0);
            refused.push(HIDE);
        }
        for kind in refused {
            let due = lock(&self.ev).refused[kind].hit(Instant::now());
            if let Some(n) = due {
                self.log(&format!(
                    "window layer: refused {}, {n} since the last line",
                    REFUSED[kind]
                ));
            }
        }
    }

    /// Shown and not closing: hides and minimises are refused.
    fn guarding(&self) -> bool {
        let i = lock(&self.inner);
        i.shown && !i.closing
    }

    /// Test seam: change the stored region/on-top without applying anything.
    pub fn set_state_for_test(&self, region: RegionKind, topmost: bool) {
        let mut i = lock(&self.inner);
        i.region = region;
        i.topmost = topmost;
    }

    /// `WM_HUD_FOCUS` (posted on activation): while we are the foreground (so allowed to), hand
    /// it back to the last foreground window that is not ours if it exists, is visible, not
    /// minimised (focus would be invisible) and not cloaked (another virtual desktop: switching
    /// to it would switch desktops); otherwise to the desktop, so the HUD never keeps focus.
    /// Log it; re-place.
    unsafe fn give_focus_back(&self) {
        if lock(&self.inner).typing {
            return;
        }
        let h = self.h();
        let mut returned = None;
        let fg = GetForegroundWindow();
        let branch = if fg == h {
            self.pin_while_foreground();
            let prev = hwnd_of(LAST_FG.load(Ordering::SeqCst));
            let unusable = if prev.0.is_null() {
                Some("none recorded")
            } else if self.is_ours(prev) {
                Some("ours")
            } else if !IsWindow(Some(prev)).as_bool() {
                Some("gone")
            } else if !IsWindowVisible(prev).as_bool() {
                Some("hidden")
            } else if IsIconic(prev).as_bool() {
                Some("minimised")
            } else if cloaked(prev) {
                Some("cloaked")
            } else {
                None
            };
            let prev_class = if prev.0.is_null() {
                "none".to_string()
            } else {
                class_of(prev)
            };
            let first = match unusable {
                None if placing(|| SetForegroundWindow(prev)).as_bool() => {
                    returned = Some(prev_class.clone());
                    None
                }
                None => Some(format!("SetForegroundWindow({prev_class}) failed")),
                Some(why) => Some(format!("prev {prev_class} unusable ({why})")),
            };
            match first {
                None => format!("returned to {prev_class}"),
                Some(first) => {
                    let desktop = match self.shell {
                        Some(x) => hwnd_of(x),
                        None => GetShellWindow(),
                    };
                    if desktop.0.is_null() {
                        format!("{first}; no desktop window")
                    } else if placing(|| SetForegroundWindow(desktop)).as_bool() {
                        returned = Some("the desktop".to_string());
                        format!("{first}; desktop ok")
                    } else {
                        format!("{first}; desktop failed")
                    }
                }
            }
        } else {
            "not ours foreground".to_string()
        };
        if let Some(n) = lock(&FOCUS_LINES).allow(now_ms()) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            let fg_class = if fg.0.is_null() {
                "none".to_string()
            } else {
                class_of(fg)
            };
            self.log(&format!(
                "window layer: focus back: foreground at run {fg_class} ({}); {branch}{}",
                exe_of(pid),
                more(n)
            ));
        }
        self.activated(returned.as_deref());
        self.keep_or_post();
    }

    /// On top asked but not applied, and we are the foreground (so Windows lets us raise): pin now.
    unsafe fn pin_while_foreground(&self) {
        let (region, topmost) = {
            let i = lock(&self.inner);
            (i.region, i.topmost)
        };
        let h = self.h();
        if region == RegionKind::Widget && topmost && !is_topmost(h) && GetForegroundWindow() == h {
            self.pin();
            self.check_pinned();
        }
    }

    /// After asking for topmost: if Windows did not apply it (it can return success and change
    /// nothing), one line per `REFUSE_LOG_EVERY`.
    unsafe fn check_pinned(&self) {
        let h = self.h();
        if is_topmost(h) {
            return;
        }
        let now = Instant::now();
        {
            let mut e = lock(&self.ev);
            if e.pin_refused
                .is_some_and(|t| now.duration_since(t) < REFUSE_LOG_EVERY)
            {
                return;
            }
            e.pin_refused = Some(now);
        }
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        self.log(&format!(
            "window layer: topmost not applied (foreground is {} ({}))",
            class_of(fg),
            exe_of(pid)
        ));
    }

    /// Activation: one line per `ACTIVATE_LOG_EVERY`, with where the foreground went back to.
    unsafe fn activated(&self, returned: Option<&str>) {
        let now = Instant::now();
        {
            let mut e = lock(&self.ev);
            if e.activated
                .is_some_and(|t| now.duration_since(t) < ACTIVATE_LOG_EVERY)
            {
                return;
            }
            e.activated = Some(now);
        }
        let fg = match LAST_FG.load(Ordering::SeqCst) {
            0 => GetForegroundWindow(),
            x => hwnd_of(x),
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let back = match returned {
            Some(class) => format!("focus returned to {class}"),
            None => "focus not returned".to_string(),
        };
        self.log(&format!(
            "window layer: activated (foreground was {} ({})); {back}",
            class_of(fg),
            exe_of(pid)
        ));
    }

    /// The desktop became the foreground: one line per `ACTIVATE_LOG_EVERY` with what keep chose.
    fn desktop_fg_line(&self, class: &str, place: &str, topmost: bool) {
        let now = Instant::now();
        {
            let mut e = lock(&self.ev);
            if e.desktop_fg
                .is_some_and(|t| now.duration_since(t) < ACTIVATE_LOG_EVERY)
            {
                return;
            }
            e.desktop_fg = Some(now);
        }
        self.log(&format!(
            "window layer: desktop foreground ({class}); place {place}, topmost {topmost}"
        ));
    }

    /// Log app windows we were found above (new (class, exe) only, at most `COVER_LOG_CAP`).
    unsafe fn log_above(&self, stack: &[WinInfo], region: RegionKind) {
        let mut wr = RECT::default();
        if GetWindowRect(self.h(), &mut wr).is_err() {
            return;
        }
        let area = match region {
            RegionKind::Full => (wr.left, wr.top, wr.right, wr.bottom),
            RegionKind::Widget => {
                let w = self.widget_rect();
                (
                    wr.left + w.left,
                    wr.top + w.top,
                    wr.left + w.right,
                    wr.top + w.bottom,
                )
            }
        };
        let hits = above_apps(stack, self.hwnd, area);
        if hits.is_empty() {
            return;
        }
        let mut last = match *lock(&LAST_EVENT) {
            Some((name, t)) => format!("{name} {} ms ago", t.elapsed().as_millis()),
            None => "none".to_string(),
        };
        match &*lock(&LAST_DESKTOP) {
            Some((name, class, t)) => {
                last += &format!(
                    "; last desktop event {name} {class} {} ms ago",
                    t.elapsed().as_millis()
                )
            }
            None => last += "; last desktop event none",
        }
        for i in hits {
            let w = &stack[i];
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd_of(w.id), Some(&mut pid));
            let key = (w.class.clone(), exe_of(pid));
            let new = {
                let mut e = lock(&self.ev);
                e.above.len() < COVER_LOG_CAP && e.above.insert(key.clone())
            };
            if new {
                self.log(&format!(
                    "window layer: was above {} ({}); last event {last}",
                    key.0, key.1
                ));
            }
        }
    }

    /// Clip the window to the widget rectangle (UI thread).
    unsafe fn clip_to_widget(&self) {
        let r = self.widget_rect();
        self.clip_to(r);
        self.region_line(Some(r));
    }

    /// Diagnostics: one line when the settled clip changes (`None` = no region, full window):
    /// region (window-relative), window rect, client origin on screen, DPI and work area.
    unsafe fn region_line(&self, r: Option<RECT>) {
        let h = self.h();
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let mut org = POINT::default();
        let _ = ClientToScreen(h, &mut org);
        let wa = work_area();
        let rect = |r: &RECT| {
            format!(
                "({},{},{},{} = {}x{})",
                r.left,
                r.top,
                r.right,
                r.bottom,
                r.right - r.left,
                r.bottom - r.top
            )
        };
        let region = match r {
            Some(r) => rect(&r),
            None => "none (full window)".to_string(),
        };
        let line = format!(
            "window layer: region {region} window {} client origin ({},{}) dpi {} work area {}",
            rect(&wr),
            org.x,
            org.y,
            GetDpiForWindow(h),
            rect(&wa)
        );
        {
            let mut e = lock(&self.ev);
            if e.region_line == line {
                return;
            }
            e.region_line = line.clone();
        }
        self.log(&line);
    }

    unsafe fn clip_to(&self, r: RECT) {
        let rgn = CreateRectRgn(r.left, r.top, r.right, r.bottom);
        // On success the system owns the region; on failure it is still ours to free.
        if !rgn.is_invalid() && SetWindowRgn(self.h(), Some(rgn), true) == 0 {
            let _ = DeleteObject(rgn.into());
        }
    }

    /// Region and z-order for the given state (UI thread; no lock held).
    unsafe fn apply_now(&self, region: RegionKind, topmost: bool) {
        let h = self.h();
        match region {
            RegionKind::Full => {
                SetWindowRgn(h, None, true);
                self.region_line(None);
            }
            RegionKind::Widget => self.clip_to_widget(),
        }
        // Only the widget may ever be topmost; the full-size window never is.
        if topmost && matches!(region, RegionKind::Widget) {
            self.pin();
            self.check_pinned();
            if !is_topmost(h) {
                // Not applied: stay visible above the desktop, below apps; every keep asks
                // again.
                self.place();
            }
        } else {
            if is_topmost(h) {
                self.unpin();
            }
            self.place();
        }
    }

    /// Suspicious visible top-level windows of other processes above ours that overlap the
    /// widget, as (class, exe) (read-only calls only; see `covering_suspect`).
    unsafe fn covering(&self, we_topmost: bool) -> Vec<(String, String)> {
        let h = self.h();
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() {
            return Vec::new();
        }
        let wid = self.widget_rect();
        let card = RECT {
            left: wr.left + wid.left,
            top: wr.top + wid.top,
            right: wr.left + wid.right,
            bottom: wr.top + wid.bottom,
        };
        let own = std::process::id();
        let mut out = Vec::new();
        let mut cur = GetWindow(h, GW_HWNDPREV);
        let mut guard = 0;
        while let Ok(o) = cur {
            guard += 1;
            if guard > 1000 {
                break;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(o, Some(&mut pid));
            if pid != own && IsWindowVisible(o).as_bool() && !IsIconic(o).as_bool() && !cloaked(o) {
                let mut r = RECT::default();
                if GetWindowRect(o, &mut r).is_ok()
                    && r.right > r.left
                    && r.bottom > r.top
                    && r.left < card.right
                    && r.right > card.left
                    && r.top < card.bottom
                    && r.bottom > card.top
                {
                    let ex = GetWindowLongPtrW(o, GWL_EXSTYLE) as u32;
                    let (class, exe) = (class_of(o), exe_of(pid));
                    if covering_suspect(ex, &exe, &class, we_topmost) {
                        out.push((class, exe));
                    }
                }
            }
            cur = GetWindow(o, GW_HWNDPREV);
        }
        out
    }
}

/// What a window really paints: without the unseen border it can be resized by, and nothing for a window cut to a
/// shape of its own.
///
/// # Safety
/// Any window handle, also one that is gone.
unsafe fn solid_rect(w: HWND) -> (i32, i32, i32, i32) {
    let mut r = RECT::default();
    let size = std::mem::size_of::<RECT>() as u32;
    let shaped = GetWindowRgnBox(w, &mut r) != RGN_ERROR;
    if shaped || DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size).is_err() {
        return (0, 0, 0, 0);
    }
    (r.left, r.top, r.right, r.bottom)
}

/// The lock screen (or another secure desktop) has the input: this account cannot open it.
fn locked() -> bool {
    // SAFETY: plain calls; the handle is closed again at once.
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) {
            Ok(d) => {
                let _ = CloseDesktop(d);
                false
            }
            Err(_) => true,
        }
    }
}

impl WindowLayer for WinLayer {
    fn covered(&self) -> bool {
        let full = matches!(lock(&self.inner).region, RegionKind::Full);
        // SAFETY: read-only calls about our own window and the window list.
        unsafe {
            let mut r = RECT::default();
            if GetWindowRect(self.h(), &mut r).is_err() {
                return false;
            }
            if !full {
                let w = self.widget_rect();
                r = RECT { left: r.left + w.left, top: r.top + w.top, right: r.left + w.right, bottom: r.top + w.bottom };
            }
            let mut stack = self.stack();
            for w in stack.iter_mut().filter(|w| w.id != self.hwnd) {
                w.rect = solid_rect(hwnd_of(w.id));
            }
            locked() || stack_covers(&stack, self.hwnd, (r.left, r.top, r.right, r.bottom))
        }
    }

    fn apply(&self, region: RegionKind, topmost: bool) {
        let was = {
            let mut i = lock(&self.inner);
            i.topmost = topmost;
            std::mem::replace(&mut i.region, region)
        };
        unsafe { self.apply_now(region, topmost) }
        if was != region {
            self.typing(false); // the text box is out of sight
        }
    }

    fn typing(&self, on: bool) {
        let h = self.h();
        let was = std::mem::replace(&mut lock(&self.inner).typing, on);
        // SAFETY: plain calls about our own window, on its thread.
        unsafe {
            if !on {
                if was {
                    let _ = PostMessageW(Some(h), WM_HUD_FOCUS, WPARAM(0), LPARAM(0));
                }
            } else if GetForegroundWindow() != h && !placing(|| SetForegroundWindow(h)).as_bool() {
                lock(&self.inner).typing = false;
                let _ = SetFocus(None); // after the click the page has the focus among our own windows: the box would look ready
                self.log("window layer: Windows refused the keyboard for a text box");
            }
        }
    }

    fn show(&self) {
        let topmost = {
            let mut i = lock(&self.inner);
            i.shown = true;
            i.topmost
        };
        unsafe {
            let h = self.h();
            self.as_ours(|| {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            });
            if !topmost {
                self.place();
            }
        }
    }

    fn other_window(&self, raw: isize) {
        lock(&self.foreign).push(raw);
    }

    fn closing(&self) {
        lock(&self.inner).closing = true;
    }

    fn cursor_in_widget(&self) -> bool {
        unsafe {
            let (mut pt, mut wr) = (POINT::default(), RECT::default());
            if GetCursorPos(&mut pt).is_err() || GetWindowRect(self.h(), &mut wr).is_err() {
                return true; // unknown counts as touching: never install on a guess
            }
            let r = self.widget_rect();
            let (x, y) = (pt.x - wr.left, pt.y - wr.top);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        }
    }

    fn reregion(&self, prev: Option<[f64; 2]>) {
        if !matches!(lock(&self.inner).region, RegionKind::Widget) {
            return;
        }
        unsafe {
            match prev {
                None => self.clip_to_widget(),
                Some(p) => {
                    let (compact, pos) = (self.compact)();
                    let now = self.widget_region_at(compact, pos);
                    let was = self.widget_region_at(compact, Some(p));
                    self.clip_to(to_rect(union(was, now)));
                }
            }
        }
    }

    fn reapply_all(&self) {
        let (region, topmost) = {
            let i = lock(&self.inner);
            (i.region, i.topmost)
        };
        unsafe {
            let h = self.h();
            let wa = work_area();
            self.as_ours(|| {
                let _ = SetWindowPos(
                    h,
                    None,
                    wa.left,
                    wa.top,
                    wa.right - wa.left,
                    wa.bottom - wa.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            });
            backdrop(h);
            self.apply_now(region, topmost);
        }
    }

    fn work_width_css(&self) -> f64 {
        work_area_css_width(self.hwnd)
    }

    fn work_height_css(&self) -> f64 {
        work_area_css_height(self.hwnd)
    }
}

impl WinLayer {
    /// `WM_HUD_KEEP` on the UI thread: re-show (after the first `show`, until `closing`), then
    /// topmost only in Widget with on-top asked, otherwise not topmost and directly above the
    /// desktop (logging any app window we were found above).
    unsafe fn keep_now(&self) {
        placing(|| self.keep_inner());
    }

    unsafe fn keep_inner(&self) {
        let (region, topmost, shown, closing) = {
            let i = lock(&self.inner);
            (i.region, i.topmost, i.shown, i.closing)
        };
        let h = self.h();
        let desktop_fg = lock(&DESKTOP_FG).take();
        let was_topmost = is_topmost(h);
        if shown && !closing && (!IsWindowVisible(h).as_bool() || IsIconic(h).as_bool()) {
            self.as_ours(|| {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            });
        }
        if region == RegionKind::Widget && topmost {
            if !is_topmost(h) {
                self.pin();
                self.check_pinned();
            }
            if is_topmost(h) {
                if let Some(class) = desktop_fg {
                    self.desktop_fg_line(class, "none (on-top asked)", was_topmost);
                }
            } else {
                // On top asked but refused: keep it visible directly above the desktop (never
                // left under the wallpaper after Show desktop or a full-screen app).
                let stack = self.stack();
                let place = desktop_target(&stack, self.hwnd);
                if let Some(class) = desktop_fg {
                    self.desktop_fg_line(
                        class,
                        &format!("{place:?} (on-top asked, not applied)"),
                        was_topmost,
                    );
                }
                self.place_at(&stack, place);
            }
        } else {
            if is_topmost(h) {
                self.unpin();
            }
            let stack = self.stack();
            if shown && !is_topmost(h) {
                self.log_above(&stack, region);
            }
            let place = desktop_target(&stack, self.hwnd);
            if let Some(class) = desktop_fg {
                self.desktop_fg_line(class, &format!("{place:?}"), was_topmost);
            }
            self.place_at(&stack, place);
        }
    }
}

/// Every 0.5 s post `WM_HUD_KEEP` (asynchronous; the UI thread does the work). Every 30 s,
/// while in Widget and shown, log newly seen suspicious covering windows (read-only scan,
/// at most `COVER_LOG_CAP` distinct (class, exe) per run). Stops when the layer or window is gone.
fn keeper(layer: Weak<WinLayer>) {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut last_cover = Instant::now();
    loop {
        std::thread::sleep(KEEPER_TICK);
        let Some(l) = layer.upgrade() else { return };
        let h = l.h();
        if !unsafe { IsWindow(Some(h)) }.as_bool() {
            return;
        }
        let _ = unsafe { PostMessageW(Some(h), WM_HUD_KEEP, WPARAM(0), LPARAM(0)) };
        if last_cover.elapsed() < COVER_EVERY || seen.len() >= COVER_LOG_CAP {
            continue;
        }
        last_cover = Instant::now();
        let (region, shown) = {
            let i = lock(&l.inner);
            (i.region, i.shown)
        };
        if region != RegionKind::Widget || !shown {
            continue;
        }
        let we_topmost = unsafe { is_topmost(h) };
        for key in unsafe { l.covering(we_topmost) } {
            if seen.len() < COVER_LOG_CAP && !seen.contains(&key) {
                l.log(&format!(
                    "window layer: widget covered by {} ({})",
                    key.0, key.1
                ));
                seen.insert(key);
            }
        }
    }
}

unsafe fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4).is_ok() && v != 0
}

unsafe fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(h, &mut buf);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Whether `w` has the title of a HUD's window: `hud`, or the one from before the rename.
unsafe fn titled(w: HWND, hud: &str) -> bool {
    [hud, "Claude HUD"].contains(&title_of(w).as_str())
}

/// Without a message to the window, which may belong to another thread or to a program that hangs.
unsafe fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = InternalGetWindowText(h, &mut buf);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn exe_of(pid: u32) -> String {
    let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return format!("pid {pid}");
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let name =
        if QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
        {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            full.rsplit('\\').next().unwrap_or("").to_string()
        } else {
            format!("pid {pid}")
        };
    let _ = CloseHandle(p);
    name
}

/// Diagnostics: a desktop window (Progman/WorkerW/Shell_TrayWnd) was shown, hidden or reordered,
/// or the desktop's children were reordered. Logged (rate-limited) and recorded for the "was
/// above" line; placement is not touched. Cheap filters first: only whole windows, only
/// top-level ones, then the class.
unsafe fn desktop_event(event: u32, hwnd: HWND, object: i32) {
    let name = match event {
        EVENT_OBJECT_SHOW => "show",
        EVENT_OBJECT_HIDE => "hide",
        EVENT_OBJECT_REORDER => "reorder",
        _ => return,
    };
    if hwnd.0.is_null() {
        return;
    }
    if event != EVENT_OBJECT_REORDER
        && (object != OBJID_WINDOW.0 || GetAncestor(hwnd, GA_ROOT) != hwnd)
    {
        return;
    }
    let class = if event == EVENT_OBJECT_REORDER && hwnd == GetDesktopWindow() {
        "(desktop root)".to_string()
    } else {
        let c = class_of(hwnd);
        if !matches!(c.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
            return;
        }
        c
    };
    let now = Instant::now();
    let since = {
        let mut last = lock(&LAST_DESKTOP);
        let since = last
            .as_ref()
            .map(|(_, _, t)| now.duration_since(*t).as_millis());
        *last = Some((name, class.clone(), now));
        since
    };
    let Some(n) = lock(&DESKTOP_LINES).allow(now_ms()) else {
        return;
    };
    let Some(layer) = LAYER.with(|l| l.borrow().upgrade()) else {
        return;
    };
    let since = match since {
        Some(ms) => format!("+{ms} ms since last"),
        None => "first".to_string(),
    };
    let obj = if event == EVENT_OBJECT_REORDER {
        format!(" object {object}")
    } else {
        String::new()
    };
    layer.log(&format!(
        "window layer: desktop event {name} {class}{obj} ({since}){}",
        more(n)
    ));
}

/// Foreground and minimize events of windows that are not ours: record the event and re-place
/// right here in the callback (it runs on the UI thread), or post if we are already placing.
unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if matches!(
        event,
        EVENT_OBJECT_SHOW | EVENT_OBJECT_HIDE | EVENT_OBJECT_REORDER
    ) {
        desktop_event(event, hwnd, object);
        return;
    }
    let name = match event {
        EVENT_SYSTEM_FOREGROUND => "foreground",
        EVENT_SYSTEM_MINIMIZESTART => "minimize start",
        EVENT_SYSTEM_MINIMIZEEND => "minimize end",
        _ => return,
    };
    let Some(layer) = LAYER.with(|l| l.borrow().upgrade()) else {
        return;
    };
    if hwnd.0.is_null() || layer.is_ours(hwnd) {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND && !layer.is_hud(hwnd) {
        LAST_FG.store(hwnd.0 as isize, Ordering::SeqCst);
        match class_of(hwnd).as_str() {
            "Progman" => *lock(&DESKTOP_FG) = Some("Progman"),
            "WorkerW" => *lock(&DESKTOP_FG) = Some("WorkerW"),
            _ => {}
        }
    }
    *lock(&LAST_EVENT) = Some((name, Instant::now()));
    layer.keep_or_post();
}

unsafe extern "system" fn subclass(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let layer = || (*(data as *const Sub)).layer.upgrade();
    if msg == WM_MOUSEACTIVATE {
        // Clicks must never activate this window (and must not be swallowed as an activation click).
        return LRESULT(MA_NOACTIVATE_);
    }
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(h, Some(subclass), SUBCLASS_ID);
        let sub = Box::from_raw(data as *mut Sub);
        for k in &sub.hooks {
            let _ = UnhookWinEvent(*k);
        }
        LAYER.with(|l| {
            let mut l = l.borrow_mut();
            if l.upgrade().is_some_and(|x| x.hwnd == h.0 as isize) {
                *l = Weak::new();
            }
        });
        return DefSubclassProc(h, msg, wp, lp);
    }
    if msg == WM_HUD_KEEP {
        if let Some(layer) = layer() {
            layer.keep_now();
        }
        return LRESULT(0);
    }
    if msg == WM_TIMER && wp.0 == FOCUS_TIMER_ID {
        let _ = KillTimer(Some(h), FOCUS_TIMER_ID);
        if let Some(layer) = layer() {
            layer.give_focus_back();
        }
        return LRESULT(0);
    }
    if msg == WM_HUD_FOCUS {
        if let Some(layer) = layer() {
            layer.give_focus_back();
        }
        return LRESULT(0);
    }
    if msg == WM_SYSCOMMAND && (wp.0 & 0xFFF0) as u32 == SC_MINIMIZE {
        if let Some(layer) = layer() {
            if layer.guarding() {
                return LRESULT(0); // never minimised while shown
            }
        }
    }
    if msg == WM_SIZE && wp.0 as u32 == SIZE_MINIMIZED {
        if let Some(layer) = layer() {
            if layer.guarding() {
                // Restore now rather than at the next keeper tick.
                let _ = PostMessageW(Some(h), WM_HUD_KEEP, WPARAM(0), LPARAM(0));
            }
        }
    }
    if msg == WM_WINDOWPOSCHANGING && lp.0 != 0 {
        if let Some(layer) = layer() {
            layer.guard_pos(&mut *(lp.0 as *mut WINDOWPOS));
        }
    }
    if msg == WM_ACTIVATE && wp.0 & 0xFFFF == WA_INACTIVE as usize {
        // Another window has the keyboard. If we are activated again, it is not for the text box.
        if let Some(layer) = layer() {
            lock(&layer.inner).typing = false;
        }
    }
    if msg == WM_ACTIVATE && wp.0 & 0xFFFF != WA_INACTIVE as usize {
        // lParam is the window being deactivated (NULL if it is another thread's): the best
        // answer to "where does the foreground go back to"; else the hook's last foreground.
        let prev = HWND(lp.0 as *mut c_void);
        if let Some(layer) = layer() {
            if !prev.0.is_null() && !layer.is_hud(prev) {
                LAST_FG.store(lp.0, Ordering::SeqCst);
            }
        }
        // Handed back from a timer, after this activation has finished (we are then the
        // foreground, so SetForegroundWindow is allowed), not nested inside it. The short delay
        // lets a pin clicked in the widget arrive while we may still raise. Re-arming resets it.
        if SetTimer(Some(h), FOCUS_TIMER_ID, FOCUS_BACK_DELAY_MS, None) == 0 {
            let _ = PostMessageW(Some(h), WM_HUD_FOCUS, WPARAM(0), LPARAM(0));
        }
    }
    if msg == WM_NCACTIVATE && wp.0 != 0 {
        let _ = PostMessageW(Some(h), WM_HUD_KEEP, WPARAM(0), LPARAM(0));
    }
    let r = DefSubclassProc(h, msg, wp, lp);
    let event = match msg {
        WM_SETTINGCHANGE | WM_DPICHANGED_ | WM_DISPLAYCHANGE => true,
        WM_POWERBROADCAST => wp.0 == PBT_APMRESUMEAUTOMATIC,
        _ => false,
    };
    if event {
        if let Some(layer) = layer() {
            layer.reapply_all();
        }
    }
    r
}

/// Test seam: attach to a plain Win32 window with `compact = false` and a temp hud.log.
pub fn layer_for_test(hwnd: isize) -> Arc<WinLayer> {
    let log = std::env::temp_dir()
        .join("hud-app-layer-test")
        .join("hud.log");
    WinLayer::attach(hwnd, || (false, None), (RegionKind::Widget, false), log)
}

/// Test seam: like `layer_for_test`, for a widget that starts pinned.
pub fn layer_for_test_pinned(hwnd: isize) -> Arc<WinLayer> {
    let log = std::env::temp_dir()
        .join("hud-app-layer-test")
        .join("hud.log");
    WinLayer::attach(hwnd, || (false, None), (RegionKind::Widget, true), log)
}

/// Test seam: like `layer_for_test`, but the z-order rules treat `foreign` (windows of the test
/// process) as other apps' windows.
pub fn layer_for_test_with_foreign(hwnd: isize, foreign: &[isize]) -> Arc<WinLayer> {
    let log = std::env::temp_dir()
        .join("hud-app-layer-test")
        .join("hud.log");
    WinLayer::attach_with(
        hwnd,
        foreign.to_vec(),
        None,
        Box::new(|| (false, None)),
        (RegionKind::Widget, false),
        log,
    )
}

/// Test seam: like `layer_for_test_with_foreign`, with `shell` standing in for the desktop
/// window that focus falls back to.
pub fn layer_for_test_with_shell(hwnd: isize, foreign: &[isize], shell: isize) -> Arc<WinLayer> {
    let log = std::env::temp_dir()
        .join("hud-app-layer-test")
        .join("hud.log");
    WinLayer::attach_with(
        hwnd,
        foreign.to_vec(),
        Some(shell),
        Box::new(|| (false, None)),
        (RegionKind::Widget, false),
        log,
    )
}
