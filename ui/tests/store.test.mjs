import test from "node:test";
import assert from "node:assert/strict";
import { createStore } from "../dashboard/store.js";

const manifest = (id) => ({ id, name: id, source: "builtin", kind: "page", url: `/modules/${id}/module.js`, options: [], data: [] });
const MODULES = { modules: ["need", "resume", "todo", "vitals", "usage", "brain", "music"].map(manifest), topics: [{ name: "state", path: "state", every: 1000 }] };
const board = (...types) => ({ v: 4, head: 56, cols: [{ w: 1, mods: types.map((t) => ({ id: t, type: t, h: 1 / types.length })) }] });
const settle = () => new Promise((r) => setTimeout(r, 0));

// A page and a server that hold only what the store touches.
function setup(server, { old = null } = {}) {
  const sent = [], told = [], page = {
    L: null, geo: null, editing: false, layoutSync: true, waitingTiles: [], undoSnap: null, saveTimer: null,
    room: { ungrow: (l) => l, unstrip: (l) => l }, settingsWatch: { editing() {} }, hudLog() {}, toast: (a) => told.push(a), dropToastAction() {}, redraw: () => { page.drawn = (page.drawn || 0) + 1; },
    read: async (path) => server.read ? server.read(path) : (path === "/api/modules" ? MODULES : { ...server.now }),
    api: async (path, body) => { sent.push([path, body]); return server.answer?.(path, body) ?? { ok: true, was: 1, rev: 2 }; },
  };
  const store = createStore(page, { old: () => old, height: () => 900 });
  return { page, store, sent, told, types: () => page.L.cols.flatMap((c) => c.mods.map((m) => m.type)) };
}
async function open(server, opts) {
  const t = setup(server, opts);
  await t.store.load();
  await settle();
  return t;
}

test("startup reports a slow HUD and retries both reads without saving a default", async (test) => {
  test.mock.timers.enable({ apis: ["setTimeout"] });
  let ready = false;
  const reads = [];
  const t = setup({ read(path) {
    reads.push(path);
    if (!ready) return null;
    return path === "/api/modules" ? MODULES : { rev: 1, layout: board("todo", "brain") };
  } });
  let hidden = false;
  t.page.hideToast = () => { hidden = true; };
  const loading = t.store.load();
  for (let i = 0; i < 5; i++) {
    await new Promise((done) => setImmediate(done));
    test.mock.timers.tick(1000);
  }
  assert.match(t.told[0], /Still trying/);
  assert.equal(t.page.L, null);
  assert.ok(reads.filter((p) => p === "/api/layout").length > 1);
  assert.ok(reads.filter((p) => p === "/api/modules").length > 1);
  ready = true;
  await loading;
  assert.deepEqual(t.types(), ["todo", "brain"]);
  assert.deepEqual(t.sent, []);
  assert.equal(hidden, true);
});

test("the saved layout is shown and not sent back", async () => {
  const t = await open({ now: { rev: 1, sync: true, layout: board("todo", "brain"), waiting: [{ type: "music" }] } });
  assert.deepEqual(t.types(), ["todo", "brain"]);
  assert.equal(t.page.waitingTiles.length, 1);
  t.page.save(true);
  await settle();
  assert.deepEqual(t.sent, []);
});

// Were it saved unasked, it would count as this machine's newest change and replace the layout of the machine it is paired with.
test("without a layout the default one is shown, and saved with the user's first change", async () => {
  const t = await open({ now: { rev: 0, sync: true, layout: null } });
  assert.ok(t.types().includes("need"));
  t.page.save(true);
  await settle();
  assert.deepEqual(t.sent, []);
  t.page.L = board("brain", "todo");
  t.page.save(true);
  await settle();
  assert.deepEqual(t.sent.map(([path, body]) => [path, body.base, body.layout.cols.length]), [["/api/layout", 0, 1]]);
});

test("a layout from before layouts were shared stays this machine's own", async () => {
  const old = { head: 56, cols: [{ w: 1, mods: [["todo", 0.5], ["brain", 0.5]] }] };
  const t = await open({ now: { rev: 0, sync: true, layout: null } }, { old });
  assert.deepEqual(t.types(), ["todo", "brain"]);
  assert.equal(t.page.layoutSync, false);
  assert.deepEqual(t.sent[0], ["/api/layout", { sync: false }]);
  assert.equal(t.sent.length, 2);
});

