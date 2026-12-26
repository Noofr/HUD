// The layout: which tiles stand where. Reads it from the HUD, saves every change, and takes over what another machine or
// page saved in the meantime.
import { migrateV3, normalize, PRESETS } from "../layout.js";
import { registryOf } from "../module-registry.js";

const SAVE_MS = 400;
const CHANGED = "The layout changed here or on another machine. Please make that change again.";

// old(): the layout of a HUD from before layouts were kept by the server. height(head): the room the columns would have.
export function createStore(page, { old, height }) {
  let rev = null, savedSig = "", chain = Promise.resolve(), changingAddons = false;
  const remember = (res) => { if (Number.isFinite(res?.rev)) rev = res.rev; };
  // A save of ours moves on from the layout we show only when the server still had that one (`was`).
  page.savedRev = (res) => { if (rev === null || res?.was === rev) remember(res); };
  const inTurn = (fn) => (chain = chain.then(fn, fn));

  page.dropUndo = () => { page.undoSnap = null; page.dropToastAction(); };   // any later change makes the snapshot stale
  page.layoutForSave = (src = page.L) => {
    const clean = normalize(src, page.registry);
    if (!clean) return null;
    if (src === page.L) page.room.ungrow(clean);
    return page.room.unstrip(clean, page.geo?.availH || height(clean.head));
  };
  const sigOf = (lay) => { const c = page.layoutForSave(lay); return c ? JSON.stringify(c) : ""; };

  function takeRest(res) {   // all but the tiles
    remember(res);
    page.waitingTiles = Array.isArray(res.waiting) ? res.waiting : [];
    if (typeof res.sync === "boolean") page.layoutSync = res.sync;
  }
  /** Takes over what the server has. */
  function take(res) {
    takeRest(res);
    const next = res.layout ? page.layoutForSave(res.layout) : null;
    if (next && JSON.stringify(next) !== sigOf(page.L)) {
      page.dropUndo();
      page.L = next;
      savedSig = JSON.stringify(next);
    } else if (!page.editing) return;
    page.redraw();
  }

  async function commit() {
    const clean = page.layoutForSave();
    const sig = clean ? JSON.stringify(clean) : savedSig;
    if (sig === savedSig) return true;
    page.settingsWatch.editing();
    try {
      const res = await page.api("/api/layout", { layout: clean, ...(rev === null ? {} : { base: rev }) }, AbortSignal.timeout(10000));
      if (res?.ok) { page.savedRev(res); savedSig = sig; return true; }
      const fresh = await page.read("/api/layout");
      if (fresh) take(fresh);
      if (res?.error !== "changed") page.hudLog("save layout refused: " + res?.error);
      page.toast(res?.error === "changed" ? CHANGED : "That layout change could not be saved.");
    } catch (e) { page.hudLog("save layout failed: " + e); page.toast("That layout change could not be saved."); }
    return false;
  }
  page.save = (immediate = false) => {
    page.dropUndo();
    page.settingsWatch.editing();
    clearTimeout(page.saveTimer);
    page.saveTimer = null;
    if (immediate) inTurn(commit);
    else page.saveTimer = setTimeout(() => { page.saveTimer = null; inTurn(commit); }, SAVE_MS);
  };

  const find = (id, lay = page.L) => lay?.cols.flatMap((c) => c.mods).find((m) => m.id === id) || null;
  function saveData(id, data) {
    page.settingsWatch.editing();
    return inTurn(async () => {
      const saved = savedSig ? JSON.parse(savedSig) : null;
      if (!find(id, saved) && page.saveTimer && !await commit()) throw new Error("Could not save layout");
      const res = await page.api("/api/layout/data", { id, data }, AbortSignal.timeout(10000));
      if (!res?.ok) throw new Error(res?.error || "Could not save tile data");
      page.savedRev(res);
      const entry = find(id), lay = savedSig ? JSON.parse(savedSig) : null, baseline = find(id, lay), snap = find(id, page.undoSnap);
      if (entry) entry.data = data;
      if (snap) snap.data = data;
      if (baseline) {
        baseline.data = data;
        savedSig = JSON.stringify(lay);
      }
    });
  }

  const sure = async (path, valid) => {
    for (;;) {
      const res = await page.read(path);
      if (valid(res)) return res;
      await new Promise((done) => setTimeout(done, 1000));
    }
  };
  const readBoth = () => Promise.all([
    sure("/api/layout", (r) => r?.layout === null || normalize(r?.layout)),
    sure("/api/modules", (r) => Array.isArray(r?.modules)),
  ]);

  async function load(waiting = () => page.toast("The HUD is taking a while to answer. Still trying.", "", { ms: 0 })) {
    let warned = false;
    const notice = setTimeout(() => { warned = true; waiting(); }, 5000);
    const [lay, mods] = await readBoth();
    clearTimeout(notice);
    if (warned) page.hideToast?.();
    page.registry = registryOf(mods.modules);
    page.topics = new Map((mods.topics || []).map((t) => [t.name, t]));
    takeRest(lay);
    page.L = lay.layout ? page.layoutForSave(lay.layout) : null;
    if (page.L) { savedSig = sigOf(page.L); return; }
    const before = lay.layout ? null : old();
    if (Array.isArray(before?.cols)) page.L = normalize(migrateV3(before), page.registry, { dropUnknown: true });
    if (page.L) {
      // A layout that was arranged on this machine stays this machine's: sync starts off for it, so the other machine's
      // cannot replace it. The drawer's toggle turns sync on.
      page.layoutSync = false;
      try { page.savedRev(await page.api("/api/layout", { sync: false })); } catch (e) { page.hudLog("layout sync off failed: " + e); }
    } else {
      page.L = normalize(PRESETS.default, page.registry);
      savedSig = sigOf(page.L);   // nobody made this one: saved, it would replace the layout of a machine that is paired later
      return;
    }
    page.save(true);
  }

  async function readAgain() {
    const [lay, mods] = await readBoth();
    const current = sigOf(page.L), dirty = current !== savedSig;
    const nextReg = registryOf(mods.modules);
    for (const [id, entry] of nextReg) {
      const prev = page.registry.get(id);
      if (prev && JSON.stringify(prev) === JSON.stringify(entry)) nextReg.set(id, prev);
    }
    page.registry = nextReg;
    page.topics = new Map((mods.topics || []).map((t) => [t.name, t]));
    takeRest(lay);
    const next = lay.layout ? page.layoutForSave(lay.layout) : null;
    const replaced = next && JSON.stringify(next) !== current;
    if (replaced) {
      page.dropUndo();
      page.L = next;
    }
    if (next) savedSig = JSON.stringify(next);
    page.redraw();
    return replaced && dirty ? CHANGED : "";
  }

  const reload = (request) => inTurn(async () => {
    changingAddons = true;
    try {
      if (!request) {
        const lost = await readAgain();
        if (lost) page.toast(lost);
        return;
      }
      clearTimeout(page.saveTimer);
      page.saveTimer = null;
      if (!await commit()) return [{ ok: false, error: "Could not save the layout." }, ""];
      const res = await request();
      return [res, res?.ok && !res.ticket ? await readAgain() : ""];
    } finally { changingAddons = false; }
  });

  return { load, reload, take: (res) => changingAddons ? false : take(res), find, saveData };
}
