import test from "node:test";
import assert from "node:assert/strict";
import { createTiles } from "../dashboard/tiles.js";

test("FRAME_PAGE accepts uppercase and extra dots in entry names, and rejects .., external URLs, and queries", (t) => {
  const prev = { document: globalThis.document, addEventListener: globalThis.addEventListener, getComputedStyle: globalThis.getComputedStyle };
  t.after(() => Object.assign(globalThis, prev));
  const modsBox = { append() {} };
  const makeNode = () => ({
    className: "", style: {}, dataset: {}, children: [],
    append(...xs) { this.children.push(...xs); },
    setAttribute(k, v) { this[k] = v; },
    addEventListener() {},
    querySelector: () => ({ disabled: false }),
    remove() {},
  });
  globalThis.document = {
    documentElement: {}, body: {},
    getElementById: (id) => (id === "mods" ? modsBox : null),
    createElement: (tag) => ({ ...makeNode(), tag }),
  };
  globalThis.addEventListener = () => {};
  globalThis.getComputedStyle = () => ({ getPropertyValue: () => "", fontFamily: "sans" });

  const make = (url) => {
    const page = {
      el: {}, registry: new Map([["a", { id: "a", name: "A", kind: "frame", url, options: [], data: [] }]]),
      topics: new Map(), closed: false, L: { cols: [{ w: 1, mods: [{ id: "a", type: "a", h: 1 }] }] },
      data: { hub: {}, want() {}, latest() {}, forModule() {} },
      backdrop: { glow() {} },
      crew: { repair() {} }, hudLog() {}, toast() {},
    };
    const tiles = createTiles(page);
    tiles.sync();
    return page.el.a.children.find((c) => c.className === "in")?.children.some((c) => c.tag === "iframe");
  };

  assert.equal(make("/modules/my-addon/App.v2.html"), true);
  assert.equal(make("/modules/custom/my_addon/Index.html"), true);
  assert.equal(make("/modules/my-addon/.hidden.html"), false);
  assert.equal(make("/modules/my-addon/a..b.html"), false);
  assert.equal(make("https://evil.com/modules/a/b.html"), false);
  assert.equal(make("/modules/my-addon/index.html?x=1"), false);
});
