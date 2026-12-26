//! What only the main thread may ask.

fn main() {
    #[cfg(target_os = "macos")]
    macos::all();
}

#[cfg(target_os = "macos")]
mod macos {
    use hud_app::platform::window::just_pressed;
    use hud_app::platform::{hear, switches};
    use hud_core::features::media::{Media, Player};
    use objc2_core_foundation::{kCFRunLoopDefaultMode, CFNotificationCenter, CFRunLoop, CFString};
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    pub fn all() {
        this_macos_has_the_switches_for_the_ways_out();
        the_player_is_heard();
        a_window_that_nobody_pressed_gets_no_keyboard();
    }

    /// A page asks for the keyboard, and an add-on might make it ask: without the user's own press on the window it stays away.
    fn a_window_that_nobody_pressed_gets_no_keyboard() {
        let main = objc2::MainThreadMarker::new().expect("the main thread");
        let area = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0));
        // SAFETY: a plain window made on the main thread; it is never shown, and `Retained` keeps it.
        let w = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(main.alloc(), area, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, true);
            w.setReleasedWhenClosed(false);
            w
        };
        assert!(!just_pressed(&w, main));
    }

    fn this_macos_has_the_switches_for_the_ways_out() {
        let main = objc2::MainThreadMarker::new().expect("the main thread");
        assert_eq!(switches(main).map(|s| s.len()), Some(2), "this macOS lacks a switch for a way out of an add-on's frame, so installed add-ons see less");
    }

    struct Songs(AtomicU64);
    impl Player for Songs {
        fn state(&self) -> Value {
            json!(self.0.fetch_add(1, Ordering::SeqCst))
        }
        fn art(&self) -> Option<(String, Vec<u8>)> {
            None
        }
        fn press(&self, _: &str) -> Value {
            Value::Null
        }
    }

    fn the_player_is_heard() {
        let day = std::time::Duration::from_secs(86400);
        let player = Arc::new(Media::with_timing(Arc::new(Songs(AtomicU64::new(0))), day, day));
        let name = format!("com.claudehud.test.{}", std::process::id());
        hear(player.clone(), &[&name]);
        assert_eq!((player.now(false), player.now(false)), (json!(0), json!(0)));
        let center = CFNotificationCenter::distributed_center().expect("a notification centre");
        // SAFETY: no object and no further information go with it.
        unsafe { center.post_notification(Some(&CFString::from_str(&name)), std::ptr::null(), None, true) };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < until {
            // SAFETY: a constant of the system.
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.1, true);
            if player.now(false) == json!(1) {
                return;
            }
        }
        panic!("the announcement did not arrive");
    }
}
