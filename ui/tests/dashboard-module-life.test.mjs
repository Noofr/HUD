import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { mount as mountMusic } from "../modules/music/module.js";

const todoUrl = new URL("../modules/todo/module.js", import.meta.url);
const todoScript = readFileSync(todoUrl, "utf8").replace(/from "\/([^"]+)"/g, (_, file) => 'from "' + new URL("../" + file, import.meta.url) + '"');
const { mount: mountTimeline } = await import("data:text/javascript," + encodeURIComponent(todoScript));
const settle = () => new Promise((done) => setImmediate(done));

function timers(t) {
  const active = new Map();
  let id = 0, started = 0;
  const start = (f, ms) => { started++; active.set(++id, { f, ms }); return id; };
  const stop = (id) => active.delete(id);
  t.mock.method(globalThis, "setTimeout", start);
  t.mock.method(globalThis, "setInterval", start);
  t.mock.method(globalThis, "clearTimeout", stop);
  t.mock.method(globalThis, "clearInterval", stop);
  return { active, started: () => started };
}

test("Timeline skips paused draws and schedules nothing after unmount", async (t) => {
  const time = timers(t), list = { children: [], innerHTML: "" }, count = {}, seen = {};
  let click, finish, refreshed = 0;
  const el = { querySelector: (sel) => sel === ".n" ? count : list, addEventListener: (_, fn) => { click = fn; } };
  const hud = {
    paused: true, opts: {}, on: (topic, fn) => { seen[topic] = fn; },
    act: () => new Promise((done) => { finish = done; }),
    toast() {}, refresh() { refreshed++; },
  };
  const mod = mountTimeline(el, hud);
  seen.projects({ projects: [{ name: "notes", status: { milestones: [{ due: "2026-01-01", text: "Write" }] } }] });
  mod.opts();
  [...time.active.values()][0].f();
  assert.equal(list.innerHTML, "", "neither the live answer, options nor the clock draw while paused");
  hud.paused = false;
  mod.pause(false);
  assert.match(list.innerHTML, /Write/);
  const clicking = click({ target: { dataset: {}, closest: (sel) => sel === "[data-tl]" ? { dataset: { tl: "notes|0" } } : null } });
  mod.unmount();
  const drawn = list.innerHTML;
  finish({ ok: false });
  await clicking;
  assert.equal(list.innerHTML, drawn);
  assert.equal(refreshed, 0);
  assert.equal(time.active.size, 0);
});

test("Music cancels its animations and timers and ignores a late cover after removal", async (t) => {
  const time = timers(t), seen = {}, nodes = new Map(), art = [], animations = [];
  async function blob() { return new Promise((done) => art.push(done)); }
  const computedStyle = globalThis.getComputedStyle;
  globalThis.getComputedStyle = () => ({ getPropertyValue: () => "50" });
  t.after(() => { globalThis.getComputedStyle = computedStyle; });
  const node = (sel) => {
    const classes = new Set(), runs = [];
    return {
      parentElement: { parentElement: {}, offsetWidth: 100 },
      style: {}, classList: { add: (x) => classes.add(x), contains: (x) => classes.has(x), remove: (x) => classes.delete(x), toggle: (x, on) => on ? classes.add(x) : classes.delete(x) },
      addEventListener() {}, setAttribute() {}, querySelectorAll: () => [],
      querySelector: (s) => { if (!nodes.has(s)) nodes.set(s, node(s)); return nodes.get(s); },
      getAnimations: () => runs.filter((run) => !run.cancelled),
      animate() {
        let end;
        const run = { sel, cancelled: false, finished: new Promise((done) => { end = done; }), cancel() { this.cancelled = true; end(); } };
        animations.push(run); runs.push(run); return run;
      },
    };
  };
  const el = node("music"), hud = {
    tile: node("tile"), blob, calm: false, log() {}, on: (topic, fn) => { seen[topic] = fn; },
    glow: { tint() {}, music() {}, from() {} },
  };
  const mod = mountMusic(el, hud);
  const song = { ok: true, open: true, playing: true, artist: "Artist", machine: "mac" };
  seen.media({ ...song, title: "First" });
  art[0](null);
  await settle();
  assert.ok([...time.active.values()].some(({ ms }) => ms === 900), "the first cover has a retry waiting");
  seen.media({ ...song, title: "Next" });
  assert.deepEqual(animations.map((a) => a.sel), [".plate"]);
  const started = time.started();
  mod.unmount();
  seen.media({ ...song, title: "Late" });
  art[1](null);
  await settle();
  assert.ok(animations[0].cancelled);
  assert.equal(animations.length, 1, "no sleeve animation after the record is removed");
  assert.equal(time.active.size, 0);
  assert.equal(time.started(), started, "the late cover starts no retry");
});
