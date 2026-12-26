import test from "node:test";
import assert from "node:assert";
import { createShell } from "../shell-core.js";

function setup(opts = {}) {
  const calls = [], log = [], timers = [], rafs = [];
  const mode = { v: opts.mode };
  const invoke = async (name, args) => { calls.push([name, args]); return { ok: name }; };
  const frames = {
    widget: { fade: (on) => log.push(["fade", on]), show: () => log.push(["wshow"]), hide: () => log.push(["whide"]), cover: (on) => log.push(["wcover", on]) },
    dash: { morph: (to) => log.push(["morph", to]), show: () => log.push(["dshow"]), hide: () => log.push(["dhide"]), mode: () => mode.v, cover: (on) => log.push(["dcover", on]) },
  };
  const setTimeoutFn = (fn, ms) => timers.push({ fn, ms });
  const shell = createShell({ invoke, frames, setTimeout: setTimeoutFn, raf: (fn) => rafs.push(fn) });
  // widget page applied its settings: first get_settings resolves, then one animation frame
  const settle = async () => { await shell.call("get_settings"); rafs.shift()(); };
  return { shell, calls, log, timers, mode, settle, rafs };
}
const readies = (calls) => calls.filter((c) => c[0] === "ready").length;

test("open_dashboard_requests_view", async () => {
  const { shell, calls } = setup();
  await shell.call("open_dashboard");
  assert.deepStrictEqual(calls, [["request_view", { to: "dashboard" }]]);
});

test("dashboard_folded_reports_done", async () => {
  const { shell, calls } = setup();
  await shell.call("dashboard_folded");
  assert.deepStrictEqual(calls, [["view_done", undefined]]);
});

test("opening_morphs_and_reports_done_after_800ms", () => {
  const { shell, calls, log, timers } = setup();
  shell.onView("opening");
  assert.deepStrictEqual(log, [["dshow"], ["morph", "dash"], ["fade", false]]);
  assert.strictEqual(calls.length, 0);
  assert.strictEqual(timers[0].ms, 800);
  timers[0].fn();
  assert.deepStrictEqual(calls, [["view_done", undefined]]);
});

test("folding_morphs_to_widget", () => {
  const { shell, log } = setup();
  shell.onView("folding");
  assert.deepStrictEqual(log, [["morph", "widget"]]);
});

test("settled_widget_state", () => {
  const { shell, log } = setup();
  shell.onView("widget");
  assert.deepStrictEqual(log, [["wshow"], ["fade", true], ["dhide"]]);
});

test("settled_dashboard_state", () => {
  const { shell, log } = setup();
  shell.onView("dashboard");
  assert.deepStrictEqual(log, [["dshow"], ["fade", false], ["whide"]]);
});

test("stale_open_timer_does_not_report_done", () => {
  const { shell, calls, timers } = setup();
  shell.onView("opening");
  shell.onView("folding");
  timers[0].fn();
  assert.strictEqual(calls.length, 0);
});

test("startup_dashboard_view_applied_before_ready", async () => {
  const { shell, calls, log, settle } = setup();
  await settle();
  shell.onView("dashboard");
  shell.onFramesLoaded(); shell.onFirstState();
  assert.deepStrictEqual(log, [["dshow"], ["fade", false], ["whide"]]);
  assert.strictEqual(readies(calls), 1);
});

test("show_widget_fades_and_shows", async () => {
  const { shell, log } = setup();
  await shell.call("show_widget");
  assert.deepStrictEqual(log, [["wshow"], ["fade", true]]);
});

test("ready_once_after_frames_and_state", async () => {
  const a = setup();
  await a.settle();
  a.shell.onFramesLoaded();
  assert.strictEqual(readies(a.calls), 0);
  a.shell.onFirstState();
  assert.strictEqual(readies(a.calls), 1);
  const b = setup();
  await b.settle();
  b.shell.onFirstState();
  b.shell.onFramesLoaded();
  assert.strictEqual(readies(b.calls), 1);
});

test("ready_twice_is_harmless", async () => {
  const { shell, calls, settle } = setup();
  await settle();
  shell.onFramesLoaded(); shell.onFirstState();
  shell.onFramesLoaded(); shell.onFirstState();
  assert.strictEqual(readies(calls), 1);
});

test("passthrough_commands", async () => {
  const { shell, calls } = setup();
  await shell.call("get_settings");
  await shell.call("save_settings", [{ a: 1 }]);
  await shell.call("widget_rect");
  await shell.call("quit");
  assert.deepStrictEqual(calls.map((c) => c[0]), ["get_settings", "save_settings", "widget_rect", "quit"]);
  assert.deepStrictEqual(calls[1][1], { changes: { a: 1 } });
});