test("a change is sent with the revision it was made on", async () => {
  const t = await open({ now: { rev: 1, sync: true, layout: board("todo", "brain") } });
  t.page.L = board("brain", "todo");
  t.page.save(true);
  await settle();
  t.page.L = board("todo", "music");
  t.page.save(true);
  await settle();
  assert.deepEqual(t.sent.map(([, b]) => b.base), [1, 2]);
});

test("a change that another machine was faster than is given up, with a word about it", async () => {
  const server = { now: { rev: 1, sync: true, layout: board("todo", "brain") }, answer: () => ({ ok: false, error: "changed" }) };
  const t = await open(server);
  server.now = { rev: 5, sync: true, layout: board("vitals", "brain") };
  t.page.L = board("brain", "todo");
  t.page.save(true);
  await settle();
  assert.deepEqual(t.types(), ["vitals", "brain"]);
  assert.equal(t.page.drawn, 1);
  assert.match(t.told[0], /another machine/);
});

test("news of the same layout changes nothing, news of another one is shown and ends undo", async () => {
  const t = await open({ now: { rev: 1, sync: true, layout: board("todo", "brain") } });
  t.page.undoSnap = {};
  t.store.take({ rev: 2, sync: false, layout: board("todo", "brain") });
  assert.equal(t.page.drawn, undefined);
  assert.equal(t.page.layoutSync, false);
  assert.ok(t.page.undoSnap);
  t.store.take({ rev: 3, sync: false, layout: board("todo", "music") });
  assert.equal(t.page.drawn, 1);
  assert.equal(t.page.undoSnap, null);
  assert.deepEqual(t.types(), ["todo", "music"]);
});

test("what a module keeps is sent on its own and stays in the layout", async () => {
  const t = await open({ now: { rev: 1, sync: true, layout: board("todo", "brain") } });
  await t.store.saveData("todo", { a: 1 });
  assert.deepEqual(t.sent, [["/api/layout/data", { id: "todo", data: { a: 1 } }]]);
  assert.deepEqual(t.store.find("todo").data, { a: 1 });
});

test("saveData keeps layout undo and updates the snapshot's copy of that tile", async () => {
  const t = await open({ now: { rev: 1, sync: true, layout: board("todo", "brain") } });
  t.page.undoSnap = structuredClone(t.page.L);
  await t.store.saveData("todo", { a: 2 });
  assert.ok(t.page.undoSnap);
  assert.deepEqual(t.store.find("todo", t.page.undoSnap).data, { a: 2 });
});

test("a refused tile save rejects and cannot leak into the next layout save", async () => {
  const lay = board("todo", "brain");
  lay.cols[0].mods[0].data = { text: "saved" };
  const t = await open({ now: { rev: 1, layout: lay }, answer: (path) =>
    path.endsWith("/data") ? { ok: false, error: "Could not save" } : { ok: true, was: 1, rev: 2 } });
  await assert.rejects(t.store.saveData("todo", { text: "refused" }), /Could not save/);
  assert.deepEqual(t.store.find("todo").data, { text: "saved" });
  t.page.L.head += 1;
  t.page.save(true);
  await settle();
  assert.deepEqual(t.sent.at(-1)[1].layout.cols[0].mods[0].data, { text: "saved" });
});

test("an add-on change saves the queued edit first and reports an edit it replaces", async () => {
  const server = { now: { rev: 1, layout: board("todo", "brain") } };
  const t = await open(server);
  t.page.L.head = 61;
  t.page.save();
  let finish;
  const result = t.store.reload(() => {
    assert.equal(t.sent[0][1].layout.head, 61);
    return new Promise((done) => { finish = done; });
  });
  await settle();
  t.page.L.head = 72;
  t.page.save(true);
  await settle();
  assert.equal(t.sent.length, 1, "the second save is queued behind the change");
  server.now = { rev: 3, layout: { ...board("brain"), head: 61 } };
  assert.equal(t.store.take(server.now), false, "the sync watcher cannot take over midway");
  finish({ ok: true });
  const [, lost] = await result;
  assert.match(lost, /layout changed here or on another machine/);
  assert.deepEqual(t.types(), ["brain"]);
  await settle();
  assert.equal(t.sent.length, 1);
});
