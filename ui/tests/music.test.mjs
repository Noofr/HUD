import test from "node:test";
import assert from "node:assert/strict";

const flush = () => new Promise((r) => setImmediate(r));

function setupMusic(t) {
  const kept = Object.fromEntries(["performance", "getComputedStyle", "URL", "setTimeout", "clearTimeout", "setInterval", "clearInterval"].map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  t.after(() => { for (const [k, d] of Object.entries(kept)) if (d) Object.defineProperty(globalThis, k, d); else delete globalThis[k]; });
  let clock = 1000, tid = 0, timers = [];
  const set = (k, value) => Object.defineProperty(globalThis, k, { value, configurable: true, writable: true });
  set("performance", { now: () => clock });
  set("getComputedStyle", () => ({ getPropertyValue: () => "50" }));
  set("URL", { createObjectURL: () => "blob:1", revokeObjectURL() {} });
  set("setTimeout", (f, ms) => { const id = ++tid; timers.push({ id, f, at: clock + (ms || 0) }); return id; });
  set("clearTimeout", (id) => { timers = timers.filter((x) => x.id !== id); });
  set("setInterval", () => 1);
  set("clearInterval", () => {});

  const makeEl = () => {
    const classes = new Set();
    return {
      style: {}, textContent: "", title: "", src: "", naturalWidth: 0, offsetWidth: 100,
      classList: { toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)), contains: (c) => classes.has(c), add: (c) => classes.add(c), remove: (c) => classes.delete(c) },
      setAttribute() {}, addEventListener() {}, getAnimations: () => [], decode: () => Promise.resolve(),
      animate: () => ({ finished: Promise.resolve() }),
    };
  };
  const parts = new Map();
  for (const s of [".m-art", ".m-sleeve", ".m-wash", ".plate", ".deck", ".msrc", ".m-title", ".m-artist", ".m-bar", ".m-pos", ".m-dur"]) parts.set(s, makeEl());
  parts.get(".plate").parentElement = { parentElement: makeEl(), offsetWidth: 100 };
  const el = {
    innerHTML: "",
    querySelector: (s) => parts.get(s),
    querySelectorAll: () => [],
    addEventListener() {},
  };
  const ears = {}, tints = [];
  let nextBlob = null;
  const hud = {
    tile: makeEl(),
    calm: true,
    on: (name, f) => { ears[name] = f; return () => {}; },
    blob: async () => nextBlob,
    log() {},
    glow: { from() {}, tint: (c) => tints.push(c), music() {}, coverChanged() {} },
  };
  return {
    el, parts, ears, tints, hud,
    setBlob: (b) => { nextBlob = b; },
    stepTimers: async (ms) => {
      clock += ms;
      for (const q of timers.filter((x) => x.at <= clock)) {
        timers = timers.filter((x) => x.id !== q.id);
        q.f();
      }
      await flush();
    },
    setClock: (c) => { clock = c; },
  };
}

test("paint resets bar and times for a song without length and never shows negative or NaN", async (t) => {
  const { mount } = await import("../modules/music/module.js");
  const ctx = setupMusic(t);
  const ctrl = mount(ctx.el, ctx.hud);
  t.after(() => ctrl.unmount());

  ctx.ears.media({ ok: true, open: true, title: "A", artist: "B", playing: false, duration: 120, position: 60, age: 0 });
  await flush();
  assert.strictEqual(ctx.parts.get(".m-bar").style.width, "50%");
  assert.strictEqual(ctx.parts.get(".m-pos").textContent, "1:00");
  assert.strictEqual(ctx.parts.get(".m-dur").textContent, "2:00");

  ctx.ears.media({ ok: true, open: true, title: "Stream", artist: "Radio", playing: false, duration: 0, position: 0, age: 0 });
  await flush();
  assert.strictEqual(ctx.parts.get(".m-bar").style.width, "0");
  assert.strictEqual(ctx.parts.get(".m-pos").textContent, "0:00");
  assert.strictEqual(ctx.parts.get(".m-dur").textContent, "0:00");

  ctx.ears.media({ ok: true, open: true, title: "Bad", artist: "X", playing: false, duration: 100, position: -5, age: 0 });
  await flush();
  assert.strictEqual(ctx.parts.get(".m-pos").textContent, "0:00");
  ctx.ears.media({ ok: true, open: true, title: "Bad2", artist: "X", playing: false, duration: 100, position: NaN, age: 0 });
  await flush();
  assert.strictEqual(ctx.parts.get(".m-pos").textContent, "0:00");
});

test("song without a cover fades to STOP once cover retries are exhausted", async (t) => {
  const { mount } = await import("../modules/music/module.js");
  const ctx = setupMusic(t);
  const ctrl = mount(ctx.el, ctx.hud);
  t.after(() => ctrl.unmount());

  ctx.tints.length = 0;
  ctx.setBlob(null);
  ctx.ears.media({ ok: true, open: true, title: "NoCover", artist: "Artist", playing: true, duration: 100, position: 0, age: 0 });
  await flush();
  for (let i = 0; i < 4; i++) await ctx.stepTimers(1000);
  assert.ok(ctx.tints.some((c) => c.g === null), "expected fade to STOP after cover retries exhausted");
});