test("unknown_call_rejects", async () => {
  const { shell, calls } = setup();
  await assert.rejects(shell.call("evil"));
  await assert.rejects(shell.call("hud_log"));
  assert.strictEqual(calls.length, 0);
});

const names = (calls) => calls.map((c) => c[0]);
const fades = (log, on) => log.filter((l) => l[0] === "fade" && l[1] === on).length;

test("page_initiated_fold_end_to_end", async () => {
  const { shell, calls, log } = setup();
  shell.onView("dashboard");
  log.length = 0;
  await shell.call("show_widget");
  assert.deepStrictEqual(calls, [["request_view", { to: "widget" }]]);
  shell.onView("folding");
  await shell.call("dashboard_folded");
  assert.deepStrictEqual(names(calls), ["request_view", "view_done"]);
  shell.onView("widget");
  assert.strictEqual(fades(log, true), 1);
});

test("show_widget_while_folding_does_not_request", async () => {
  const { shell, calls } = setup();
  shell.onView("folding");
  await shell.call("show_widget");
  assert.strictEqual(calls.length, 0);
});

test("widget_fades_in_at_startup_and_after_cap_path", () => {
  const { shell, log } = setup();
  shell.onView("dashboard");
  shell.onView("folding");
  shell.onView("widget");
  assert.strictEqual(fades(log, true), 1);
  shell.onView("opening");
  shell.onView("dashboard");
  shell.onView("folding");
  shell.onView("widget");
  assert.strictEqual(fades(log, true), 2);
});

test("dashboard_settle_with_folded_page_requests_widget", () => {
  const { shell, calls } = setup({ mode: "widget" });
  shell.onView("dashboard");
  assert.deepStrictEqual(calls, [["request_view", { to: "widget" }]]);
  const b = setup({ mode: "dash" });
  b.shell.onView("dashboard");
  assert.strictEqual(b.calls.length, 0);
  const c = setup({});
  c.shell.onView("dashboard");
  assert.strictEqual(c.calls.length, 0);
});

test("opening_retries_morph_once_when_page_did_not_follow", () => {
  const { shell, log, timers, mode } = setup({ mode: "widget" });
  shell.onView("opening");
  const retry = timers.find((t) => t.ms === 900);
  assert.ok(retry);
  log.length = 0;
  retry.fn();
  assert.deepStrictEqual(log, [["morph", "dash"]]);
  const b = setup({ mode: "dash" });
  b.shell.onView("opening");
  b.log.length = 0;
  b.timers.find((t) => t.ms === 900).fn();
  assert.strictEqual(b.log.length, 0);
});

test("no_recovery_request_while_opening_retry_pending", () => {
  const { shell, calls } = setup({ mode: "widget" });
  shell.onView("opening");
  shell.onView("dashboard");
  assert.strictEqual(calls.length, 0);
});

test("ready_waits_for_widget_settings_and_a_frame", async () => {
  const { shell, calls, rafs } = setup();
  shell.onFramesLoaded(); shell.onFirstState();
  assert.strictEqual(readies(calls), 0);
  const p = shell.call("get_settings");
  assert.strictEqual(readies(calls), 0);
  await p;
  assert.strictEqual(readies(calls), 0);
  rafs.shift()();
  assert.strictEqual(readies(calls), 1);
});

test("dashboard_get_settings_does_not_count_for_ready", async () => {
  const { shell, calls, rafs } = setup();
  shell.onFramesLoaded(); shell.onFirstState();
  await shell.call("get_settings", [], "dash");
  assert.strictEqual(rafs.length, 0);
  assert.strictEqual(readies(calls), 0);
});

test("reduced_motion_fold_without_show_widget_still_reaches_rust", async () => {
  const { shell, calls, log } = setup();
  shell.onView("dashboard");
  calls.length = 0; log.length = 0;
  await shell.call("dashboard_folded");   // the page folded instantly: no show_widget first
  assert.deepStrictEqual(calls, [["request_view", { to: "widget" }], ["view_done", undefined]]);
  assert.ok(log.some((l) => l[0] === "wshow"));
  assert.deepStrictEqual(log.filter((l) => l[0] === "fade"), [["fade", true]]);
});

