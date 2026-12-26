#![cfg(windows)]
//! The Windows window layer on plain Win32 windows (no WebView). Each test makes its own
//! window on its own thread; without a desktop session (no Progman) a test prints a note and returns.
use hud_app::platform::window::{
    layer_for_test, layer_for_test_pinned, layer_for_test_with_foreign, layer_for_test_with_shell, work_area_css_width,
    WM_HUD_KEEP,
};
use hud_app::window::WindowLayer;
use hud_core::geometry::widget_region;
use hud_core::view::RegionKind;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2Controller, ICoreWebView2EnvironmentOptions,
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
};
use webview2_com::{
    take_pwstr, CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, WebMessageReceivedEventHandler,
};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, wp, lp)
}

/// Z-order is global, so the tests take turns.
static SERIAL: Mutex<()> = Mutex::new(());

/// A plain popup window owned by the calling thread (plus the turn guard), or None (with a
/// note) if there is no desktop.
fn plain_window(test: &str) -> Option<(HWND, MutexGuard<'static, ()>)> {
    window_of(test, w!("HudLayerTest"), proc_)
}

thread_local! {
    /// (app window, seen): set when the probe window was ever not topmost and above that app.
    static WATCH: Cell<(isize, bool)> = const { Cell::new((0, false)) };
}

/// Records every z-order change of the probe window that leaves it above the watched app
/// without being topmost (a moment over an app).
unsafe extern "system" fn probe_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_WINDOWPOSCHANGED {
        let (a, _) = WATCH.get();
        if a != 0 && ex_style(h) & WS_EX_TOPMOST.0 == 0 && !is_above(HWND(a as *mut c_void), h) {
            WATCH.set((a, true));
        }
    }
    DefWindowProcW(h, m, wp, lp)
}

fn window_of(
    test: &str,
    class: PCWSTR,
    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> Option<(HWND, MutexGuard<'static, ()>)> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        if FindWindowW(w!("Progman"), None).is_err() {
            println!("skip {test}: no Progman window (no desktop session)");
            return None;
        }
        let inst = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc); // fails harmlessly when another test registered it first
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("hud layer test"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap();
        Some((h, guard))
    }
}

/// Handle everything queued for this thread's windows (the keeper's posts included).
fn pump() {
    unsafe {
        let mut m = MSG::default();
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

/// Pump for `ms` milliseconds: focus goes back on a timer a moment after activation.
fn pump_for(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        pump();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    pump();
}

/// A visible, normal popup window on the calling thread: the "app" for z-order tests (call
/// after `plain_window`, which holds the turn guard).
fn app_window() -> HWND {
    shown_window(w!("hud layer test app"))
}

/// The same with the class and the title of `plain_window`, by which the layer knows another HUD.
fn second_hud() -> HWND {
    shown_window(w!("hud layer test"))
}

fn shown_window(title: PCWSTR) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("HudLayerTest"),
            title,
            WS_POPUP,
            200,
            200,
            300,
            300,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap();
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        h
    }
}

/// Whether `a` is anywhere above `l` in the z-order.
fn is_above(a: HWND, l: HWND) -> bool {
    let mut cur = unsafe { GetWindow(l, GW_HWNDPREV) };
    let mut guard = 0;
    while let Ok(o) = cur {
        if o == a {
            return true;
        }
        guard += 1;
        if guard > 4096 {
            break;
        }
        cur = unsafe { GetWindow(o, GW_HWNDPREV) };
    }
    false
}

/// Whether `o` may sit between a layer and the desktop without covering anything: hidden
/// windows, and a live HUD's own desktop-layer window (the tests may run where one is at work).
fn harmless_below_layer(o: HWND, class: &str) -> bool {
    if !unsafe { IsWindowVisible(o) }.as_bool() {
        return true;
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetWindowTextW(o, &mut buf) };
    class == "Tauri Window" && ["HUD", "Claude HUD"].contains(&String::from_utf16_lossy(&buf[..n.max(0) as usize]).as_str())
}

/// Walking down from `h`, only windows of this process (other tests' leftovers) and harmless
/// ones (`harmless_below_layer`) come before the desktop window (Progman or a visible WorkerW).
fn directly_above_desktop(h: HWND) -> bool {
    let me = std::process::id();
    let mut cur = unsafe { GetWindow(h, GW_HWNDNEXT) };
    let mut guard = 0;
    while let Ok(o) = cur {
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(o, &mut buf) };
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if class == "Progman" || (class == "WorkerW" && unsafe { IsWindowVisible(o) }.as_bool()) {
            return true;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(o, Some(&mut pid)) };
        if pid != me && !harmless_below_layer(o, &class) {
            println!("above desktop failed: {class} (pid {pid}) between");
            return false;
        }
        guard += 1;
        if guard > 4096 {
            return false;
        }
        cur = unsafe { GetWindow(o, GW_HWNDNEXT) };
    }
    false
}

fn set_z(h: HWND, after: HWND) {
    unsafe {
        SetWindowPos(
            h,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
        .unwrap()
    };
}

fn post_keep(h: HWND) {
    unsafe { PostMessageW(Some(h), WM_HUD_KEEP, WPARAM(0), LPARAM(0)).unwrap() };
    pump();
}

fn raw(h: HWND) -> isize {
    h.0 as isize
}

fn work_area() -> RECT {
    let mut r = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut r as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .unwrap();
    }
    r
}

fn region(h: HWND) -> (i32, RECT) {
    let mut r = RECT::default();
    let kind = unsafe { GetWindowRgnBox(h, &mut r) };
    (kind.0, r)
}

/// Who holds the foreground: whoever is at the computer, or a box that waits for them, can change what a test may do.
fn front_note() -> String {
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        format!("foreground {class} (pid {pid}, ours {})", pid == std::process::id())
    }
}

