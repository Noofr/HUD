import test from "node:test";
import assert from "node:assert/strict";
import { createAddons, installTitle, installWarning, renderInstallDialog } from "../dashboard/addons.js";
import { createStore } from "../dashboard/store.js";

const settle = () => new Promise((r) => setTimeout(r, 0));

function makeDom() {
  const listeners = new Map();
  const makeEl = (tag = "div") => {
    const el = {
      tagName: tag.toUpperCase(),
      id: "",
      className: "",
      hidden: false,
      disabled: false,
      value: "",
      textContent: "",
      dataset: {},
      _html: "",
      _children: [],
      _listeners: new Map(),
      parentElement: null,
      get isConnected() { return true; },
      set innerHTML(v) {
        this._html = String(v);
        this._children = [];
      },
      get innerHTML() { return this._html; },
      append(...nodes) {
        for (const n of nodes) { n.parentElement = this; this._children.push(n); }
      },
      addEventListener(type, fn) {
        if (!this._listeners.has(type)) this._listeners.set(type, []);
        this._listeners.get(type).push(fn);
      },
      dispatchEvent(ev) {
        ev.target ??= this;
        ev.preventDefault ??= () => {};
        ev.stopPropagation ??= () => {};
        for (const fn of this._listeners.get(ev.type) || []) fn(ev);
      },
      focus() { doc.activeElement = this; },
      contains(node) { return node === this || this._children.includes(node) || node?.parentElement === this; },
      querySelector(sel) { return this.querySelectorAll(sel)[0] || null; },
      querySelectorAll(sel) {
        if (sel === ".ad-dlg") return [panel];
        if (sel === "#addonCancel") return [cancelBtn];
        if (sel === "#addonInstall") return [installBtn];
        if (sel.includes("button:not(:disabled)")) return [cancelBtn, installBtn].filter((b) => !b.disabled);
        return [];
      },
    };
    return el;
  };
  const cancelBtn = makeEl("button");
  cancelBtn.id = "addonCancel";
  const installBtn = makeEl("button");
  installBtn.id = "addonInstall";
  const dlgEl = makeEl("div");
  const panel = makeEl("div");
  dlgEl.id = "addonDialog";
  dlgEl.hidden = true;
  const triggerBtn = makeEl("button");
  triggerBtn.id = "addonLook";
  const fromInput = makeEl("input");
  fromInput.id = "addonFrom";

  const doc = {
    activeElement: triggerBtn,
    body: makeEl("body"),
    getElementById(id) {
      if (id === "addonDialog") return dlgEl;
      if (id === "addonFrom") return fromInput;
      if (id === "addonLook") return triggerBtn;
      return null;
    },
    createElement: makeEl,
  };
  return { doc, dlgEl, panel, cancelBtn, installBtn, triggerBtn, fromInput, listeners };
}

test("install screen text rules and escaping of hostile names", () => {
  const xss = '<img src=x onerror="alert(1)">';
  const first = renderInstallDialog({
    id: "bad",
    name: xss,
    version: "1.0" + xss,
    from: "github.com/a/" + xss,
    description: "Desc " + xss,
    replaces: null,
    sees: [{ topic: "state", about: "project names", new: true }],
    hosts: [{ name: "api.example.com", new: true }],
    saved: false,
  });

  assert.doesNotMatch(first, /<img /);
  assert.match(first, /&lt;img src=x onerror=&quot;alert\(1\)&quot;&gt;/);
  assert.equal(installTitle({ name: "Weather", version: "1.2", from: "github.com/x/y", replaces: null }), 'Install "Weather" 1.2 from github.com/x/y?');
  assert.match(first, /Can see/);
  assert.match(first, /project names/);
  assert.match(first, /Can contact/);
  assert.match(first, /api\.example\.com/);
  assert.doesNotMatch(first, /class="ad-new"/, "no new chip on first install");
  assert.match(first, /It could send project names to api\.example\.com\./);
  assert.doesNotMatch(first, /what its tiles have saved/);
  assert.match(first, /It cannot approve requests, run programs or change settings\./);
  assert.match(first, /Install only what you trust\./);

  const empty = renderInstallDialog({ name: "Clock", version: "1.0", from: "clock.zip", replaces: null, sees: [], hosts: [], saved: false });
  assert.match(empty, /nothing of yours/);
  assert.match(empty, /no websites/);
  assert.equal(installWarning({ sees: [], hosts: [{ name: "a.com" }] }), "");

  const update = renderInstallDialog({
    name: "Weather",
    version: "1.3",
    from: "github.com/x/y",
    replaces: "1.2",
    sees: [{ topic: "state", about: "project names", new: false }],
    hosts: [{ name: "api.example.com", new: false }, { name: "radar.example.com", new: true }],
    saved: true,
  });
  assert.match(update, /Update &quot;Weather&quot; from 1\.2 to 1\.3\?/);
  assert.equal((update.match(/class="ad-new"/g) || []).length, 1, "only new entries on update get chip");
  assert.match(update, /It could also send what its tiles have saved\./);
  assert.doesNotMatch(update, /Install only what you trust\./);
});