test("no_recovery_while_page_is_still_flying_open", () => {
  const { shell, calls, mode, timers } = setup();
  shell.onView("opening");
  timers.forEach((t) => t.fn());          // 800 ms done + 900 ms retry window both passed
  calls.length = 0;
  mode.v = "flying";                      // the open flight runs late
  shell.onView("dashboard");
  assert.strictEqual(calls.filter((c) => c[0] === "request_view").length, 0);
});

test("stale_retry_timer_does_not_clear_a_later_opening", () => {
  const { shell, calls, mode, timers } = setup();
  shell.onView("opening");
  const firstRetry = timers.find((t) => t.ms === 900);
  shell.onView("widget");
  shell.onView("opening");                // reopened before the first retry fired
  firstRetry.fn();
  mode.v = "widget";
  calls.length = 0;
  shell.onView("dashboard");              // the second opening's retry is still pending
  assert.strictEqual(calls.filter((c) => c[0] === "request_view").length, 0);
});

function dragRig({ pos = { x: 1000, y: 10, w: 424, h: 712 }, page = { w: 1920, h: 1080 }, reply } = {}) {
  const calls = [], log = [];
  const cur = { ...pos };
  const invoke = async (name, args) => { calls.push([name, args]); return reply ? reply(name, args) : { x: args && args.x, y: args && args.y }; };
  const frames = {
    widget: {
      fade: () => {}, show: () => {}, hide: () => {},
      pos: () => ({ ...cur }),
      place: (x, y) => { cur.x = x; cur.y = y; log.push(["place", x, y]); },
      resync: () => log.push(["resync"]),
    },
    dash: { morph: () => {}, show: () => {}, hide: () => {}, mode: () => undefined },
  };
  const shell = createShell({ invoke, frames, setTimeout: () => {}, raf: () => {}, viewport: () => page });
  return { shell, calls, log, cur };
}

test("drag_moves_frame_and_reports", async () => {
  const { shell, calls, log } = dragRig();
  shell.onView("widget");
  assert.strictEqual(await shell.call("drag_widget", ["move", 30, 40, 1], "widget"), true);
  assert.deepStrictEqual(log[0], ["place", 1030, 50]);
  assert.deepStrictEqual(calls, [["move_widget", { x: 1030, y: 50, sx: 1000, sy: 10 }]]);
  // totals are since pointer-down: the start position is kept across moves
  await shell.call("drag_widget", ["move", -30, 5, 1], "widget");
  assert.deepStrictEqual(calls[1], ["move_widget", { x: 970, y: 15, sx: 1000, sy: 10 }]);
  await shell.call("drag_widget", ["end", 30, 40, 1], "widget");
  assert.deepStrictEqual(calls[2], ["move_widget", { x: 1030, y: 50, save: true }]);
  // a new drag starts from where the last one ended
  calls.length = 0;
  await shell.call("drag_widget", ["move", 10, 10, 1], "widget");
  assert.deepStrictEqual(calls, [["move_widget", { x: 1040, y: 60, sx: 1030, sy: 50 }]]);
});

test("drag_snaps_to_rust_reply", async () => {
  const { shell, log } = dragRig({ reply: () => ({ x: 7, y: 8 }) });
  shell.onView("widget");
  await shell.call("drag_widget", ["move", 30, 40, 1], "widget");
  assert.deepStrictEqual(log.at(-1), ["place", 7, 8]);
});

test("drag_is_clamped_to_the_page", async () => {
  const { shell, calls, log } = dragRig({ pos: { x: 1400, y: 300, w: 424, h: 712 } });
  shell.onView("widget");
  await shell.call("drag_widget", ["move", 5000, 5000, 1], "widget");
  assert.deepStrictEqual(log[0], ["place", 1920 - 424, 1080 - 712]);
  assert.deepStrictEqual(calls[0], ["move_widget", { x: 1496, y: 368, sx: 1400, sy: 300 }]);
  await shell.call("drag_widget", ["move", -5000, -5000, 1], "widget");
  assert.deepStrictEqual(calls[1], ["move_widget", { x: 0, y: 0, sx: 1400, sy: 300 }]);
});

test("drag_ignored_unless_widget_view", async () => {
  const { shell, calls, log } = dragRig();
  shell.onView("opening");
  assert.strictEqual(await shell.call("drag_widget", ["move", 30, 40, 1], "widget"), false);
  assert.strictEqual(await shell.call("drag_widget", ["end", 30, 40, 1], "widget"), false);
  assert.strictEqual(calls.length, 0);
  assert.strictEqual(log.length, 0);
});