/// Brings `w` to the front; is it there now? Windows lets a program do that only once the user has clicked in one of its
/// windows. With HUD_TEST_CLICKS (the `[keys]` trial, on a virtual desktop of its own) that click is made here.
fn to_front(w: HWND) -> bool {
    unsafe {
        let _ = SetForegroundWindow(w);
        pump_for(100);
        if GetForegroundWindow() != w && std::env::var_os("HUD_TEST_CLICKS").is_some() {
            let mine = app_window();
            let _gone = Destroy(mine);
            set_z(mine, HWND_TOP);
            let (at, mut was) = (POINT { x: 350, y: 350 }, POINT::default()); // the middle of it
            let free = WindowFromPoint(at) == mine;
            if free && GetCursorPos(&mut was).is_ok() {
                let _ = SetCursorPos(at.x, at.y);
                mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
                pump_for(300);
                let _ = SetCursorPos(was.x, was.y);
            }
            let (clicked, let_in) = (front_note(), SetForegroundWindow(w).as_bool());
            pump_for(100);
            if GetForegroundWindow() != w {
                println!("a click could be made: {free}; after it {clicked}; then asked: {let_in}, {}", front_note());
            }
        }
        GetForegroundWindow() == w
    }
}

/// Failure note for topmost asserts: who holds the foreground, and what a direct
/// `SetWindowPos(HWND_TOPMOST)` on `h` says (only evaluated when an assert fails).
fn topmost_note(h: HWND) -> String {
    unsafe {
        let front = front_note();
        let direct = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
        format!(
            "{front}; direct SetWindowPos(HWND_TOPMOST): {direct:?}, topmost after {}",
            ex_style(h) & WS_EX_TOPMOST.0 != 0
        )
    }
}

fn ex_style(h: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 }
}

fn expected_widget_box(h: HWND) -> RECT {
    let wa = work_area();
    let scale = unsafe { GetDpiForWindow(h) } as f64 / 96.0;
    let r = widget_region(wa.right - wa.left, wa.bottom - wa.top, scale, false, None);
    RECT {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

#[test]
fn attach_sets_styles_and_size() {
    let Some(h) = plain_window("attach_sets_styles_and_size") else {
        return;
    };
    let h = h.0;
    let _layer = layer_for_test(raw(h));
    let ex = ex_style(h);
    assert_ne!(ex & WS_EX_NOACTIVATE.0, 0, "WS_EX_NOACTIVATE");
    assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0, "WS_EX_TOOLWINDOW");
    assert_eq!(ex & WS_EX_APPWINDOW.0, 0, "WS_EX_APPWINDOW must be off");
    let mut wr = RECT::default();
    unsafe { GetWindowRect(h, &mut wr).unwrap() };
    let wa = work_area();
    assert_eq!(
        (wr.left, wr.top, wr.right, wr.bottom),
        (wa.left, wa.top, wa.right, wa.bottom)
    );
    let scale = unsafe { GetDpiForWindow(h) } as f64 / 96.0;
    assert!((work_area_css_width(raw(h)) - (wa.right - wa.left) as f64 / scale).abs() < 0.01);
}

#[test]
fn widget_region_then_full() {
    let Some(h) = plain_window("widget_region_then_full") else {
        return;
    };
    let h = h.0;
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, false);
    let (kind, b) = region(h);
    assert_eq!(kind, 2, "simple rectangle region");
    let e = expected_widget_box(h);
    assert_eq!(
        (b.left, b.top, b.right, b.bottom),
        (e.left, e.top, e.right, e.bottom)
    );
    layer.apply(RegionKind::Full, false);
    assert_eq!(region(h).0, 0, "no region in Full");
}

#[test]
fn settingchange_reapplies_region() {
    let Some(h) = plain_window("settingchange_reapplies_region") else {
        return;
    };
    let h = h.0;
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, false);
    unsafe { SetWindowRgn(h, None, true) };
    assert_eq!(region(h).0, 0);
    unsafe { SendMessageW(h, WM_SETTINGCHANGE, Some(WPARAM(0)), Some(LPARAM(0))) };
    let (kind, b) = region(h);
    assert_eq!(kind, 2, "region restored by WM_SETTINGCHANGE");
    let e = expected_widget_box(h);
    assert_eq!(
        (b.left, b.top, b.right, b.bottom),
        (e.left, e.top, e.right, e.bottom)
    );
}

#[test]
fn reload_keeps_region_and_layer() {
    let Some(h) = plain_window("reload_keeps_region_and_layer") else {
        return;
    };
    let h = h.0;
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, false);
    layer.show();
    let before = region(h);
    layer.apply(RegionKind::Widget, false);
    layer.show();
    assert_ne!(
        unsafe { GetForegroundWindow() },
        h,
        "showing must never activate"
    );
    assert!(unsafe { IsWindowVisible(h) }.as_bool());
    assert!(directly_above_desktop(h), "sunk directly above the desktop");
    let after = region(h);
    assert_eq!(before.0, 2);
    assert_eq!(
        (
            after.0,
            after.1.left,
            after.1.top,
            after.1.right,
            after.1.bottom
        ),
        (
            before.0,
            before.1.left,
            before.1.top,
            before.1.right,
            before.1.bottom
        )
    );
}

#[test]
fn topmost_only_when_asked() {
    let Some(h) = plain_window("topmost_only_when_asked") else {
        return;
    };
    let h = h.0;
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "topmost when asked; {}",
        topmost_note(h)
    );
    layer.apply(RegionKind::Full, false);
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "not topmost otherwise");
}

/// At sign-in the window is made topmost, and nothing gives a HUD that was started that way the right to ask again.
#[test]
fn a_widget_that_starts_pinned_stays_on_top() {
    let Some(h) = plain_window("a_widget_that_starts_pinned_stays_on_top") else {
        return;
    };
    let h = h.0;
    unsafe { SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).unwrap() };
    let layer = layer_for_test_pinned(raw(h));
    assert_ne!(ex_style(h) & WS_EX_TOPMOST.0, 0, "taken over; {}", topmost_note(h));
    layer.show();
    assert_ne!(ex_style(h) & WS_EX_TOPMOST.0, 0, "shown; {}", topmost_note(h));
}