test("the question fits what is asked", () => {
  const allow = { allow: true, id: "stocks", name: "Stocks", version: "0.4", from: null, replaces: null, sees: [], hosts: [{ name: "a.example.com", new: true }] };
  assert.equal(installTitle(allow), 'Let "Stocks" contact websites?');
  assert.match(renderInstallDialog(allow), /id="addonInstall">Allow</);
  assert.match(renderInstallDialog({ ...allow, allow: false, replaces: "0.3" }), /id="addonInstall">Update</);
  assert.match(renderInstallDialog({ ...allow, allow: false, from: "x" }, { installing: true }), /disabled>Installing…</);
});

test("section escapes hostile add-on fields and hides Remove for hand-placed add-ons", async () => {
  const xss = "<img onerror=alert(1)>";
  const page = {
    editing: true,
    read: async () => ({
      addons: [
        { id: "hand1", name: xss, version: "1.0", kind: "hand", from: null, follows: null, hosts: [], blocked: ["evil.com"], update: null, undo: null },
        { id: "gh1", name: "Weather", version: "1.2", kind: "github", from: "github.com/a/b", follows: "releases", hosts: [], blocked: [], update: "1.3", undo: "1.1" },
      ],
      removed: null,
    }),
    editor: { renderDrawer() {} },
  };
  const addons = createAddons(page);
  assert.equal(addons.section(), "", "absent before refresh");
  await addons.refresh();
  const html = addons.section();
  assert.doesNotMatch(html, /<img /);
  assert.match(html, /&lt;img onerror=alert\(1\)&gt;/);
  assert.match(html, /Placed by hand/);
  assert.match(html, /Allow websites…/);
  assert.doesNotMatch(html, /data-addon-remove="hand1"/);
  assert.match(html, /data-addon-remove="gh1"/);
  assert.match(html, /data-addon-update="gh1"/);
  assert.match(html, /data-addon-undo="gh1"/);
});

test("older server returning null keeps add-ons section absent", async () => {
  const page = { editing: true, read: async () => null, editor: { renderDrawer() {} } };
  const addons = createAddons(page);
  await addons.refresh();
  assert.equal(addons.section(), "");
});

test("one request per press and focus stays in the dialog during install", async () => {
  const dom = makeDom();
  const prevDoc = globalThis.document;
  globalThis.document = dom.doc;
  try {
    const sent = [];
    let resolveLook, resolveInstall;
    const drawer = dom.doc.createElement("div");
    let drawCount = 0;
    const page = {
      editing: true,
      read: async () => ({ addons: [], removed: null }),
      api: (path, body) => {
        sent.push([path, body]);
        if (path === "/api/addons/look") return new Promise((r) => { resolveLook = r; });
        if (path === "/api/addons/install") return new Promise((r) => { resolveInstall = r; });
        return Promise.resolve({ ok: true });
      },
      tiles: { flushAllData: async () => true },
      store: { reload: async (request) => [await request(), ""] },
      toast() {},
      hudLog() {},
      editor: { renderDrawer: () => { drawCount++; } },
    };
    const addons = createAddons(page);
    addons.wire(drawer);
    await addons.refresh();

    drawer.dispatchEvent({ type: "input", target: { id: "addonFrom", value: "github.com/a/b" } });
    drawer.dispatchEvent({ type: "click", target: { id: "addonLook", dataset: {} } });
    drawer.dispatchEvent({ type: "click", target: { id: "addonLook", dataset: {} } });
    assert.equal(sent.length, 1, "second Look press ignored while in flight");
    assert.match(addons.section(), /Looking…/);
    assert.match(addons.section(), /value="github\.com\/a\/b"/, "typed text kept across redraw");

    resolveLook({ ok: true, ticket: "t1", name: "Weather", version: "1.0", from: "github.com/a/b", replaces: null, sees: [], hosts: [], saved: false });
    await settle();

    assert.equal(dom.dlgEl.hidden, false);
    assert.equal(dom.doc.activeElement, dom.cancelBtn, "first focus is on Cancel");

    // Tab wraps from last focusable back to first
    dom.doc.activeElement = dom.installBtn;
    dom.dlgEl.dispatchEvent({ type: "keydown", key: "Tab", shiftKey: false });
    assert.equal(dom.doc.activeElement, dom.cancelBtn);

    // Pressing Install twice sends one request
    dom.dlgEl.dispatchEvent({ type: "click", target: dom.installBtn });
    dom.dlgEl.dispatchEvent({ type: "click", target: dom.installBtn });
    await settle();
    assert.equal(sent.filter(([p]) => p === "/api/addons/install").length, 1);
    assert.equal(dom.doc.activeElement, dom.panel);
    for (const shiftKey of [false, true]) {
      let trapped = false;
      dom.dlgEl.dispatchEvent({ type: "keydown", key: "Tab", shiftKey, preventDefault: () => { trapped = true; } });
      assert.equal(trapped, true);
      assert.equal(dom.doc.activeElement, dom.panel);
    }

    resolveInstall({ ok: false, error: "Disk full" });
    await settle();
    assert.match(dom.dlgEl.innerHTML, /Disk full/);
    assert.equal(dom.dlgEl.hidden, false);

    // Escape cancels and posts addons/cancel, restoring focus
    dom.dlgEl.dispatchEvent({ type: "keydown", key: "Escape" });
    await settle();
    assert.equal(dom.dlgEl.hidden, true);
    assert.equal(dom.doc.activeElement, dom.triggerBtn);
    assert.deepEqual(sent.at(-1), ["/api/addons/cancel", { ticket: "t1" }]);
    assert.ok(drawCount > 0);
  } finally {
    globalThis.document = prevDoc;
  }
});