test("drag_rejects_bad_input_and_dashboard_caller", async () => {
  const { shell, calls } = dragRig();
  shell.onView("widget");
  assert.strictEqual(await shell.call("drag_widget", ["move", NaN, 1, 1], "widget"), false);
  assert.strictEqual(await shell.call("drag_widget", ["fly", 1, 1, 1], "widget"), false);
  assert.strictEqual(await shell.call("drag_widget", ["move", 1, 1, 1], "dash"), false);
  assert.strictEqual(await shell.call("drag_widget", ["end", 1, 1, 1], "widget"), false, "end without a move");
  assert.strictEqual(calls.length, 0);
});

test("drag_state_cleared_when_widget_frame_reloads", async () => {
  const { shell, calls, cur } = dragRig();
  shell.onView("widget");
  await shell.call("drag_widget", ["move", 30, 40, 1], "widget");
  shell.onWidgetLoaded();                 // the page reloaded mid-drag: its "end" never comes
  cur.x = 500; cur.y = 100;
  calls.length = 0;
  assert.strictEqual(await shell.call("drag_widget", ["end", 30, 40, 1], "widget"), false);
  await shell.call("drag_widget", ["move", 10, 10, 1], "widget");
  assert.deepStrictEqual(calls, [["move_widget", { x: 510, y: 110, sx: 500, sy: 100 }]]);
});

test("drag_new_id_starts_from_the_current_frame", async () => {
  const { shell, calls, cur } = dragRig();
  shell.onView("widget");
  await shell.call("drag_widget", ["move", 30, 40, 1], "widget");   // its end never arrives
  calls.length = 0;
  await shell.call("drag_widget", ["move", 10, 10, 2], "widget");
  assert.deepStrictEqual(calls, [["move_widget", { x: 1040, y: 60, sx: 1030, sy: 50 }]]);
  assert.strictEqual(cur.x, 1040);
});

test("drag_requires_an_id", async () => {
  const { shell, calls } = dragRig();
  shell.onView("widget");
  assert.strictEqual(await shell.call("drag_widget", ["move", 1, 1], "widget"), false);
  assert.strictEqual(calls.length, 0);
});

test("drag_resyncs_and_clears_when_rust_refuses", async () => {
  let refuse = true;
  const { shell, calls, log, cur } = dragRig({ reply: (n, a) => refuse ? false : { x: a.x, y: a.y } });
  shell.onView("widget");
  await shell.call("drag_widget", ["move", 30, 40, 1], "widget");
  assert.deepStrictEqual(log.at(-1), ["resync"]);
  refuse = false; cur.x = 200; cur.y = 20; calls.length = 0;
  await shell.call("drag_widget", ["move", 5, 5, 1], "widget");   // same id: the origin was cleared
  assert.deepStrictEqual(calls, [["move_widget", { x: 205, y: 25, sx: 200, sy: 20 }]]);
});

test("covered_forwards_to_both_frames_and_late_loads", () => {
  const { shell, log } = setup();
  shell.onWidgetLoaded();
  shell.onDashLoaded();
  assert.deepStrictEqual(log, []);
  shell.setCovered(true);
  assert.deepStrictEqual(log, [["wcover", true], ["dcover", true]]);
  log.length = 0;
  shell.onWidgetLoaded();
  shell.onDashLoaded();
  assert.deepStrictEqual(log, [["wcover", true], ["dcover", true]]);
  log.length = 0;
  shell.setCovered(false);
  assert.deepStrictEqual(log, [["wcover", false], ["dcover", false]]);
  log.length = 0;
  shell.onWidgetLoaded();
  shell.onDashLoaded();
  assert.deepStrictEqual(log, []);
});

test("a_widget_page_that_loads_behind_the_dashboard_is_told_to_rest", () => {
  for (const state of ["dashboard", "opening", "folding"]) {
    const { shell, log } = setup();
    shell.onView(state);
    log.length = 0;
    shell.onWidgetLoaded();   // the view was known before the page could hear it
    assert.deepStrictEqual(log, [["fade", false]], state);
  }
  const { shell, log } = setup();
  shell.onView("widget");
  log.length = 0;
  shell.onWidgetLoaded();
  assert.deepStrictEqual(log, []);
});

test("typing_reaches_the_app_as_yes_no_or_still", async () => {
  const { shell, calls } = setup();
  await shell.call("typing", [true], "dash");
  await shell.call("typing", [false], "widget");
  await shell.call("typing", [], "widget");
  await shell.call("typing", ["yes"], "widget");
  assert.deepStrictEqual(calls, [true, false, null, null].map((on) => ["typing", { on }]));
});