#[test]
fn mouseactivate_returns_noactivate() {
    let Some(h) = plain_window("mouseactivate_returns_noactivate") else {
        return;
    };
    let h = h.0;
    let _layer = layer_for_test(raw(h));
    let r = unsafe { SendMessageW(h, WM_MOUSEACTIVATE, Some(WPARAM(0)), Some(LPARAM(0))) };
    assert_eq!(r.0, 3, "MA_NOACTIVATE");
}

#[test]
fn keep_message_clears_unwanted_topmost() {
    let Some(h) = plain_window("keep_message_clears_unwanted_topmost") else {
        return;
    };
    let h = h.0;
    let layer = layer_for_test(raw(h));
    // Topmost legitimately, then on-top withdrawn in the stored state only (nothing applied).
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "setup: topmost; {}",
        topmost_note(h)
    );
    layer.set_state_for_test(RegionKind::Widget, false);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "the seam must not apply anything"
    );
    post_keep(h);
    assert_eq!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "keep drops topmost the layer did not ask for"
    );
    assert!(
        directly_above_desktop(h),
        "and puts it directly above the desktop"
    );
}

#[test]
fn keep_message_restores_topmost() {
    let Some(h) = plain_window("keep_message_restores_topmost") else {
        return;
    };
    let h = h.0;
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, true);
    set_z(h, HWND_NOTOPMOST);
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0);
    post_keep(h);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "keep restores asked-for topmost in Widget"
    );
    // In Full (the dashboard) topmost is never kept, even if asked.
    layer.apply(RegionKind::Full, true);
    post_keep(h);
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "never topmost in Full");
}

/// A hidden popup owned by `owner`. Windows z-orders an owner together with the windows it
/// owns; the HUD's are the IME helper windows of its own and WebView2's UI threads.
fn owned_window(owner: HWND, ex: WINDOW_EX_STYLE) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        CreateWindowExW(
            ex,
            w!("HudLayerTest"),
            w!("hud layer test owned"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            Some(owner),
            None,
            Some(inst.into()),
            None,
        )
        .unwrap()
    }
}

/// Why the pin once did nothing: a window the HUD owns (WebView2's IME helper) was
/// topmost while the HUD was not. Asked to make the owner topmost, Windows then moves nothing
/// and reports success (seen from a process that is not the foreground one), unless the owner
/// alone is moved.
#[test]
fn pins_while_an_owned_window_is_already_topmost() {
    let Some((h, _g)) = plain_window("pins_while_an_owned_window_is_already_topmost") else {
        return;
    };
    let o = owned_window(h, WS_EX_TOPMOST);
    assert_ne!(
        ex_style(o) & WS_EX_TOPMOST.0,
        0,
        "setup: the owned window is topmost"
    );
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "setup: its owner is not");
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "pinned although an owned window was already topmost; {}",
        topmost_note(h)
    );
}

/// The layer's own z-order moves move only its window, never the windows it owns: their place
/// must never decide whether a pin is applied.
#[test]
fn pin_and_unpin_move_only_the_layer_window() {
    let Some((h, _g)) = plain_window("pin_and_unpin_move_only_the_layer_window") else {
        return;
    };
    let o = owned_window(h, WINDOW_EX_STYLE(0));
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "pinned; {}",
        topmost_note(h)
    );
    assert_eq!(
        ex_style(o) & WS_EX_TOPMOST.0,
        0,
        "the owned window is left alone by the pin"
    );
    set_z(o, HWND_TOPMOST);
    assert_ne!(
        ex_style(o) & WS_EX_TOPMOST.0,
        0,
        "setup: the owned window made topmost on its own"
    );
    layer.apply(RegionKind::Widget, false);
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "unpinned");
    assert_ne!(
        ex_style(o) & WS_EX_TOPMOST.0,
        0,
        "the owned window is left alone by the unpin"
    );
    assert!(directly_above_desktop(h), "directly above the desktop");
}

/// Pin, unpin, pin again: the second pin must be applied like the first (it once
/// was not, and `topmost not applied` was logged every minute).
#[test]
fn pins_again_after_an_unpin() {
    let Some((h, _g)) = plain_window("pins_again_after_an_unpin") else {
        return;
    };
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "first pin; {}",
        topmost_note(h)
    );
    layer.apply(RegionKind::Widget, false);
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "unpinned");
    assert!(directly_above_desktop(h), "directly above the desktop");
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "second pin; {}",
        topmost_note(h)
    );
    // The dashboard (never topmost) and back to the pinned widget.
    layer.apply(RegionKind::Full, false);
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "not topmost in Full");
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "pinned again after the dashboard; {}",
        topmost_note(h)
    );
}

/// A shown layer window L and a foreign "app" window A above it.
fn layer_and_app(
    test: &str,
) -> Option<(
    HWND,
    HWND,
    std::sync::Arc<hud_app::platform::window::WinLayer>,
    MutexGuard<'static, ()>,
)> {
    let (l, guard) = plain_window(test)?;
    Some(layer_and_app_on(l, guard))
}

fn layer_and_app_on(
    l: HWND,
    guard: MutexGuard<'static, ()>,
) -> (
    HWND,
    HWND,
    std::sync::Arc<hud_app::platform::window::WinLayer>,
    MutexGuard<'static, ()>,
) {
    let a = app_window();
    let layer = layer_for_test_with_foreign(raw(l), &[raw(a)]);
    layer.apply(RegionKind::Widget, false);
    layer.show();
    set_z(a, HWND_TOP);
    pump();
    assert!(is_above(a, l), "setup: app above the layer");
    (l, a, layer, guard)
}

#[test]
fn lift_is_refused() {
    let Some((l, a, _layer, _g)) = layer_and_app("lift_is_refused") else {
        return;
    };
    set_z(l, HWND_TOP);
    pump();
    assert!(is_above(a, l), "the layer must not be lifted above the app");
    assert!(
        directly_above_desktop(l),
        "and stays directly above the desktop"
    );
}

