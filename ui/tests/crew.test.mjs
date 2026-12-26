import test from "node:test";
import assert from "node:assert/strict";
import { createCrew, loopLen, onLoop, loopAt } from "../dashboard/crew.js";

const box = { x: 100, y: 200, w: 300, h: 160, r: 18 };

test("loopLen matches perimeter minus corner squares plus circle", () => {
  const expected = 2 * (300 - 36) + 2 * (160 - 36) + 2 * Math.PI * 18;
  assert.ok(Math.abs(loopLen(box) - expected) < 1e-9);
});

test("onLoop returns outward normals on all four edges and wraps modulo loopLen", () => {
  const len = loopLen(box);
  const top = onLoop(box, 10);
  assert.deepStrictEqual(top, { x: 128, y: 200, nx: 0, ny: -1 });
  assert.deepStrictEqual(onLoop(box, 10 + len), top);

  const right = onLoop(box, loopAt(box, "right", 250));
  assert.ok(Math.abs(right.x - 400) < 1e-9 && Math.abs(right.y - 250) < 1e-9);
  assert.strictEqual(right.nx, 1);

  const bottom = onLoop(box, loopAt(box, "bottom", 250));
  assert.ok(Math.abs(bottom.x - 250) < 1e-9 && Math.abs(bottom.y - 360) < 1e-9);
  assert.strictEqual(bottom.ny, 1);

  const left = onLoop(box, loopAt(box, "left", 250));
  assert.ok(Math.abs(left.x - 100) < 1e-9 && Math.abs(left.y - 250) < 1e-9);
  assert.strictEqual(left.nx, -1);
});

