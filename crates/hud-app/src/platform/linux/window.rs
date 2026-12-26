//! Linux window layer: one see-through window over the work area of the first screen, below every other window, or above
//! them while the folded widget is pinned.
//!
//! It is an X11 window, under Wayland too (through Xwayland): Wayland itself tells no program where its window lies, and
//! GNOME offers nothing for a window that belongs to the desktop. Beside the folded widget nothing is drawn, and the window
//! takes no clicks. Where no compositor runs, see-through is black, so there the widget is cut out of the window. Under a
//! compositor it is not: picom would lay the shadow of the whole window over the desktop.
//!
//! GTK counts in the same units as the page (CSS px), and every call here runs on the main thread.

use crate::platform::Compact;
use crate::window::WindowLayer;
use gtk::cairo::{Content, Context, RecordingSurface, RectangleInt, Region};
use gtk::glib::translate::{from_glib_full, ToGlibPtr};
use gtk::glib::Propagation;
use gtk::prelude::*;
use gtk::{gdk, glib};
use hud_core::geometry::{union, widget_region, Rect};
use hud_core::view::RegionKind;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// How often the work area is read again: panels and screens come and go.
const LOOK: Duration = Duration::from_secs(2);
/// A text box gets the keyboard only this soon after the user has clicked in the page.
const PRESSED: Duration = Duration::from_secs(1);

thread_local! {
    /// The window that had the keyboard before the user typed here, on the main thread: see `typing`.
    static BEFORE: RefCell<Option<gdk::Window>> = const { RefCell::new(None) };
}

struct Inner {
    region: RegionKind,
    topmost: bool,
    /// The work area, on the whole desktop.
    area: Rect,
    /// What there is of the window; `None` is all.
    part: Option<Rect>,
    /// When the user last pressed or let go a mouse button in the page, and what the X server calls that time.
    pressed: Option<(Instant, u32)>,
}

pub struct LinuxLayer {
    window: tauri::WebviewWindow,
    compact: Compact,
    inner: Mutex<Inner>,
    closing: AtomicBool,
}

/// The part of the window that is there: the widget, also where it was a moment ago while it is dragged; `None` is all.
fn cut(region: RegionKind, area: Rect, compact: bool, pos: Option<[f64; 2]>, prev: Option<[f64; 2]>) -> Option<Rect> {
    let at = |pos| widget_region(area.w, area.h, 1.0, compact, pos);
    match region {
        RegionKind::Full => None,
        RegionKind::Widget => Some(prev.map_or(at(pos), |prev| union(at(pos), at(Some(prev))))),
    }
}

/// Above the others only as the pinned widget.
fn above(region: RegionKind, topmost: bool) -> bool {
    topmost && matches!(region, RegionKind::Widget)
}

/// The part of the screen beside the panels. Where there are none it is one row short: window managers take a window that
/// fills the screen for a full-screen program, and put it above all others once it has the keyboard.
fn beside_panels(work: Rect, screen: Rect) -> Rect {
    if work == screen { Rect { h: work.h - 1, ..work } } else { work }
}

fn work_area() -> Option<Rect> {
    let display = gdk::Display::default()?;
    let screen = display.primary_monitor().or_else(|| display.monitor(0))?;
    let rect = |r: gdk::Rectangle| Rect { x: r.x(), y: r.y(), w: r.width(), h: r.height() };
    Some(beside_panels(rect(screen.workarea()), rect(screen.geometry())))
}

/// The window that has the keyboard, whichever program it belongs to.
fn active() -> Option<gdk::Window> {
    let screen = gdk::Screen::default()?;
    // SAFETY: `screen` outlives the call, and the window that comes back, if there is one, is ours to release.
    unsafe { from_glib_full(gdk::ffi::gdk_screen_get_active_window(screen.to_glib_none().0)) }
}

/// Does a compositor run?
fn blends() -> bool {
    gdk::Screen::default().is_some_and(|s| s.is_composited())
}