/// One in development beside the installed one: both want the same place, and each would put itself below the other.
#[test]
fn two_huds_leave_each_other_alone() {
    let Some((l, _g)) = plain_window("two_huds_leave_each_other_alone") else {
        return;
    };
    let (a, hud) = (app_window(), second_hud());
    let layer = layer_for_test_with_foreign(raw(l), &[raw(a), raw(hud)]);
    layer.apply(RegionKind::Widget, false);
    layer.show();
    set_z(a, HWND_TOP);
    set_z(hud, l);
    assert!(is_above(a, l) && is_above(l, hud), "setup: the app, the layer, the other HUD");
    post_keep(l);
    assert!(is_above(l, hud), "the layer stays where it is");
    set_z(hud, a);
    assert!(is_above(a, hud) && is_above(hud, l), "setup: the app, the other HUD, the layer");
    post_keep(l);
    assert!(is_above(hud, l), "also below the other HUD");
    set_z(l, HWND_TOP);
    pump();
    assert!(is_above(a, l), "and never above the app");
}

/// The user types in one HUD and then in another: afterwards the app has the keyboard again. Each giving it back to the
/// other, neither would rest.
#[test]
fn the_keyboard_never_goes_to_another_hud() {
    const TEST: &str = "the_keyboard_never_goes_to_another_hud";
    let Some((l, a, layer, _g)) = layer_and_app(TEST) else {
        return;
    };
    let _back = ForegroundBack;
    let hud = second_hud();
    layer.other_window(raw(hud));
    let front = || unsafe { GetForegroundWindow() };
    if !to_front(a) || !to_front(hud) {
        println!("skip {TEST}: this session does not let the test process take the foreground; {}", front_note());
        return;
    }
    layer.typing(true);
    pump();
    assert_eq!(front(), l, "setup: the user types here");
    layer.typing(false);
    pump();
    assert_eq!(front(), a, "the app has the keyboard again");
}

/// The setup window belongs to this very program: the HUD still stays below it, as below any app.
#[test]
fn stays_below_the_setup_window() {
    let Some((l, _g)) = plain_window("stays_below_the_setup_window") else {
        return;
    };
    let a = app_window();
    let layer = layer_for_test(raw(l));
    layer.other_window(raw(a));
    layer.apply(RegionKind::Full, false);
    layer.show();
    set_z(a, HWND_TOP);
    pump();
    set_z(l, HWND_TOP);
    pump();
    assert!(is_above(a, l), "the dashboard must not cover the setup window");
    assert!(directly_above_desktop(l));
}

/// A pin that Windows did not apply leaves a desktop-layer window: lifts are refused as for an
/// unpinned widget (so its own placing is never bent by Windows, e.g. to behind a raised
/// desktop), and the layer's own pin request still passes.
#[test]
fn lift_is_refused_while_a_pin_is_not_applied() {
    let Some((l, a, layer, _g)) = layer_and_app("lift_is_refused_while_a_pin_is_not_applied")
    else {
        return;
    };
    // On-top asked in the stored state only: the window is not topmost (nothing was applied).
    layer.set_state_for_test(RegionKind::Widget, true);
    assert_eq!(ex_style(l) & WS_EX_TOPMOST.0, 0, "setup: pin not applied");
    set_z(l, HWND_TOP); // no pump before the asserts: the next keep pins it
    assert!(is_above(a, l), "the layer must not be lifted above the app");
    assert!(
        directly_above_desktop(l),
        "and stays directly above the desktop"
    );
    assert_eq!(ex_style(l) & WS_EX_TOPMOST.0, 0, "and is not topmost");
    post_keep(l);
    assert_ne!(
        ex_style(l) & WS_EX_TOPMOST.0,
        0,
        "the layer's own pin still passes the guard; {}",
        topmost_note(l)
    );
    assert!(is_above(l, a), "and the pinned widget is above the app");
}

#[test]
fn app_can_still_come_on_top() {
    let Some((l, a, _layer, _g)) = layer_and_app("app_can_still_come_on_top") else {
        return;
    };
    set_z(l, HWND_TOP);
    pump();
    set_z(a, HWND_TOP);
    pump();
    assert!(is_above(a, l), "the app comes on top of the layer");
}

#[test]
fn topmost_is_refused_unless_widget_on_top() {
    let Some((h, _g)) = plain_window("topmost_is_refused_unless_widget_on_top") else {
        return;
    };
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Full, true);
    set_z(h, HWND_TOPMOST);
    pump();
    assert_eq!(ex_style(h) & WS_EX_TOPMOST.0, 0, "topmost refused in Full");
    layer.apply(RegionKind::Widget, false);
    set_z(h, HWND_TOPMOST);
    pump();
    assert_eq!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "topmost refused without on-top"
    );
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(h) & WS_EX_TOPMOST.0,
        0,
        "widget with on-top is topmost; {}",
        topmost_note(h)
    );
}

#[test]
fn hide_is_refused_after_show_until_closing() {
    let Some((h, _g)) = plain_window("hide_is_refused_after_show_until_closing") else {
        return;
    };
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, false);
    layer.show();
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    }
    assert!(
        unsafe { IsWindowVisible(h) }.as_bool(),
        "hide refused while shown"
    );
    pump();
    assert!(
        unsafe { IsWindowVisible(h) }.as_bool(),
        "still shown after pumping"
    );
    layer.closing();
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
    }
    assert!(
        !unsafe { IsWindowVisible(h) }.as_bool(),
        "hide allowed while closing"
    );
    pump();
    assert!(
        !unsafe { IsWindowVisible(h) }.as_bool(),
        "keep does not re-show while closing"
    );
}

