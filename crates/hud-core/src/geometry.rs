//! Widget geometry: CSS-pixel sizes and the physical-pixel window region.
use serde_json::{json, Value};

/// Space reserved around the panel for the buddies, in CSS px.
pub const GUTTER: i32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Widget size in CSS px, gutter included.
pub fn widget_css(compact: bool) -> (f64, f64) {
    if compact { (150.0, 150.0) } else { (424.0, 712.0) }
}

/// The saved widget position as fractions of the free span; invalid or missing gives top-right.
pub fn clamp_pos(p: Option<[f64; 2]>) -> [f64; 2] {
    match p {
        Some([fx, fy]) if fx.is_finite() && fy.is_finite() => [fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0)],
        _ => [1.0, 0.0],
    }
}

/// Where the widget sits inside the dashboard page, in page (CSS) px.
pub fn widget_rect_json(work_w_css: f64, work_h_css: f64, compact: bool, pos: Option<[f64; 2]>) -> Value {
    let (w, h) = widget_css(compact);
    let [fx, fy] = clamp_pos(pos);
    let x = fx * (work_w_css - w).max(0.0);
    let y = fy * (work_h_css - h).max(0.0);
    json!({"x": x, "y": y, "w": w as i64, "h": h as i64, "gutter": GUTTER})
}

/// The widget rectangle in physical px: placed by the saved fractions, clamped to the work area.
pub fn widget_region(work_w_px: i32, work_h_px: i32, scale: f64, compact: bool, pos: Option<[f64; 2]>) -> Rect {
    let (cw, ch) = widget_css(compact);
    let w = ((cw * scale).round() as i32).min(work_w_px).max(0);
    let h = ((ch * scale).round() as i32).min(work_h_px).max(0);
    let [fx, fy] = clamp_pos(pos);
    let x = (fx * f64::from((work_w_px - w).max(0))).round() as i32;
    let y = (fy * f64::from((work_h_px - h).max(0))).round() as i32;
    Rect { x, y, w, h }
}

/// The bounding box of two rectangles (the region of a widget mid-drag: where it was and where it is).
pub fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let (r, bottom) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    Rect { x, y, w: r - x, h: bottom - y }
}

/// Is every pixel of `area` under one of `over`?
pub fn is_covered(area: Rect, over: &[Rect]) -> bool {
    let mut left = vec![area];
    for o in over {
        left = left.into_iter().flat_map(|a| without(a, *o)).collect();
    }
    left.iter().all(|a| a.w <= 0 || a.h <= 0)
}

/// What is left of `a` with `b` cut out: the strips above, below, left and right of it.
fn without(a: Rect, b: Rect) -> Vec<Rect> {
    let (x0, x1) = (a.x.max(b.x), (a.x + a.w).min(b.x + b.w));
    let (y0, y1) = (a.y.max(b.y), (a.y + a.h).min(b.y + b.h));
    if x0 >= x1 || y0 >= y1 {
        return vec![a];
    }
    let strips = [
        Rect { h: y0 - a.y, ..a },
        Rect { y: y1, h: a.y + a.h - y1, ..a },
        Rect { x: a.x, y: y0, w: x0 - a.x, h: y1 - y0 },
        Rect { x: x1, y: y0, w: a.x + a.w - x1, h: y1 - y0 },
    ];
    strips.into_iter().filter(|r| r.w > 0 && r.h > 0).collect()
}

/// The inverse of the placement rule, for saving a drag. A zero free span gives that axis's default.
pub fn pos_from_rect(x: f64, y: f64, work_w: f64, work_h: f64, w: f64, h: f64) -> [f64; 2] {
    let axis = |v: f64, span: f64, default: f64| if span > 0.0 { v / span } else { default };
    clamp_pos(Some([axis(x, work_w - w, 1.0), axis(y, work_h - h, 0.0)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn covered_only_when_no_pixel_is_left() {
        let area = r(100, 100, 400, 300);
        assert!(is_covered(area, &[r(0, 0, 1800, 1169)]));
        assert!(is_covered(area, &[area]));
        assert!(!is_covered(area, &[]));
        assert!(!is_covered(area, &[r(101, 100, 399, 300)]), "one column of pixels shows");
        // several windows together, overlapping, none enough alone
        assert!(is_covered(area, &[r(0, 0, 300, 250), r(290, 0, 500, 250), r(0, 240, 900, 900)]));
        assert!(!is_covered(area, &[r(0, 0, 300, 250), r(310, 0, 500, 250), r(0, 240, 900, 900)]), "a gap between two");
        assert!(!is_covered(area, &[r(150, 150, 0, 500), r(0, 0, 1800, -5)]), "empty windows hide nothing");
        assert!(is_covered(r(5, 5, 0, 10), &[]), "nothing to see");
    }
}
