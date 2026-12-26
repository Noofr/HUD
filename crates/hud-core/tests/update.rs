use hud_core::config::Config;
use hud_core::update::*;
use serde_json::json;

#[test]
fn newer_compares_numeric_dotted_versions() {
    assert!(newer("0.1.41", "v0.1.42"));
    assert!(!newer("0.1.42", "v0.1.42"));
    assert!(newer("0.1.9", "v0.1.10"));
    assert!(newer("0.0.0", "v0.1.1"));
    assert!(!newer("0.1.1", "garbage"));
    assert!(!newer("0.1.43", "v0.1.42"));
    assert!(!newer("garbage", "v0.1.42"));
    assert!(!newer("0.3.0-beta", "v0.4.0"), "a trial build stays what it is");
}

fn idle_activity() -> Activity {
    Activity {
        view: "widget".into(),
        last_touch_ms: 1_000,
        now_ms: 61_000,
        cursor_in_widget: false,
        permission_pending: false,
    }
}

#[test]
fn idle_when_untouched_for_two_seconds() {
    assert!(idle(&idle_activity()));
}

#[test]
fn installs_with_the_dashboard_open_the_cursor_on_the_widget_or_a_card_waiting() {
    assert!(idle(&Activity {
        view: "dashboard".into(),
        ..idle_activity()
    }));
    assert!(idle(&Activity {
        cursor_in_widget: true,
        ..idle_activity()
    }));
    assert!(idle(&Activity {
        permission_pending: true,
        ..idle_activity()
    }));
}

#[test]
fn waits_during_an_open_or_fold_animation() {
    for v in ["opening", "folding"] {
        assert!(
            !idle(&Activity {
                view: v.into(),
                ..idle_activity()
            }),
            "{v}"
        );
    }
}

#[test]
fn waits_when_touched_in_the_last_two_seconds() {
    assert!(!idle(&Activity {
        last_touch_ms: 59_001,
        ..idle_activity()
    }));
    // a timestamp from the future (clock oddity) counts as just touched
    assert!(!idle(&Activity {
        last_touch_ms: 70_000,
        ..idle_activity()
    }));
}

fn cfg_with(update: Option<serde_json::Value>) -> Config {
    let mut c = Config::defaults();
    if let Some(u) = update {
        c.extra.insert("update".into(), u);
    }
    c
}

#[test]
fn token_reads_a_non_empty_update_token() {
    assert_eq!(
        token(&cfg_with(Some(json!({"token": "abc"})))),
        Some("abc".to_string())
    );
    assert_eq!(token(&cfg_with(None)), None);
    assert_eq!(token(&cfg_with(Some(json!({})))), None);
    assert_eq!(token(&cfg_with(Some(json!({"token": ""})))), None);
    assert_eq!(token(&cfg_with(Some(json!({"token": "   "})))), None);
    assert_eq!(token(&cfg_with(Some(json!({"token": 42})))), None);
    assert_eq!(token(&cfg_with(Some(json!("abc")))), None);
}

#[test]
fn schedule_constants() {
    use std::time::Duration;
    assert_eq!(CHECK_FIRST, Duration::from_secs(5));
    assert_eq!(CHECK_EVERY, Duration::from_secs(3600));
    assert_eq!(CHECK_MIN, Duration::from_secs(15));
    assert_eq!(BACKOFF_MAX, Duration::from_secs(21_600));
    assert_eq!(IDLE_POLL, Duration::from_secs(2));
    assert_eq!(AUTH_LOG_EVERY, Duration::from_secs(3600));
    assert_eq!(IDLE_AFTER_MS, 2_000);
}

#[test]
fn settings_default_and_are_validated() {
    use std::time::Duration;
    let secs = Duration::from_secs;
    let s = settings(&cfg_with(None));
    assert_eq!((s.enabled, s.repo, s.every), (true, Ok(None), secs(3600)));
    let s = settings(&cfg_with(Some(json!({"enabled": false, "repo": "me/my.hud", "check_secs": 1}))));
    assert_eq!((s.enabled, s.repo, s.every), (false, Ok(Some(("me".into(), "my.hud".into()))), secs(15)));
    for bad in [json!(1), json!(""), json!("a"), json!("a/b/c"), json!("../b"), json!("a/b?x"), json!("a /b")] {
        assert_eq!(settings(&cfg_with(Some(json!({"repo": bad.clone()})))).repo, Err(()), "{bad}");
    }
}

#[test]
fn failed_checks_double_the_wait_up_to_six_hours() {
    use std::time::Duration;
    let h = |n: u64| Duration::from_secs(n * 3600);
    assert_eq!(next_wait(h(1), h(1), true), h(2));
    assert_eq!(next_wait(h(4), h(1), true), h(6));
    assert_eq!(next_wait(h(6), h(1), false), h(1));
    // a longer configured wait is never shortened by a failure
    assert_eq!(next_wait(h(24), h(24), true), h(24));
}