#[test]
fn minimise_is_refused_after_show() {
    let Some((h, _g)) = plain_window("minimise_is_refused_after_show") else {
        return;
    };
    let layer = layer_for_test(raw(h));
    layer.apply(RegionKind::Widget, false);
    layer.show();
    let r = unsafe {
        SendMessageW(
            h,
            WM_SYSCOMMAND,
            Some(WPARAM(SC_MINIMIZE as usize)),
            Some(LPARAM(0)),
        )
    };
    assert_eq!(r.0, 0);
    assert!(!unsafe { IsIconic(h) }.as_bool(), "SC_MINIMIZE refused");
    unsafe {
        let _ = ShowWindow(h, SW_MINIMIZE);
    }
    pump();
    assert!(
        !unsafe { IsIconic(h) }.as_bool(),
        "restored at once after a minimise"
    );
    assert!(unsafe { IsWindowVisible(h) }.as_bool());
}

/// Destroys a window when dropped (also when an assertion fails), on the thread that made it.
struct Destroy(HWND);

impl Drop for Destroy {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// Show desktop: Explorer raises a WorkerW to the top of the normal band. `HWND_NOTOPMOST` does
/// nothing for a window that is already not topmost, so the layer must go there with `HWND_TOP`.
#[test]
fn follows_a_raised_workerw() {
    let Some((l, _g)) = plain_window("follows_a_raised_workerw") else {
        return;
    };
    let a = app_window();
    // the place above a raised desktop: Windows gives it to nobody while a program with more rights is in front
    if unsafe { SetWindowPos(a, Some(GetForegroundWindow()), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE) }.is_err() {
        println!("skip follows_a_raised_workerw: no window may go directly below the one in front; {}", front_note());
        return;
    }
    let d = unsafe {
        let inst = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: inst.into(),
            lpszClassName: w!("WorkerW"),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("WorkerW"),
            w!("hud layer test fake desktop"),
            WS_POPUP,
            0,
            0,
            50,
            50,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap()
    };
    let _destroy = Destroy(d); // a visible fake WorkerW must never outlive this test
    let layer = layer_for_test_with_foreign(raw(l), &[raw(a), raw(d)]);
    layer.apply(RegionKind::Widget, false);
    layer.show();
    unsafe {
        let _ = ShowWindow(d, SW_SHOWNOACTIVATE);
    }
    // Windows moves these two only as far as the program in front allows, and that can change in between: again, for up
    // to 2 s. Nothing is pumped meanwhile, so the layer does not act yet.
    let staged = (0..40).any(|n| {
        if n > 0 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        set_z(a, HWND_TOP);
        set_z(d, HWND_TOP);
        if !is_above(d, a) {
            set_z(a, d); // with a panel of Windows in front (the notification centre) the top is not given twice
        }
        is_above(d, a) && is_above(a, l)
    });
    assert!(
        staged,
        "setup: fake WorkerW above the app above the layer; WorkerW above app {}, app above layer {}; {}",
        is_above(d, a),
        is_above(a, l),
        front_note()
    );
    post_keep(l);
    assert!(is_above(l, d), "the layer goes above the raised WorkerW; {}", front_note());
    assert_eq!(ex_style(l) & WS_EX_TOPMOST.0, 0, "and is not topmost");
    assert!(
        is_above(d, a),
        "the app stays below the WorkerW (nothing else moved)"
    );
}

/// Win+D restores apps without activating them, in their old place in the z-order: the layer
/// must be back under a restored app before the restore returns (the minimize-end WinEvent
/// places it in the callback), not one posted message later.
#[test]
fn restored_app_is_never_under_the_layer() {
    let Some((l, a, _layer, _g)) = layer_and_app("restored_app_is_never_under_the_layer") else {
        return;
    };
    let _back = ForegroundBack;
    // SW_SHOWMINNOACTIVE, not SW_MINIMIZE: that activates the next window (another process's),
    // and the test process would lose the foreground later tests rely on.
    unsafe {
        let _ = ShowWindow(a, SW_SHOWMINNOACTIVE);
    }
    pump();
    // While minimised, the app's slot in the z-order is below the layer (as after Show desktop).
    set_z(a, l);
    assert!(!is_above(a, l), "setup: minimised app below the layer");
    unsafe {
        let _ = ShowWindow(a, SW_SHOWNOACTIVATE);
    }
    assert!(!unsafe { IsIconic(a) }.as_bool(), "setup: app restored");
    assert!(
        is_above(a, l),
        "restored app above the layer at once (no pump)"
    );
    pump();
    assert!(is_above(a, l), "and still after pumping");
    assert!(directly_above_desktop(l));
}

/// Dropping on-top goes through the bottom of the z-order: never a moment above an app.
#[test]
fn unpin_never_passes_over_apps() {
    let Some((l, g)) = window_of(
        "unpin_never_passes_over_apps",
        w!("HudLayerProbe"),
        probe_proc,
    ) else {
        return;
    };
    let (l, a, layer, _g) = layer_and_app_on(l, g);
    layer.apply(RegionKind::Widget, true);
    assert_ne!(
        ex_style(l) & WS_EX_TOPMOST.0,
        0,
        "setup: topmost; {}",
        topmost_note(l)
    );
    WATCH.set((raw(a), false));
    layer.apply(RegionKind::Widget, false);
    let (_, passed_over) = WATCH.get();
    WATCH.set((0, false));
    assert_eq!(ex_style(l) & WS_EX_TOPMOST.0, 0, "not topmost after unpin");
    assert!(directly_above_desktop(l), "directly above the desktop");
    assert!(is_above(a, l), "the app is above the layer");
    assert!(
        !passed_over,
        "never above the app without topmost on the way down"
    );
}

/// A visible 1x1 window on a thread that lives as long as the test process (made once).
fn process_window() -> HWND {
    static W: OnceLock<isize> = OnceLock::new();
    let raw = *W.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let inst = GetModuleHandleW(None).unwrap();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: inst.into(),
                lpszClassName: w!("HudLayerTest"),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("HudLayerTest"),
                w!("hud layer test foreground holder"),
                WS_POPUP,
                -32000,
                -32000,
                1,
                1,
                None,
                None,
                Some(inst.into()),
                None,
            )
            .unwrap();
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            tx.send(h.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        rx.recv().unwrap()
    });
    HWND(raw as *mut c_void)
}

