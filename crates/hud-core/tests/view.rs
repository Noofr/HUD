mod support;
use hud_core::geometry::{widget_rect_json, widget_region, Rect};
use hud_core::view::{Effect, RegionKind, Target, View, ViewMachine, CAP_MS};
use serde_json::json;

fn pos(v: &[Effect], e: Effect) -> usize {
    v.iter().position(|x| *x == e).unwrap_or_else(|| panic!("{e:?} missing in {v:?}"))
}

#[test]
fn open_then_done() {
    let mut m = ViewMachine::new(Target::Widget);
    let e = m.request(Target::Dashboard, 0);
    assert_eq!(m.state(), View::Opening);
    assert_eq!(e, vec![Effect::Topmost(false), Effect::Region(RegionKind::Full), Effect::Page(View::Opening)]);
    let e = m.done(500);
    assert_eq!(m.state(), View::Dashboard);
    pos(&e, Effect::Page(View::Dashboard));
    pos(&e, Effect::Save(Target::Dashboard));
    pos(&e, Effect::Topmost(false));
}

#[test]
fn fold_closes_region_only_after_done() {
    let mut m = ViewMachine::new(Target::Dashboard);
    let e = m.request(Target::Widget, 0);
    assert_eq!(m.state(), View::Folding);
    pos(&e, Effect::Page(View::Folding));
    assert!(!e.contains(&Effect::Region(RegionKind::Widget)));
    let e = m.done(700);
    assert_eq!(m.state(), View::Widget);
    assert!(pos(&e, Effect::Region(RegionKind::Widget)) < pos(&e, Effect::Page(View::Widget)));
    pos(&e, Effect::Save(Target::Widget));
}

#[test]
fn missing_done_settles_after_cap() {
    let mut m = ViewMachine::new(Target::Widget);
    m.request(Target::Dashboard, 0);
    assert!(m.tick(CAP_MS - 1).is_empty());
    assert_eq!(m.state(), View::Opening);
    let e = m.tick(CAP_MS);
    assert_eq!(m.state(), View::Dashboard);
    pos(&e, Effect::Save(Target::Dashboard));
}

#[test]
fn presses_during_transition_queue_last_wins() {
    let mut m = ViewMachine::new(Target::Widget);
    m.request(Target::Dashboard, 0);
    assert!(m.request(Target::Widget, 10).is_empty());
    assert!(m.request(Target::Dashboard, 20).is_empty());
    let e = m.done(500);
    assert_eq!(m.state(), View::Dashboard);
    assert!(!e.contains(&Effect::Page(View::Folding)));

    let mut m = ViewMachine::new(Target::Widget);
    m.request(Target::Dashboard, 0);
    m.request(Target::Widget, 10);
    let e = m.done(500);
    assert_eq!(m.state(), View::Folding);
    assert!(pos(&e, Effect::Save(Target::Dashboard)) < pos(&e, Effect::Page(View::Folding)));
    pos(&e, Effect::Page(View::Dashboard));
}

#[test]
fn request_to_current_view_is_noop() {
    let mut m = ViewMachine::new(Target::Widget);
    assert!(m.request(Target::Widget, 0).is_empty());
    assert!(m.done(5).is_empty());
    assert!(m.tick(99999).is_empty());
}

#[test]
fn only_settled_views_are_saved() {
    let mut m = ViewMachine::new(Target::Widget);
    let mut all = m.request(Target::Dashboard, 0);
    all.extend(m.done(500));
    all.extend(m.request(Target::Widget, 600));
    all.extend(m.done(1100));
    let saves: Vec<_> = all.iter().filter(|e| matches!(e, Effect::Save(_))).collect();
    assert_eq!(saves, vec![&Effect::Save(Target::Dashboard), &Effect::Save(Target::Widget)]);
}

#[test]
fn on_top_only_in_widget() {
    let mut m = ViewMachine::new(Target::Widget);
    assert_eq!(m.set_on_top(true), vec![Effect::Topmost(true)]);
    m.request(Target::Dashboard, 0);
    assert!(m.done(500).contains(&Effect::Topmost(false)));
    assert!(!m.set_on_top(true).contains(&Effect::Topmost(true)));
    m.request(Target::Widget, 600);
    assert!(m.done(1100).contains(&Effect::Topmost(true)));
}

#[test]
fn region_for_compact_and_scale() {
    assert_eq!(widget_region(3840, 2088, 1.5, false, None), Rect { x: 3840 - 636, y: 0, w: 636, h: 1068 });
    let c = widget_region(3840, 2088, 1.5, true, None);
    assert_eq!((c.w, c.h), (225, 225));
    let s = widget_region(300, 400, 1.0, false, None);
    assert!(s.x >= 0 && s.h <= 400 && s.w <= 300);
}

#[test]
fn widget_rect_json_keeps_its_form() {
    let got = widget_rect_json(2560.0, 1400.0, false, None);
    assert!(support::json_eq(&got, &json!({"x":2136.0,"y":0,"w":424,"h":712,"gutter":24})), "{got}");
    assert_eq!(got["x"], json!(2136.0));
    assert_eq!(got["w"], json!(424));
}

#[test]
fn cap_on_folding_settles_into_widget() {
    let mut m = ViewMachine::new(Target::Dashboard);
    m.request(Target::Widget, 0);
    assert!(m.tick(CAP_MS - 1).is_empty());
    let e = m.tick(CAP_MS);
    assert_eq!(m.state(), View::Widget);
    pos(&e, Effect::Region(RegionKind::Widget));
}

#[test]
fn queued_transition_gets_fresh_cap() {
    let mut m = ViewMachine::new(Target::Widget);
    m.request(Target::Dashboard, 0);
    m.request(Target::Widget, 10);
    m.done(500);
    assert_eq!(m.state(), View::Folding);
    assert!(m.tick(500 + CAP_MS - 1).is_empty());
    assert_eq!(m.state(), View::Folding);
    m.tick(500 + CAP_MS);
    assert_eq!(m.state(), View::Widget);
}

#[test]
fn on_top_during_transitions_applies_at_widget_settle() {
    let mut m = ViewMachine::new(Target::Widget);
    m.request(Target::Dashboard, 0);
    assert!(m.set_on_top(true).is_empty());
    m.done(100);
    m.request(Target::Widget, 200);
    assert!(m.set_on_top(true).is_empty());
    assert!(m.done(300).contains(&Effect::Topmost(true)));
    m.request(Target::Dashboard, 400);
    m.done(500);
    m.request(Target::Widget, 600);
    assert!(m.set_on_top(false).is_empty());
    assert!(m.done(700).contains(&Effect::Topmost(false)));
}

#[test]
fn fold_then_queued_dashboard_sequence() {
    let mut m = ViewMachine::new(Target::Dashboard);
    m.set_on_top(true);
    m.request(Target::Widget, 0);
    m.request(Target::Dashboard, 10);
    let e = m.done(500);
    assert_eq!(e, vec![
        Effect::Region(RegionKind::Widget), Effect::Page(View::Widget), Effect::Save(Target::Widget),
        Effect::Topmost(true), Effect::Topmost(false), Effect::Region(RegionKind::Full), Effect::Page(View::Opening),
    ]);
}