test("remove asks once in place, reloads, and offers Undo toast", async () => {
  const dom = makeDom();
  const prevDoc = globalThis.document;
  globalThis.document = dom.doc;
  try {
    const sent = [], toasts = [];
    let reloaded = 0;
    const drawer = dom.doc.createElement("div");
    const page = {
      editing: true,
      read: async () => ({
        addons: [{ id: "weather", name: "Weather", version: "1.0", kind: "github", from: "github.com/a/b", hosts: [], blocked: [] }],
        removed: null,
      }),
      api: async (path, body) => { sent.push([path, body]); return { ok: true }; },
      tiles: { flushAllData: async () => true },
      store: { reload: async (request) => { reloaded++; return [await request(), reloaded === 1 ? "Please make that change again." : ""]; } },
      toast: (title, detail, opts) => toasts.push({ title, detail, opts }),
      hudLog() {},
      editor: { renderDrawer() {} },
    };
    const addons = createAddons(page);
    addons.wire(drawer);
    await addons.refresh();

    drawer.dispatchEvent({ type: "click", target: { dataset: { addonRemove: "weather" } } });
    assert.match(addons.section(), /Remove Weather and its tiles on this machine\?/);

    drawer.dispatchEvent({ type: "click", target: { dataset: { addonRemoveConfirm: "weather" } } });
    await settle();
    assert.deepEqual(sent[0], ["/api/addons/remove", { id: "weather" }]);
    assert.equal(reloaded, 1);
    assert.equal(toasts[0].title, "Weather removed");
    assert.equal(toasts[0].detail, "Please make that change again.");
    assert.equal(toasts[0].opts.action, "Undo");

    await toasts[0].opts.onAction();
    assert.deepEqual(sent[1], ["/api/addons/restore", {}]);
    assert.equal(reloaded, 2);
  } finally {
    globalThis.document = prevDoc;
  }
});

test("network failure shows The HUD did not respond.", async () => {
  const dom = makeDom();
  const prevDoc = globalThis.document;
  globalThis.document = dom.doc;
  try {
    const drawer = dom.doc.createElement("div");
    const page = {
      editing: true,
      read: async () => ({ addons: [], removed: null }),
      api: async () => { throw new Error("offline"); },
      store: { reload: async () => {} },
      toast() {},
      hudLog() {},
      editor: { renderDrawer() {} },
    };
    const addons = createAddons(page);
    addons.wire(drawer);
    await addons.refresh();
    drawer.dispatchEvent({ type: "click", target: { id: "addonLook", dataset: {} } });
    await settle();
    assert.match(addons.section(), /The HUD did not respond\./);
  } finally {
    globalThis.document = prevDoc;
  }
});

test("store.reload keeps unchanged registry objects and does not save", async () => {
  const modA = { id: "a", name: "A", source: "custom", kind: "frame", url: "/modules/a/index.html", rev: 1 };
  const modB = { id: "b", name: "B", source: "custom", kind: "frame", url: "/modules/b/index.html", rev: 1 };
  let currentMods = [modA, modB];
  const lay = { v: 4, head: 56, cols: [{ w: 1, mods: [{ id: "a", type: "a", h: 0.5 }, { id: "b", type: "b", h: 0.5 }] }] };
  const sent = [];
  const page = {
    L: null, geo: null, editing: false, layoutSync: true, waitingTiles: [], undoSnap: null, saveTimer: null,
    room: { ungrow: (l) => l, unstrip: (l) => l }, settingsWatch: { editing() {} }, hudLog() {}, toast() {}, dropToastAction() {},
    redraw() { page.drawn = (page.drawn || 0) + 1; },
    read: async (path) => (path === "/api/modules" ? { modules: currentMods, topics: [] } : { rev: 1, sync: true, layout: lay, waiting: [] }),
    api: async (path, body) => { sent.push([path, body]); return { ok: true }; },
  };
  const store = createStore(page, { old: () => null, height: () => 900 });
  await store.load();
  const prevA = page.registry.get("a");
  const prevB = page.registry.get("b");

  currentMods = [{ ...modA }, { ...modB, rev: 2 }];
  await store.reload();

  assert.equal(page.registry.get("a"), prevA, "unchanged entry keeps exact object reference");
  assert.notEqual(page.registry.get("b"), prevB, "changed entry gets a new object");
  assert.equal(page.drawn, 1);
  assert.deepEqual(sent, [], "reload must not save anything");
});