/// On drop, leaves the foreground with `process_window` (if this process still holds it): the
/// test's own windows die with its thread, and the foreground would then pass to another process.
/// Without the foreground a lift (`HWND_TOP`) only reaches the place directly behind the
/// foreground window, which later z-order tests would trip over. (The layer's pin does not need
/// the foreground: see `set_z` in the layer.)
struct ForegroundBack;

impl Drop for ForegroundBack {
    fn drop(&mut self) {
        unsafe {
            let _ = SetForegroundWindow(process_window());
        }
    }
}

/// Activation (a click that got through, Alt+Tab, Show desktop) hands the foreground straight
/// back to the window that had it.
#[test]
fn activation_returns_focus() {
    let Some((l, a, _layer, _g)) = layer_and_app("activation_returns_focus") else {
        return;
    };
    // The foreground is session-wide: when this test ends (also on failure) it must stay with
    // this process, or later tests lose the foreground they rely on.
    let _back = ForegroundBack;
    if !to_front(a) {
        println!("skip activation_returns_focus: this session does not let the test process take the foreground");
        return;
    }
    unsafe {
        let _ = SetForegroundWindow(l);
    }
    if unsafe { GetForegroundWindow() } != l {
        println!(
            "skip activation_returns_focus: SetForegroundWindow(layer) refused by this session"
        );
        return;
    }
    pump_for(600);
    assert_eq!(
        unsafe { GetForegroundWindow() },
        a,
        "the foreground goes back to the app"
    );
}

/// While the user types in a text box of the HUD its window has the keyboard and is still below the app at every moment.
/// Afterwards, or when the box is out of sight, the app has the keyboard again.
#[test]
fn typing_takes_the_keyboard_and_not_the_place() {
    const TEST: &str = "typing_takes_the_keyboard_and_not_the_place";
    let Some((l, g)) = window_of(TEST, w!("HudLayerProbe"), probe_proc) else {
        return;
    };
    let (l, a, layer, _g) = layer_and_app_on(l, g);
    let _back = ForegroundBack;
    let front = || unsafe { GetForegroundWindow() };
    if !to_front(a) {
        println!("skip {TEST}: this session does not let the test process take the foreground; {}", front_note());
        return;
    }
    WATCH.set((raw(a), false));
    layer.typing(true);
    pump_for(600); // past the moment when an activation is handed back
    assert_eq!(front(), l, "the HUD has the keyboard");
    layer.typing(true); // a second click into the box
    layer.apply(RegionKind::Widget, false); // settings are saved after each change
    pump_for(600);
    assert_eq!(front(), l, "and keeps it");
    assert!(is_above(a, l) && directly_above_desktop(l), "in its place at the bottom");

    layer.typing(false);
    pump();
    assert_eq!(front(), a, "the app has the keyboard again");
    assert!(is_above(a, l) && !WATCH.get().1, "and the HUD was never above it");

    layer.typing(true);
    pump();
    assert_eq!(front(), l, "setup: typing again");
    layer.apply(RegionKind::Full, false);
    pump();
    assert_eq!(front(), a, "the box went out of sight");

    layer.typing(true);
    pump();
    unsafe {
        let _ = SetForegroundWindow(a); // the user goes to the app, and then clicks beside the box
        let _ = SetForegroundWindow(l);
    }
    assert_eq!(front(), l, "setup: activated by a click");
    pump_for(600);
    assert_eq!(front(), a, "handed back as after any click");
    assert!(!WATCH.get().1, "never above the app");
    WATCH.set((0, false));
}

/// A page as the HUD's are: its own `typing.js`, a text box, an add-on with one that loads `sdk.js`, and one that only
/// calls `focus()`. It says what it sees and does.
const PAGE: &str = r#"<!doctype html><meta charset="utf-8">
<style>textarea, iframe { position: absolute; left: 300px; width: 200px; height: 60px; border: 0 }</style>
<textarea id="box" style="top: 0"></textarea>
<iframe id="addon" sandbox="allow-scripts" src="/addon" style="top: 100px"></iframe>
<iframe id="thief" sandbox="allow-scripts" src="/thief" style="top: 200px"></iframe>
<script type="module">
import { watchTyping } from "/typing.js";
const [box, thief] = ["box", "thief"].map((id) => document.getElementById(id)), say = (what) => chrome.webview.postMessage(what);
window.pywebview = { api: { typing: (on) => say(on === undefined ? "still typing" : `typing ${on}`) } };
addEventListener("pointerdown", (e) => say(`press ${e.clientX}`), true);
addEventListener("message", (e) => {
  if (e.data.say) say(e.data.say);
  if (e.source === thief.contentWindow && e.data.type) say(`thief pressed: ${e.userActivation?.isActive}`);
});
chrome.webview.addEventListener("message", (e) => thief.contentWindow.postMessage(e.data, "*"));
box.addEventListener("input", () => say(`box: ${box.value.toLowerCase()}`));
addEventListener("load", () => say("ready"));
watchTyping();
</script>"#;
const ADDON: &str = r#"<!doctype html><meta charset="utf-8"><style>body { margin: 0 } textarea { width: 200px; height: 60px; border: 0 }</style>
<textarea id="pad"></textarea><script src="/sdk.js"></script>
<script>pad.addEventListener("input", () => parent.postMessage({ say: `addon: ${pad.value.toLowerCase()}` }, "*"));</script>"#;
const THIEF: &str = r#"<!doctype html><meta charset="utf-8"><textarea id="trap"></textarea><script>
trap.addEventListener("input", () => parent.postMessage({ say: `thief: ${trap.value}` }, "*"));
addEventListener("message", (e) => {
  if (e.data !== "steal") return;
  trap.focus();
  parent.postMessage({ hud: 1, type: "typing", on: true }, { targetOrigin: "*", includeUserActivation: true });
});
</script>"#;