// The real crew on a made-up page with a clock of its own. A caretaker may be in the air towards the tile that goes.
test("the crew goes on after a tile is removed, whatever they were doing", (t) => {
  const kept = Object.fromEntries(["performance", "innerWidth", "innerHeight", "devicePixelRatio", "addEventListener", "requestAnimationFrame", "setTimeout", "clearTimeout", "document"].map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  const random = Math.random;
  t.after(() => { Math.random = random; for (const [k, d] of Object.entries(kept)) if (d) Object.defineProperty(globalThis, k, d); else delete globalThis[k]; });
  let clock = 0, frames = [], timers = [], id = 0, seed = 0;
  Math.random = () => { seed = (seed * 48271) % 2147483647; return seed / 2147483647; };
  const pen = new Proxy({}, { get: (o, k) => o[k] ?? (() => {}), set: (o, k, v) => { o[k] = v; return true; } });
  const set = (k, value) => Object.defineProperty(globalThis, k, { value, configurable: true, writable: true });
  set("performance", { now: () => clock }); set("innerWidth", 1600); set("innerHeight", 900); set("devicePixelRatio", 1); set("addEventListener", () => {});
  set("requestAnimationFrame", (f) => { frames.push(f); return ++id; });
  set("setTimeout", (f, ms) => { timers.push({ f, at: clock + (ms || 0), id: ++id }); return id; });
  set("clearTimeout", (x) => { timers = timers.filter((q) => q.id !== x); });
  set("document", { getElementById: () => ({ getContext: () => pen, addEventListener() {}, style: {} }) });
  const go = (ms) => { for (let left = ms; left > 0; left -= 34) { clock += 34; const due = timers.filter((q) => q.at <= clock); timers = timers.filter((q) => q.at > clock); for (const q of due) q.f(); for (const f of frames.splice(0)) f(clock); } };

  const COLS = [["need", "resume"], ["music", "brain", "todo"], ["vitals", "clock", "usage"]];
  const state = { permissions: [], sessions: [1, 2, 3].map((n) => ({ machine: "A", id: "s" + n, phase: "working", agents: [{ id: "a" + n }] })) };
  for (let i = 0; i < 8; i++) {
    clock = 1000; frames = []; timers = []; seed = 1000 + i;   // the fifth of these runs has one in the air when its tile goes
    const page = { el: {}, calm: false, GAP: 22, PAD: 22, hudLog() {}, settingsWatch: { editing() {} }, py: () => null, paused: false, mode: "dash", flying: false, drag: null, editing: false };
    const place = (cols) => cols.forEach((c, x) => c.forEach((name, y) => { const w = (1600 - 88) / 3, h = (900 - 138 - 22 * (c.length - 1)) / c.length;
      (page.el[name] ??= { classList: { contains: () => true } }).style = { left: 22 + x * (w + 22) + "px", top: 116 + y * (h + 22) + "px", width: w + "px", height: h + "px" }; }));
    place(COLS);
    const crew = createCrew(page), gone = COLS.flat()[i % 8];
    crew.sync(state);
    go(5000 + Math.random() * 10000);
    page.editing = true; go(500);
    delete page.el[gone]; crew.repair(); place(COLS.map((c) => c.filter((name) => name !== gone))); crew.dirty();
    page.editing = false; go(3000);
    assert.ok(frames.length + timers.length > 0, "it still asks for frames");
  }
});

test("arrive with no outer edge room does not throw and ended sessions in coming do not appear", (t) => {
  const kept = Object.fromEntries(["performance", "innerWidth", "innerHeight", "devicePixelRatio", "addEventListener", "requestAnimationFrame", "setTimeout", "clearTimeout", "document"].map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  t.after(() => { for (const [k, d] of Object.entries(kept)) if (d) Object.defineProperty(globalThis, k, d); else delete globalThis[k]; });
  let clock = 0, frames = [], timers = [], id = 0;
  const pen = new Proxy({}, { get: (o, k) => o[k] ?? (() => {}), set: (o, k, v) => { o[k] = v; return true; } });
  const set = (k, value) => Object.defineProperty(globalThis, k, { value, configurable: true, writable: true });
  set("performance", { now: () => clock }); set("innerWidth", 1600); set("innerHeight", 900); set("devicePixelRatio", 1); set("addEventListener", () => {});
  set("requestAnimationFrame", (f) => { frames.push(f); return ++id; });
  set("setTimeout", (f, ms) => { timers.push({ f, at: clock + (ms || 0), id: ++id }); return id; });
  set("clearTimeout", (x) => { timers = timers.filter((q) => q.id !== x); });
  set("document", { getElementById: () => ({ getContext: () => pen, addEventListener() {}, style: {} }) });
  const go = (ms) => { for (let left = ms; left > 0; left -= 34) { clock += 34; const due = timers.filter((q) => q.at <= clock); timers = timers.filter((q) => q.at > clock); for (const q of due) q.f(); for (const f of frames.splice(0)) f(clock); } };

  let onLog = () => {};
  const page = { el: {}, calm: false, GAP: 22, PAD: 22, hudLog: (m) => onLog(m), settingsWatch: { editing() {} }, py: () => null, paused: false, mode: "dash", flying: false, drag: null, editing: false };
  // A tile in the middle of the screen with no outer edges near PAD/innerWidth/innerHeight
  page.el.todo = { classList: { contains: () => true }, style: { left: "300px", top: "300px", width: "200px", height: "200px" } };
  const crew = createCrew(page);
  const st = { permissions: [], sessions: [{ machine: "A", id: "s1", phase: "working", agents: [{ id: "a1" }] }] };
  assert.doesNotThrow(() => { crew.sync(st); go(200); });

  // Now give the tile an outer edge, turn crew off then on, and end the session before its coming timer fires
  page.el.todo.style = { left: "22px", top: "22px", width: "200px", height: "200px" };
  crew.setEnabled(false, true);
  crew.sync(st);
  crew.setEnabled(true, true);
  crew.sync({ permissions: [], sessions: [] });
  go(1000);
  // After the timer fires, no figure should be walking/flying; if it came, it would have a fly/job and not be gone
  // Verify by turning crew off again: hudLog would show out > 0 if one came
  let outLog = "";
  onLog = (m) => { if (m.startsWith("crew off")) outLog = m; };
  crew.setEnabled(false, true);
  assert.match(outLog, /out 0, waiting 0/);
});
