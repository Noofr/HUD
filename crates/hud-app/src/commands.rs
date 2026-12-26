//! Commands the shell page calls. Each is a plain function over `&AppState` plus a thin
//! `#[tauri::command]` wrapper (`tauri_cmds`).
use crate::AppState;
use hud_core::geometry::{clamp_pos, pos_from_rect, widget_css, widget_rect_json};
use hud_core::view::{Target, View};
use serde_json::Value;
use std::sync::atomic::Ordering;

fn ui_json(s: &AppState) -> Value {
    let c = s.core.config.read().unwrap_or_else(|e| e.into_inner());
    serde_json::to_value(&c.ui).unwrap_or(Value::Null)
}

/// Apply the initial region and topmost to the (hidden) window.
pub fn init(s: &AppState) {
    let (region, topmost) = s.current_window();
    s.layer.apply(region, topmost);
}

pub fn get_settings(s: &AppState) -> Value {
    ui_json(s)
}

/// Validate and store the changes; returns the resulting `ui` settings.
pub fn save_settings(s: &AppState, changes: Value) -> Result<Value, String> {
    s.touch();
    // `ui.view` changes only when a transition settles.
    let mut changes = changes;
    if let Some(m) = changes.as_object_mut() {
        m.remove("view");
    }
    let mut machine = s.lock_view();
    let (compact_before, on_top) = {
        let mut c = s.core.config.write().unwrap_or_else(|e| e.into_inner());
        let before = c.ui.compact;
        let mut next = c.clone();
        next.apply_ui_changes(&changes);
        hud_core::settings_sync::stamp_local(&mut next, &c.ui, wall_now());
        next.save(&s.core.paths.config).map_err(|e| e.to_string())?;
        *c = next;
        (before, c.ui.on_top)
    };
    let fx = machine.set_on_top(on_top);
    s.apply_effects(fx);
    let compact_after = s.core.config.read().unwrap_or_else(|e| e.into_inner()).ui.compact;
    if compact_before != compact_after {
        let (region, topmost) = s.current_window();
        s.layer.apply(region, topmost);
    }
    drop(machine);
    Ok(ui_json(s))
}

/// Current Unix time in seconds (the settings-sync stamp clock).
fn wall_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Called every 100 ms: a pin that arrived from the paired machine is applied exactly as a local
/// pin click is (`set_on_top`); nothing else.
pub fn follow_settings(s: &AppState) {
    let mut machine = s.lock_view();
    let on_top = s.core.config.read().unwrap_or_else(|e| e.into_inner()).ui.on_top;
    if machine.on_top() != on_top {
        let fx = machine.set_on_top(on_top);
        s.apply_effects(fx);
    }
}

pub fn widget_rect(s: &AppState) -> Value {
    let (compact, pos) = {
        let c = s.core.config.read().unwrap_or_else(|e| e.into_inner());
        (c.ui.compact, c.ui.widget_pos)
    };
    widget_rect_json(s.layer.work_width_css(), s.layer.work_height_css(), compact, pos)
}

/// The widget page is being dragged: `x`, `y` are its wanted top-left in page (CSS) px. Only in
/// the Widget view (otherwise returns `false`). Stores the position in the live config, clips
/// the window to the drag's start and the new spot and, with `save`, writes the config. Returns the clamped `{x, y}`.
pub fn move_widget(s: &AppState, x: f64, y: f64, save: bool, start: Option<(f64, f64)>) -> Result<Value, String> {
    s.touch();
    let machine = s.lock_view();
    if machine.state() != View::Widget || !x.is_finite() || !y.is_finite() {
        return Ok(Value::Bool(false));
    }
    let (work_w, work_h) = (s.layer.work_width_css(), s.layer.work_height_css());
    let (compact, pos, prev) = {
        let mut c = s.core.config.write().unwrap_or_else(|e| e.into_inner());
        let mut prev = clamp_pos(c.ui.widget_pos);
        let (w, h) = widget_css(c.ui.compact);
        if let Some((sx, sy)) = start.filter(|(a, b)| a.is_finite() && b.is_finite()) {
            prev = pos_from_rect(sx, sy, work_w, work_h, w, h);   // the drag's origin, so a lagging render is never clipped
        }
        c.ui.widget_pos = Some(pos_from_rect(x, y, work_w, work_h, w, h));
        if save {
            c.save(&s.core.paths.config).map_err(|e| e.to_string())?;
        }
        (c.ui.compact, c.ui.widget_pos, prev)
    };
    // mid-drag the clip spans the drag's start and the new spot; the end clips to exactly the widget
    s.layer.reregion(if save { None } else { Some(prev) });
    drop(machine);
    let r = widget_rect_json(work_w, work_h, compact, pos);
    Ok(serde_json::json!({"x": r["x"], "y": r["y"]}))
}

