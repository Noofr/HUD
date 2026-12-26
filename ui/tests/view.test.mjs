import test from "node:test";
import assert from "node:assert/strict";
import { createView } from "../dashboard/view.js";

test("morph queues the newest target while another morph is flying and skips if already there", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const prev = { document: globalThis.document, innerWidth: globalThis.innerWidth, innerHeight: globalThis.innerHeight, requestAnimationFrame: globalThis.requestAnimationFrame, dispatchEvent: globalThis.dispatchEvent, CustomEvent: globalThis.CustomEvent };
  t.after(() => Object.assign(globalThis, prev));
  const classes = new Set();
  globalThis.document = { hidden: false, body: { classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c), toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)) } }, addEventListener() {} };
  globalThis.innerWidth = 1200; globalThis.innerHeight = 800;
  globalThis.requestAnimationFrame = () => {};
  globalThis.dispatchEvent = () => {};
  globalThis.CustomEvent = class { constructor(type, init) { this.type = type; this.detail = init?.detail; } };

  let finishFly;
  const page = {
    mode: "dash", flying: false, paused: false, editing: false, calm: false,
    el: { todo: { offsetLeft: 0, offsetTop: 0, offsetWidth: 100, offsetHeight: 100, getAnimations: () => [], animate: () => ({ finished: new Promise((r) => { finishFly = r; }), finish() {} }), querySelector: () => null } },
    py: () => ({ widget_rect: async () => ({ x: 800, y: 0, w: 400, h: 700, gutter: 24 }), show_widget() {}, dashboard_folded() {} }),
    hudLog() {}, readSettings() {},
    tiles: { pause() {}, tick() {} }, logo: { rest() {}, pause() {} },
    backdrop: { paint() {}, fold() {}, glow: { music() {} } },
    data: { want() {} }, topbar: { tick() {} }, crew: { wake() {} },
  };
  const view = createView(page);
  const first = view.morph("widget");
  await new Promise((r) => setImmediate(r));
  assert.equal(page.flying, true);
  view.morph("dash", true);
  finishFly();
  await first;
  assert.equal(page.mode, "dash");
  assert.equal(page.paused, false);
});
