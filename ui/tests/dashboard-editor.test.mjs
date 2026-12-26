import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { createBridge } from "../module-bridge.js";
import { createEditor } from "../dashboard/editor.js";
import { createPlace } from "../dashboard/place.js";

const settle = () => new Promise((done) => setImmediate(done));

function editorRig(t) {
  const nodes = new Map(), actions = [], said = [], noOp = () => {};
  const document = { activeElement: null, getElementById: (id) => nodes.get(id) };
  const node = (id) => ({
    id, listeners: {}, addEventListener(k, fn) { (this.listeners[k] ??= []).push(fn); },
    getAttribute(name) { return name === "id" ? this.id || null : this.attrs?.[name] ?? null; },
    focus() { document.activeElement = this; }, getAttributeNames() { return Object.keys(this.attrs || {}); },
    setSelectionRange(...selection) { this.selection = selection; },
    querySelector: () => null, querySelectorAll: () => [],
  });
  for (const id of ["grips", "mods", "editCols", "drawer", "optPanel", "dropLine", "dragGhost", "importFile", "editBtn", "reset"]) nodes.set(id, node(id));
  const page = {
    el: {}, editing: true, registry: new Map(), waitingTiles: [], room: { ungrow: (l) => l }, settingsWatch: {},
    L: { v: 4, head: 56, cols: [{ w: 1, mods: [{ id: "notes", type: "notes", h: 0.5, data: { text: "start" } }, { id: "todo", type: "todo", h: 0.5 }] }] },
    store: { find: (id) => page.L.cols.flatMap((c) => c.mods).find((m) => m.id === id) },
    tiles: { sync: noOp }, layout: noOp, save: noOp, toast: (title, _detail, opts) => { said.push(title); actions.push(opts); },
  };
  const previous = { document: globalThis.document, addEventListener: globalThis.addEventListener };
  Object.assign(globalThis, { document, addEventListener: noOp });
  t.after(() => Object.assign(globalThis, previous));
  return { page, editor: createEditor(page), nodes, node, document, actions, said };
}

test("redrawing the drawer restores the same control and its selection", (t) => {
  const { editor, nodes, node, document } = editorRig(t);
  const drawer = nodes.get("drawer");
  let controls = [];
  drawer.contains = (el) => controls.includes(el);
  drawer.querySelectorAll = () => controls;
  for (const [id, attrs] of [["addonFrom", {}], ["", { "data-preset": "focus" }]]) {
    const old = Object.assign(node(id), { attrs, ...(id ? { selectionStart: 3, selectionEnd: 7, selectionDirection: "backward" } : {}) });
    controls = [old];
    old.focus();
    const replacement = Object.assign(node(id), { attrs });
    Object.defineProperty(drawer, "innerHTML", { configurable: true, set() {
      document.activeElement = null;
      controls = [Object.assign(node(""), { attrs: { "data-preset": "ops" } }), replacement];
    } });
    editor.renderDrawer();
    assert.equal(document.activeElement, replacement);
    if (id) assert.deepEqual(replacement.selection, [3, 7, "backward"]);
  }
});

const remove = (nodes, id) => nodes.get("mods").listeners.click[0]({ target: { closest: (sel) => sel === "[data-rm-mod]" ? { dataset: { rmMod: id } } : null } });

test("a tile whose last change cannot be saved stays, and says so", async (t) => {
  const { page, nodes, said } = editorRig(t);
  let saved = false;
  page.tiles.flushData = async () => saved;
  nodes.get("drawer").contains = () => false;
  remove(nodes, "notes");
  await settle();
  assert.ok(page.store.find("notes"));
  assert.match(said[0], /could not be saved/);
  saved = true;   // the bridge gives a refused change up, so the second time it goes
  remove(nodes, "notes");
  await settle();
  assert.equal(page.store.find("notes"), undefined);
});

