use hud_core::geometry::*;

fn xy(v: &serde_json::Value) -> (f64, f64) {
    (v["x"].as_f64().unwrap(), v["y"].as_f64().unwrap())
}

#[test]
fn default_is_top_right() {
    assert_eq!(xy(&widget_rect_json(1920.0, 1040.0, false, None)), (1496.0, 0.0));
    assert_eq!(widget_region(2880, 1560, 1.5, false, None), Rect { x: 2880 - 636, y: 0, w: 636, h: 1068 });
}

#[test]
fn fraction_places_and_clamps() {
    let want = (0.5 * (1920.0 - 424.0_f64), 0.5 * (1040.0 - 712.0_f64));
    assert_eq!(xy(&widget_rect_json(1920.0, 1040.0, false, Some([0.5, 0.5]))), want);
    assert_eq!(clamp_pos(Some([2.0, -1.0])), [1.0, 0.0]);
    assert_eq!(clamp_pos(Some([f64::NAN, 0.3])), [1.0, 0.0]);
    assert_eq!(clamp_pos(None), [1.0, 0.0]);
    assert_eq!(xy(&widget_rect_json(1920.0, 1040.0, false, Some([2.0, -1.0]))), (1496.0, 0.0));
}

#[test]
fn smaller_screen_keeps_widget_inside() {
    let r = widget_region(1280, 720, 1.0, false, Some([0.9, 0.9]));
    assert!(r.x >= 0 && r.y >= 0 && r.x + r.w <= 1280 && r.y + r.h <= 720, "{r:?}");
    let j = widget_rect_json(1280.0, 720.0, false, Some([0.9, 0.9]));
    let (x, y) = xy(&j);
    assert!(x + 424.0 <= 1280.0 && y + 712.0 <= 720.0);
    let tiny = widget_region(300, 400, 1.0, false, Some([1.0, 1.0]));
    assert!(tiny.x >= 0 && tiny.x + tiny.w <= 300 && tiny.y + tiny.h <= 400);
}

#[test]
fn compact_keeps_fraction() {
    for compact in [false, true] {
        let (w, h) = widget_css(compact);
        let r = widget_region(1920, 1040, 1.0, compact, Some([0.25, 0.75]));
        assert!(r.x + r.w <= 1920 && r.y + r.h <= 1040);
        assert_eq!(r.x, (0.25 * (1920.0 - w)).round() as i32);
        assert_eq!(r.y, (0.75 * (1040.0 - h)).round() as i32);
    }
}

#[test]
fn pos_round_trip() {
    let (w, h) = widget_css(false);
    for p in [[0.5, 0.5], [0.0, 1.0], [0.25, 0.75], [1.0, 0.0]] {
        let (x, y) = xy(&widget_rect_json(1920.0, 1040.0, false, Some(p)));
        let q = pos_from_rect(x, y, 1920.0, 1040.0, w, h);
        assert!((q[0] - p[0]).abs() < 1e-3 && (q[1] - p[1]).abs() < 1e-3, "{p:?} {q:?}");
    }
    assert_eq!(pos_from_rect(0.0, 0.0, 300.0, 400.0, 424.0, 712.0), [1.0, 0.0]);
}

#[test]
fn css_rect_matches_region_at_any_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
        for pos in [[1.0, 0.0], [0.0, 0.0], [0.5, 0.5], [0.37, 0.81]] {
            for (pw, ph) in [(1917, 1037), (2561, 1399), (3839, 2087)] {
                let (cw, ch) = (pw as f64 / scale, ph as f64 / scale);
                let j = widget_rect_json(cw, ch, false, Some(pos));
                let r = widget_region(pw, ph, scale, false, Some(pos));
                let (x, y) = xy(&j);
                assert!((x * scale - r.x as f64).abs() <= 1.0, "x {scale} {pos:?} {pw}: {x} vs {}", r.x);
                assert!((y * scale - r.y as f64).abs() <= 1.0, "y {scale} {pos:?} {ph}: {y} vs {}", r.y);
            }
        }
    }
    assert_eq!(xy(&widget_rect_json(1917.5, 1037.5, false, None)), (1917.5 - 424.0, 0.0));
}

#[test]
fn union_is_the_bounding_box() {
    use hud_core::geometry::{union, Rect};
    let a = Rect { x: 10, y: 20, w: 100, h: 50 };
    let b = Rect { x: 60, y: 5, w: 100, h: 50 };
    assert_eq!(union(a, b), Rect { x: 10, y: 5, w: 150, h: 65 });
    assert_eq!(union(b, a), union(a, b));
    assert_eq!(union(a, a), a);
}