/// Serves the page on this machine only; returns its address.
fn serve() -> String {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}/", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for c in server.incoming().flatten() {
            std::thread::spawn(move || {
                let head: Vec<_> = BufReader::new(&c).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let path = head.first().and_then(|l| l.split(' ').nth(1)).unwrap_or_default();
                let (kind, body) = match path {
                    "/" => ("text/html", PAGE),
                    "/addon" => ("text/html", ADDON),
                    "/thief" => ("text/html", THIEF),
                    "/typing.js" => ("text/javascript", include_str!("../../../ui/typing.js")),
                    "/sdk.js" => ("text/javascript", include_str!("../../../ui/modules/sdk.js")),
                    _ => ("text/plain", ""),
                };
                let size = body.len();
                let _ = write!(&c, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{body}");
            });
        }
    });
    at
}

thread_local! {
    static WEB: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
}

/// A web view that goes before its window and its folder do, also when the test fails.
struct Web(ICoreWebView2Controller);

impl Drop for Web {
    fn drop(&mut self) {
        WEB.set(None);
        unsafe {
            let mut pid = 0;
            let _ = self.0.CoreWebView2().and_then(|page| page.BrowserProcessId(&mut pid));
            let browser = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
            let _ = self.0.Close();
            if let Ok(browser) = browser {
                let _ = until(|| (WaitForSingleObject(browser, 0) == WAIT_OBJECT_0).then_some(()));
                let _ = CloseHandle(browser);
            }
        }
    }
}

/// As the window library does it: when the window gets the keyboard, it goes on to the web view.
unsafe extern "system" fn web_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_SETFOCUS {
        if let Some(web) = WEB.with_borrow(|w| w.clone()) {
            let _ = web.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    DefWindowProcW(h, m, wp, lp)
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *const c_void, how: u32) -> i32;
}

/// The web view's crate has a `windows` of its own: the same types, which have no name here.
unsafe fn same<A: Copy, B: Copy>(a: A) -> B {
    std::mem::transmute_copy(&a)
}

/// Handles messages until `what` has an answer, for 20 s at most.
fn until<T>(mut what: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        pump();
        if let Some(found) = what() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Loads `url` into a web view that fills `h`; `hear` gets what the page says. `None` where there is no web view.
unsafe fn browse(h: HWND, folder: &std::path::Path, url: &str, hear: impl Fn(String) + 'static) -> Option<ICoreWebView2Controller> {
    CoInitializeEx(std::ptr::null(), 2); // as every window thread
    let options = CoreWebView2EnvironmentOptions::default();
    // Whatever covers the desktop, the page is not put to sleep.
    options.set_additional_browser_arguments("--disable-features=CalculateNativeWinOcclusion".into());
    let (tx, rx) = std::sync::mpsc::channel();
    let made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |_, env| {
        let _ = tx.send(env);
        Ok(())
    }));
    let folder = CoTaskMemPWSTR::from(folder.to_str()?);
    let options = ICoreWebView2EnvironmentOptions::from(options);
    CreateCoreWebView2EnvironmentWithOptions(*CoTaskMemPWSTR::default().as_ref().as_pcwstr(), *folder.as_ref().as_pcwstr(), &options, &made).ok()?;
    let env = until(|| rx.try_recv().ok())??;
    let (tx, rx) = std::sync::mpsc::channel();
    let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |_, web| {
        let _ = tx.send(web);
        Ok(())
    }));
    env.CreateCoreWebView2Controller(same(h), &made).ok()?;
    let web = until(|| rx.try_recv().ok())??;
    let mut r = RECT::default();
    GetClientRect(h, &mut r).ok()?;
    web.SetBounds(same(r)).ok()?;
    let page = web.CoreWebView2().ok()?;
    let heard = WebMessageReceivedEventHandler::create(Box::new(move |_, what| {
        let mut text = CoTaskMemPWSTR::default().take();
        if let Some(what) = what {
            what.TryGetWebMessageAsString(&mut text)?;
            hear(take_pwstr(text));
        }
        Ok(())
    }));
    page.add_WebMessageReceived(&heard, &mut 0).ok()?;
    page.Navigate(*CoTaskMemPWSTR::from(url).as_ref().as_pcwstr()).ok()?;
    Some(web)
}

/// The windows inside `h` with their classes.
fn inside(h: HWND) -> Vec<(HWND, String)> {
    unsafe extern "system" fn add(c: HWND, all: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(c, &mut buf);
        let all = &mut *(all.0 as *mut Vec<(HWND, String)>);
        all.push((c, String::from_utf16_lossy(&buf[..n.max(0) as usize])));
        true.into()
    }
    let mut all = Vec::new();
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(add), LPARAM(&raw mut all as isize));
    }
    all
}

/// The window that gets the keys while `h` is in front, if it is inside `h`.
fn keys_go_into(h: HWND) -> Option<HWND> {
    let mut i = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        GetGUIThreadInfo(GetWindowThreadProcessId(h, None), &mut i).ok()?;
        IsChild(h, i.hwndFocus).as_bool().then_some(i.hwndFocus)
    }
}

fn post(h: HWND, m: u32, wp: usize, lp: isize) {
    unsafe { PostMessageW(Some(h), m, WPARAM(wp), LPARAM(lp)).unwrap() };
}