pub fn request_view(s: &AppState, to: &str) -> Result<(), String> {
    s.touch();
    let target = match to {
        "dashboard" => Target::Dashboard,
        "widget" => Target::Widget,
        other => return Err(format!("unknown view: {other}")),
    };
    let mut m = s.lock_view();
    let fx = m.request(target, s.now_ms());
    s.apply_effects(fx);
    Ok(())
}

pub fn view_done(s: &AppState) {
    let mut m = s.lock_view();
    let fx = m.done(s.now_ms());
    s.apply_effects(fx);
}

/// The machine's current state (`widget` / `opening` / `dashboard` / `folding`).
pub fn view_state(s: &AppState) -> &'static str {
    s.view_state().as_str()
}

/// Called every 100 ms: settles a transition that never reported `done`.
pub fn tick(s: &AppState) {
    let mut m = s.lock_view();
    let fx = m.tick(s.now_ms());
    s.apply_effects(fx);
}

/// While the window stays covered the page is told again after this many looks: it may have loaded meanwhile.
pub const REMIND_LOOKS: u32 = 20;

/// One look at whether the user can see the HUD: `Some(on)` is what to tell the page now.
pub fn look_covered(s: &AppState) -> Option<bool> {
    if !s.layer.covered() {
        s.covered_looks.store(0, Ordering::SeqCst);
        return s.resting.swap(false, Ordering::SeqCst).then_some(false);
    }
    // two looks in a row: one can catch a window flying past
    let looks = s.covered_looks.fetch_add(1, Ordering::SeqCst) + 1;
    let tell = looks >= 2 && (looks - 2).is_multiple_of(REMIND_LOOKS);
    if tell {
        s.resting.store(true, Ordering::SeqCst);
    }
    tell.then_some(true)
}

/// The user has clicked into a text box of a page, has left it, or (`None`, every second) still types there. An update waits
/// meanwhile: it would send the rest of what they type to the program in front.
pub fn typing(s: &AppState, on: Option<bool>) {
    s.touch();
    if let Some(on) = on {
        s.layer.typing(on);
    }
}

/// The shell has painted: show the window, once. A page that comes back has no box in use.
pub fn ready(s: &AppState) {
    s.layer.typing(false);
    if !s.shown.swap(true, Ordering::SeqCst) {
        s.layer.show();
    }
}

pub fn hud_log(s: &AppState, line: &str) {
    hud_core::logs::append_capped(&s.core.paths.ui_log, line);
}

/// Cleanup before the process exits (the loops die with the process).
pub fn quit_cleanup(s: &AppState) {
    if !s.core.paths.dev {
        hud_core::server_info::remove_if_ours(&s.core.paths.server_info, &s.core.token);
    }
}

pub mod tauri_cmds {
    use super::*;
    use std::sync::Arc;
    use tauri::State;

    type St<'a> = State<'a, Arc<AppState>>;

    #[tauri::command]
    pub fn get_settings(s: St) -> Value {
        super::get_settings(&s)
    }
    #[tauri::command]
    pub fn save_settings(s: St, changes: Value) -> Result<Value, String> {
        super::save_settings(&s, changes)
    }
    #[tauri::command]
    pub fn widget_rect(s: St) -> Value {
        super::widget_rect(&s)
    }
    #[tauri::command]
    pub fn move_widget(s: St, x: f64, y: f64, save: Option<bool>, sx: Option<f64>, sy: Option<f64>) -> Result<Value, String> {
        super::move_widget(&s, x, y, save.unwrap_or(false), sx.zip(sy))
    }
    #[tauri::command]
    pub fn request_view(s: St, to: String) -> Result<(), String> {
        super::request_view(&s, &to)
    }
    #[tauri::command]
    pub fn view_done(s: St) {
        super::view_done(&s)
    }
    #[tauri::command]
    pub fn view_state(s: St) -> &'static str {
        super::view_state(&s)
    }
    #[tauri::command]
    pub fn typing(s: St, on: Option<bool>) {
        super::typing(&s, on)
    }
    #[tauri::command]
    pub fn ready(s: St) {
        super::ready(&s)
    }
    #[tauri::command]
    pub fn quit(s: St, app: tauri::AppHandle) {
        s.layer.closing();
        app.exit(0);
    }
    #[tauri::command]
    pub fn hud_log(s: St, line: String) {
        super::hud_log(&s, &line)
    }
}