/// Of the page in `view` only `part` reaches the window, if there is one. WebKitGTK counts from the wrong end when it may draw
/// only a part of its page. So it always draws the whole page, and what is wanted of it goes to the window.
pub fn draw(view: &impl IsA<gtk::Widget>, part: impl Fn() -> Option<Rect> + 'static) {
    let aside = Cell::new(false);
    view.connect_draw(move |view, cr| {
        if aside.get() {
            return Propagation::Proceed;
        }
        if let Some(r) = part() {
            cr.rectangle(r.x.into(), r.y.into(), r.w.into(), r.h.into());
            cr.clip();
        }
        if cr.clip_rectangle() == Some(gdk::Rectangle::new(0, 0, view.allocated_width(), view.allocated_height())) {
            return Propagation::Proceed;
        }
        aside.set(true);
        let drawn = RecordingSurface::create(Content::ColorAlpha, None).and_then(|page| {
            view.draw(&Context::new(&page)?);
            cr.set_source_surface(&page, 0.0, 0.0)?;
            cr.paint()
        });
        aside.set(false);
        if drawn.is_ok() { Propagation::Stop } else { Propagation::Proceed }
    });
}

impl LinuxLayer {
    pub fn attach(window: tauri::WebviewWindow, compact: Compact, (region, topmost): (RegionKind, bool)) -> anyhow::Result<Arc<LinuxLayer>> {
        let area = work_area().ok_or_else(|| anyhow::anyhow!("there is no screen"))?;
        let layer = Arc::new(LinuxLayer { window, compact, inner: Mutex::new(Inner { region, topmost, area, part: None, pressed: None }), closing: AtomicBool::new(false) });
        if let Some(w) = layer.gtk() {
            w.set_resizable(true); // else GTK keeps it at the size of its content
            w.set_skip_pager_hint(true);
            w.set_focus_on_map(false);
            w.stick();
        }
        let weak: Weak<LinuxLayer> = Arc::downgrade(&layer);
        let (weak2, weak3, weak4) = (weak.clone(), weak.clone(), weak.clone());
        layer.window.with_webview(move |view| {
            draw(&view.inner(), move || weak2.upgrade()?.lock().part);
            let press = move |_: &webkit2gtk::WebView, press: &gdk::EventButton| {
                if let Some(l) = weak4.upgrade() {
                    l.lock().pressed = Some((Instant::now(), press.time()));
                }
                Propagation::Proceed
            };
            view.inner().connect_button_press_event(press.clone());
            view.inner().connect_button_release_event(press); // a click ends with it, however long the button was down
        })?;
        layer.reapply_all();
        // now, not at `ready`: that comes from an animation frame, and a hidden page has none
        layer.show();
        if let Some(screen) = gdk::Screen::default() {
            screen.connect_composited_changed(move |_| if let Some(l) = weak3.upgrade() { l.shape(None) });
        }
        glib::timeout_add_local(LOOK, move || {
            let Some(l) = weak.upgrade().filter(|l| !l.closing.load(Ordering::SeqCst)) else { return glib::ControlFlow::Break };
            let area = l.lock().area;
            if work_area().is_some_and(|a| a != area) {
                l.reapply_all();
            }
            glib::ControlFlow::Continue
        });
        Ok(layer)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `None` once the window is gone.
    fn gtk(&self) -> Option<gtk::ApplicationWindow> {
        self.window.gtk_window().ok()
    }

    fn shape(&self, prev: Option<[f64; 2]>) {
        let (compact, pos) = (self.compact)();
        let part = {
            let mut i = self.lock();
            i.part = cut(i.region, i.area, compact, pos, prev);
            i.part.map(|r| Region::create_rectangle(&RectangleInt::new(r.x, r.y, r.w, r.h)))
        };
        let (clicks, cut) = if blends() { (part.as_ref(), None) } else { (None, part.as_ref()) };
        if let Some(w) = self.gtk() {
            w.shape_combine_region(cut);
            w.input_shape_combine_region(clicks);
            w.queue_draw(); // GTK cuts the window only when it draws it next
        }
    }
}

impl WindowLayer for LinuxLayer {
    fn apply(&self, region: RegionKind, topmost: bool) {
        let was = {
            let mut i = self.lock();
            i.topmost = topmost;
            std::mem::replace(&mut i.region, region)
        };
        if was != region {
            self.typing(false); // the text box is out of sight
        }
        let above = above(region, topmost);
        if above {
            self.shape(None);
        }
        if let Some(w) = self.gtk() {
            if let Some(w) = w.window().filter(|_| above) {
                // the shape first: the whole page must never be above other windows
                // SAFETY: a live window, on GTK's own thread; the call only draws what is due now and not a little later
                unsafe { gdk::ffi::gdk_window_process_updates(w.as_ptr(), 1) };
            }
            w.set_keep_above(above);
            w.set_keep_below(!above);
        }
        if !above {
            self.shape(None);
        }
    }