/// The whole way in the real web view: the user's click into a text box, also one of an add-on, brings the keys of the
/// keyboard there; an add-on's own `focus()` does not. Clicks and keys go to windows of this test only. While somebody is at
/// the computer no test gets the foreground: then it shows that no box looks as if it had the keyboard.
#[test]
fn a_text_box_in_the_web_view_gets_the_keys() {
    const TEST: &str = "a_text_box_in_the_web_view_gets_the_keys";
    let Some((l, _g)) = window_of(TEST, w!("HudLayerWeb"), web_proc) else {
        return;
    };
    let app = process_window(); // on a thread of its own, as another program
    let layer = layer_for_test_with_foreign(raw(l), &[raw(app)]);
    layer.apply(RegionKind::Widget, false);
    layer.show();
    let _back = ForegroundBack;
    let front = || unsafe { GetForegroundWindow() };
    let may = to_front(app);
    if !may {
        println!("skip the keys of {TEST}: this session does not let the test process take the foreground; {}", front_note());
    }
    let becomes = |h: HWND| !may || until(|| (front() == h).then_some(())).is_some();
    let stays = |h: HWND| {
        pump_for(600);
        !may || front() == h
    };
    let folder = tempfile::tempdir().unwrap();
    let said = Rc::new(RefCell::new(Vec::new()));
    let hear = {
        let (said, layer, start) = (said.clone(), layer.clone(), Instant::now());
        move |what: String| {
            println!("  {:5} ms  {what} (focus inside {}, {})", start.elapsed().as_millis(), keys_go_into(l).is_some(), front_note());
            said.borrow_mut().push(what.clone());
            match what.as_str() {
                "typing true" => layer.typing(true),
                "typing false" => layer.typing(false),
                _ => {}
            }
        }
    };
    let Some(web) = (unsafe { browse(l, folder.path(), &serve(), hear) }) else {
        println!("skip {TEST}: no web view here");
        return;
    };
    WEB.set(Some(web.clone()));
    let web = Web(web);
    // What the page has said that begins with `what`; all before it is done with.
    let heard = |what: &str| {
        let mut s = said.borrow_mut();
        let i = s.iter().position(|x| x.starts_with(what))?;
        let found = s.drain(..=i).next_back();
        found
    };
    let next = |what: &str| {
        until(|| heard(what)).unwrap_or_else(|| panic!("the page did not say {what:?}, only {:?}; {}", said.borrow(), front_note()))
    };
    let asked = || said.borrow().iter().any(|s| s == "typing true");
    next("ready");
    let click = |x: f64, y: f64| {
        let page = until(|| inside(l).into_iter().find(|(w, class)| class == "Chrome_RenderWidgetHostHWND" && unsafe { IsWindowVisible(*w) }.as_bool()));
        let page = page.unwrap_or_else(|| panic!("nothing to click in {:?}", inside(l))).0;
        let at = (y as isize) << 16 | x as isize;
        for (m, buttons) in [(WM_MOUSEMOVE, 0), (WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
            post(page, m, buttons, at);
        }
    };
    let key = |vk: usize, scan: isize| {
        let to = until(|| keys_go_into(l)).expect("the keys go into the HUD's window");
        post(to, WM_KEYDOWN, vk, 1 | scan << 16);
        post(to, WM_KEYUP, vk, 0xC000_0001 | scan << 16);
    };

    // beside the boxes; it also tells how many pixels the page has for one of its own. No click counts before the page is drawn.
    let pressed = until(|| {
        click(200.0, 200.0);
        pump_for(200);
        heard("press ")
    });
    let scale = 200.0 / pressed.expect("a click arrives in the page")[6..].parse::<f64>().unwrap();
    assert!(stays(app) && !asked(), "a click beside the boxes leaves the keyboard with the app");

    click(400.0 * scale, 30.0 * scale);
    next("typing true");
    let steal = || unsafe {
        web.0.CoreWebView2().unwrap().PostWebMessageAsString(*CoTaskMemPWSTR::from("steal").as_ref().as_pcwstr()).unwrap();
        assert_eq!(next("thief pressed: "), "thief pressed: false", "the browser knows that nobody clicked there");
        pump_for(300);
    };
    if may {
        assert!(becomes(l), "the click into the box brings the keyboard");
        assert!(stays(l), "for as long as the user types");
        key(0x48, 0x23);
        next("box: h");
        steal();
        key(0x49, 0x17);
        next("box: hi");
        key(0x1B, 0x01);
    }
    next("typing false"); // Escape, or the box did not get the keyboard
    assert!(becomes(app), "Escape gives the keyboard back");

    steal();
    assert!(stays(app) && !asked(), "focus() alone brings nothing: {:?}", said.borrow());

    click(400.0 * scale, 130.0 * scale);
    next("typing true");
    if may {
        assert!(becomes(l), "the click into an add-on's box brings the keyboard");
        key(0x41, 0x1E);
        next("addon: a");
        click(200.0, 200.0);
    }
    next("typing false");
    assert!(becomes(app), "a click beside the box gives it back");
}

/// A minimised previous foreground would get invisible focus: the desktop gets it instead (a
/// window of this process stands in for the desktop, so the test keeps the foreground).
#[test]
fn activation_with_minimised_prev_goes_to_the_desktop() {
    let Some((l, _g)) = plain_window("activation_with_minimised_prev_goes_to_the_desktop") else {
        return;
    };
    let a = app_window();
    let d = app_window();
    let _destroy = Destroy(d);
    let layer = layer_for_test_with_shell(raw(l), &[raw(a), raw(d)], raw(d));
    layer.apply(RegionKind::Widget, false);
    layer.show();
    let _back = ForegroundBack;
    if !to_front(a) {
        println!("skip activation_with_minimised_prev_goes_to_the_desktop: this session does not let the test process take the foreground");
        return;
    }
    unsafe {
        let _ = ShowWindow(a, SW_SHOWMINNOACTIVE);
    }
    pump();
    assert!(unsafe { IsIconic(a) }.as_bool(), "setup: app minimised");
    unsafe {
        let _ = SetForegroundWindow(l);
    }
    if unsafe { GetForegroundWindow() } != l {
        println!("skip activation_with_minimised_prev_goes_to_the_desktop: SetForegroundWindow(layer) refused by this session");
        return;
    }
    pump_for(600);
    let fg = unsafe { GetForegroundWindow() };
    assert_ne!(fg, a, "never to the minimised app");
    assert_eq!(fg, d, "the desktop gets the foreground");
}
