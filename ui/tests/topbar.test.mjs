import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const topbarSrc = readFileSync(new URL("../dashboard/topbar.js", import.meta.url), "utf8");

test("topbar markup keeps controls, labels, aria attributes, and wraps Background label", () => {
  assert.match(topbarSrc, /<div class="dashop" title="Clear ↔ solid"><div class="give"><span>Background<\/span><\/div><input type="range" id="dashOp"/);
  for (const id of ["bgStyle", "crewBtn", "editBtn", "reset", "toWidget"]) {
    assert.ok(topbarSrc.includes(`id="${id}"`), `missing #${id}`);
  }
  assert.ok(topbarSrc.includes('aria-label="Background style"'));
  assert.ok(topbarSrc.includes('aria-label="Edit layout" aria-pressed="false"'));
});

// The bar on a page made of plain objects: `words` stand in for the ones that give way where the bar is too narrow.
async function bar(words, check) {
  const byId = { mods: { append() {} }, headState: { textContent: "", title: "" }, pcs: { innerHTML: "" }, date: {}, clock: {}, crewBtn: {} }, watched = [];
  const kept = { document: globalThis.document, setInterval: globalThis.setInterval, ResizeObserver: globalThis.ResizeObserver };
  let resized;
  globalThis.document = { createElement: () => ({ className: "", style: {}, append() {}, querySelectorAll: () => words }), getElementById: (id) => byId[id] || null };
  globalThis.setInterval = () => 0;
  globalThis.ResizeObserver = class { constructor(then) { resized = then; } observe(x) { watched.push(x); } };
  try {
    const { createTopbar } = await import(`../dashboard/topbar.js?t=${Math.random()}`);
    await check(createTopbar({ el: {}, paused: false }), byId, () => resized(), watched);
  } finally {
    Object.assign(globalThis, kept);
  }
}

test("topbar show and lost set full state title and peer titles with wrapped names", () => bar([], (top, byId) => {
  const sessions = Array.from({ length: 12 }, (_, i) => ({ phase: i < 3 ? "waiting" : "running" }));
  top.show({ sessions, permissions: [], peers: [{ name: "studio-mac", online: true }, { name: "workstation", online: false }] });
  assert.equal(byId.headState.textContent, "12 sessions running · 3 waiting for you");
  assert.equal(byId.headState.title, "12 sessions running · 3 waiting for you");
  assert.ok(byId.pcs.innerHTML.includes('<div class="pc" title="studio-mac"><i></i><div class="give"><span>studio-mac</span></div></div>'));
  assert.ok(byId.pcs.innerHTML.includes('<div class="pc off" title="workstation (not reachable)"><i></i><div class="give"><span>workstation</span></div></div>'));

  top.lost();
  assert.equal(byId.headState.textContent, "The HUD is not answering");
  assert.equal(byId.headState.title, "The HUD is not answering");
}));

test("a word without room gives its room back, and returns when there is room", () => {
  const word = () => {
    const classes = new Set();
    return { clientHeight: 20, scrollHeight: 20, classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c) }, gone: () => classes.has("gone") };
  };
  const [name, date] = [word(), word()], wrapped = 40;   // onto the line that is out of sight
  return bar([name, date], (top, byId, resize) => {
    date.scrollHeight = wrapped;
    resize();
    assert.deepEqual([name.gone(), date.gone()], [false, true]);

    date.scrollHeight = 20;
    resize();
    assert.deepEqual([name.gone(), date.gone()], [false, false]);

    name.scrollHeight = wrapped;   // the state got longer, the bar did not change
    top.show({ sessions: [{ phase: "working" }], permissions: [], peers: [] });
    assert.deepEqual([name.gone(), date.gone()], [true, false]);
  });
});

test("a word gets its room back when the crew's button gets narrower", () => bar([], (top, byId, resize, watched) => {
  assert.ok(watched.includes(byId.crewBtn), '"Show crew" and "Hide crew" differ in width, and the bar does not');
}));

test("the machines are drawn again only when they changed", () => bar([], (top, byId) => {
  const state = { sessions: [], permissions: [], peers: [{ name: "studio-mac", online: true }] };
  top.show(state);
  byId.pcs.innerHTML = "as drawn";
  top.show(state);
  assert.equal(byId.pcs.innerHTML, "as drawn");
  top.show({ ...state, peers: [] });
  assert.ok(!byId.pcs.innerHTML.includes("studio-mac"));
}));