    /// The window accepts the keyboard only meanwhile: otherwise window managers give it to whatever the user clicks.
    fn typing(&self, on: bool) {
        let Some((w, shown)) = self.gtk().and_then(|w| w.window().map(|shown| (w, shown))) else { return };
        let (had, pressed) = (w.is_active(), self.lock().pressed);
        if !on {
            w.set_accept_focus(false);
            if let Some(before) = BEFORE.take().filter(|_| had) {
                before.focus(gdk::ffi::GDK_CURRENT_TIME as u32);
            }
        } else if let Some((_, time)) = pressed.filter(|(at, _)| at.elapsed() < PRESSED) {
            if !had {
                BEFORE.set(active());
            }
            w.set_accept_focus(true);
            shown.focus(time);
        }
    }

    fn show(&self) {
        if let Some(w) = self.gtk() {
            w.show_all();
        }
    }

    fn reapply_all(&self) {
        let (region, topmost, area) = {
            let mut i = self.lock();
            i.area = work_area().unwrap_or(i.area);
            (i.region, i.topmost, i.area)
        };
        if let Some(w) = self.gtk() {
            w.move_(area.x, area.y);
            w.resize(area.w, area.h);
        }
        self.apply(region, topmost);
    }

    fn reregion(&self, prev: Option<[f64; 2]>) {
        self.shape(prev);
    }

    fn work_width_css(&self) -> f64 {
        f64::from(self.lock().area.w)
    }

    fn work_height_css(&self) -> f64 {
        f64::from(self.lock().area.h)
    }

    // shortcut: `covered` stays "no", so the HUD does not rest behind other windows here; needs their opaque parts
    // (`_NET_WM_OPAQUE_REGION`), upgrade when somebody runs it all day.

    fn closing(&self) {
        self.closing.store(true, Ordering::SeqCst);
    }

    fn cursor_in_widget(&self) -> bool {
        let Some(pointer) = gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.pointer()) else { return false };
        let (_, x, y) = pointer.position();
        let (compact, pos) = (self.compact)();
        let area = self.lock().area;
        let r = widget_region(area.w, area.h, 1.0, compact, pos);
        (r.x..r.x + r.w).contains(&(x - area.x)) && (r.y..r.y + r.h).contains(&(y - area.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0, y: 27, w: 1600, h: 1000 };

    #[test]
    fn the_folded_widget_is_all_there_is_of_the_window() {
        assert_eq!(cut(RegionKind::Full, AREA, false, None, None), None);
        assert_eq!(cut(RegionKind::Widget, AREA, false, None, None), Some(Rect { x: 1600 - 424, y: 0, w: 424, h: 712 }));
        assert_eq!(cut(RegionKind::Widget, AREA, true, Some([0.0, 1.0]), None), Some(Rect { x: 0, y: 850, w: 150, h: 150 }));
    }

    #[test]
    fn a_dragged_widget_is_not_cut_off_where_it_was() {
        assert_eq!(cut(RegionKind::Widget, AREA, true, Some([0.0, 0.0]), Some([1.0, 0.0])), Some(Rect { x: 0, y: 0, w: 1600, h: 150 }));
    }

    #[test]
    fn the_hud_never_fills_the_whole_screen() {
        let screen = Rect { x: 0, y: 0, w: 1600, h: 1000 };
        assert_eq!(beside_panels(screen, screen), Rect { h: 999, ..screen });
        assert_eq!(beside_panels(AREA, screen), AREA);
    }

    #[test]
    fn the_dashboard_is_never_above_other_windows() {
        assert!(above(RegionKind::Widget, true));
        assert!(!above(RegionKind::Widget, false) && !above(RegionKind::Full, true) && !above(RegionKind::Full, false));
    }
}