test("Undo restores the last words typed in Notes before removing it", async (t) => {
  const { page, nodes, actions } = editorRig(t);
  let onInput, accept;
  const bridge = createBridge({
    topics: new Map(), now: () => 0,
    saveData(id, data) { return new Promise((done) => { accept = () => { page.store.find(id).data = data; done(); }; }); },
  });
  bridge.attach({ id: "notes", data: { text: "start" }, post() {} });
  bridge.onMessage("notes", { hud: 1, type: "ready" });
  const pad = { value: "", addEventListener: (_, fn) => { onInput = fn; } };
  const html = readFileSync(new URL("../modules/notes/index.html", import.meta.url), "utf8");
  const script = html.match(/<script>([\s\S]*?)<\/script>/)[1];
  runInNewContext(script, {
    document: { getElementById: (id) => id === "pad" ? pad : { hidden: true } },
    HUD: { store: (data) => bridge.onMessage("notes", { hud: 1, type: "store", data: structuredClone(data) }), ready() {}, onOpts() {}, onError() {} },
    setTimeout() {}, clearTimeout() {},
  });
  page.tiles.flushData = bridge.flush;
  nodes.get("drawer").contains = () => false;
  pad.value = "First words";
  onInput();
  assert.equal(typeof accept, "function", "the first input reaches the bridge immediately");
  accept();
  await settle();
  pad.value = "First words and the last words";
  onInput();
  remove(nodes, "notes");
  assert.ok(page.store.find("notes"), "removal waits for the last save");
  accept();
  await settle();
  assert.equal(page.store.find("notes"), undefined);
  actions[0].onAction();
  assert.equal(page.store.find("notes").data.text, "First words and the last words");
});

test("very low window with 7 tiles keeps place room and drag span >= 1 without NaN or negative shares", (t) => {
  const { page, nodes } = editorRig(t);
  const mods = Array.from({ length: 7 }, (_, i) => ({ id: "m" + i, type: "todo", h: 1 / 7 }));
  page.L = { v: 4, head: 56, cols: [{ w: 1, mods }] };
  page.GAP = 22; page.PAD = 22; page.MIN_W = 190; page.MIN_H = 64;
  page.settingsWatch.editing = () => {};
  page.crew = { dirty() {} };
  page.backdrop = { copyGlow() {} };
  page.room = { strip: () => null, setByHand() {}, ungrow: (l) => l };
  for (const m of mods) page.el[m.id] = { style: {}, classList: { add() {}, remove() {} } };
  page.el.head = { style: {} };

  const prevWin = { innerWidth: globalThis.innerWidth, innerHeight: globalThis.innerHeight };
  const listeners = {};
  globalThis.innerWidth = 800; globalThis.innerHeight = 200;
  globalThis.addEventListener = (ev, fn) => { listeners[ev] = fn; };
  const makeBox = (id) => ({ id, style: {}, dataset: {}, classList: { add() {}, remove() {} }, textContent: "", appendChild() {}, querySelector: () => null, addEventListener() {} });
  const domNodes = new Map([...nodes]);
  for (const id of ["bg", "grips", "editCols"]) domNodes.set(id, makeBox(id));
  domNodes.get("grips").addEventListener = (k, fn) => { (domNodes.get("grips").listeners ??= {})[k] = [fn]; };
  globalThis.document.getElementById = (id) => domNodes.get(id);
  globalThis.document.createElement = () => makeBox("");
  globalThis.document.body = { classList: { add() {}, remove() {}, toggle() {} }, toggleAttribute() {} };
  t.after(() => Object.assign(globalThis, prevWin));

  createEditor(page);
  const place = createPlace(page);
  place();
  for (const m of mods) assert.ok(parseFloat(page.el[m.id].style.height) > 0, "tile height stays positive");

  const gripEl = { classList: { contains: (c) => c === "row", add() {}, remove() {} }, dataset: { c: "0", m: "0" } };
  domNodes.get("grips").listeners.mousedown[0]({ target: { closest: () => gripEl }, preventDefault() {}, clientY: 100 });
  listeners.mousemove({ buttons: 1, clientY: 110 });
  assert.ok(Number.isFinite(mods[0].h) && mods[0].h >= 0);
  assert.ok(Number.isFinite(mods[1].h) && mods[1].h >= 0);
  listeners.mouseup();
});
