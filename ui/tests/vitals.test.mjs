import test from "node:test";
import assert from "node:assert/strict";

function setupVitals(t, { calm = false } = {}) {
  const kept = Object.fromEntries(["performance", "matchMedia", "requestAnimationFrame", "setInterval", "clearInterval", "ResizeObserver"].map((k) => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  t.after(() => { for (const [k, d] of Object.entries(kept)) if (d) Object.defineProperty(globalThis, k, d); else delete globalThis[k]; });
  let clock = 0, frames = [];
  const set = (k, value) => Object.defineProperty(globalThis, k, { value, configurable: true, writable: true });
  set("performance", { now: () => clock });
  set("matchMedia", () => ({ matches: calm }));
  set("requestAnimationFrame", (f) => { frames.push(f); return frames.length; });
  set("setInterval", () => 1);
  set("clearInterval", () => {});
  set("ResizeObserver", undefined);

  const makeNode = () => {
    let text = "";
    const writes = [];
    return {
      style: {}, title: "", writes,
      get textContent() { return text; },
      set textContent(v) { text = String(v); writes.push(text); },
    };
  };
  const nodes = { ".cpu-v": makeNode(), ".cpu-b": makeNode(), ".t-c": makeNode(), ".ram-v": makeNode(), ".ram-b": makeNode(), ".ram-g": makeNode(), ".gpu-tile": makeNode(), ".t-g": makeNode(), ".gpu-b": makeNode() };
  const el = {
    innerHTML: "", clientWidth: 400, clientHeight: 200, children: [],
    style: { setProperty() {} }, classList: { toggle() {} },
    querySelector: (s) => nodes[s],
  };
  const ears = {};
  return { el, nodes, ears, frames, setClock: (c) => { clock = c; }, hud: { on: (n, f) => { ears[n] = f; } } };
}

test("num treats non-finite values as 0 and newer animation ends older one", async (t) => {
  const { mount } = await import("../modules/vitals/module.js");
  const ctx = setupVitals(t);
  const ctrl = mount(ctx.el, ctx.hud);
  t.after(() => ctrl.unmount());

  ctx.ears.system({ cpu: NaN, mem_used: 0, mem_total: 0 });
  assert.strictEqual(ctx.nodes[".cpu-v"].textContent, "0");
  assert.strictEqual(ctx.frames.length, 0);

  ctx.ears.system({ cpu: 50, mem_used: 0, mem_total: 0 });
  assert.strictEqual(ctx.frames.length, 1);
  const firstFrame = ctx.frames.shift();

  ctx.setClock(100);
  ctx.ears.system({ cpu: 80, mem_used: 0, mem_total: 0 });
  assert.strictEqual(ctx.frames.length, 1);
  const secondFrame = ctx.frames.shift();

  ctx.setClock(450);
  secondFrame(450);
  assert.strictEqual(ctx.nodes[".cpu-v"].textContent, "65");

  ctx.setClock(700);
  firstFrame(700);
  assert.strictEqual(ctx.frames.length, 1, "older animation must stop");
  assert.strictEqual(ctx.nodes[".cpu-v"].textContent, "65");

  const thirdFrame = ctx.frames.shift();
  ctx.setClock(800);
  thirdFrame(800);
  assert.strictEqual(ctx.nodes[".cpu-v"].textContent, "80");
});
