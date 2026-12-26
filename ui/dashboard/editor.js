/* ============================ edit mode, drawer, presets, options ============================ */
import { normalize, PRESETS, addModule, removeModule, moveModule, removeColumn, exportLayout, importLayout, carryContent, canFitInColumn, pickBestColumn, mergeTarget, insertColumn, moveModuleToNewColumn, addModuleToNewColumn, hitDropZone } from "../layout.js";
import { defaultOpts } from "../module-registry.js";
import { createAddons } from "./addons.js";
import { esc } from "./dom.js";

export function createEditor(page) {
  const { el, calm, GAP, MIN_W, MIN_H, settingsWatch } = page;
  const gripsBox = document.getElementById("grips"), modsBox = document.getElementById("mods");
  const editColsBox = document.getElementById("editCols"), drawerBox = document.getElementById("drawer");
  const optBox = document.getElementById("optPanel"), dropLine = document.getElementById("dropLine");
  const dragGhost = document.getElementById("dragGhost"), importFile = document.getElementById("importFile");
  const editBtn = document.getElementById("editBtn"), resetBtn = document.getElementById("reset");

  const minHOf = (m) => (page.registry.get(m.type)?.min_h) || MIN_H;
  const minHOfType = (type) => (page.registry.get(type)?.min_h) || MIN_H;
  const minColShare = () => (page.geo?.availW ? Math.min(0.24, Math.max(0.12, MIN_W / page.geo.availW)) : 0.16);

  let drag = null, openOptId = null, modDrag = null, resetArm = null, resetTimer = 0, editAnimT = 0;
  const addons = createAddons(page);
  addons.wire(drawerBox);

  gripsBox.addEventListener("mousedown", (e) => {
    const g = e.target.closest(".grip"); if (!g) return; e.preventDefault();
    const ci = +g.dataset.c, row = g.classList.contains("row"), mi = +g.dataset.m, c = page.L.cols[ci];
    drag = row ? { row, a: c.mods[mi], b: c.mods[mi + 1], a0: c.mods[mi].h, b0: c.mods[mi + 1].h, start: e.clientY, span: Math.max(1, page.geo.availH - GAP * (c.mods.length - 1)), min: MIN_H }
               : { row, a: c, b: page.L.cols[ci + 1], a0: c.w, b0: page.L.cols[ci + 1].w, start: e.clientX, span: Math.max(1, page.geo.availW), min: MIN_W };
    Object.assign(drag, { ci, mi });
    g.classList.add("on"); settingsWatch.editing();
    drag.ids = row ? [drag.a.id, drag.b.id] : [...drag.a.mods, ...drag.b.mods].map((m) => m.id);
    drag.ids.forEach((id) => el[id]?.classList.add("live")); document.body.classList.add("dragging");
  });
  addEventListener("mousemove", (e) => {
    if (!drag) return;
    if (e.buttons === 0) return endDrag();   // the mouseup was lost outside the window
    settingsWatch.editing();
    const total = drag.a0 + drag.b0, need = (m) => ((drag.row && minHOf(m)) || drag.min) / drag.span;
    const min = Math.min(total / 2, need(drag.a)), minB = Math.min(total / 2, need(drag.b));
    const a = Math.max(min, Math.min(total - minB, drag.a0 + ((drag.row ? e.clientY : e.clientX) - drag.start) / drag.span));
    if (drag.row) { drag.a.h = a; drag.b.h = total - a; } else { drag.a.w = a; drag.b.w = total - a; }
    page.layout();
  });
  function endDrag() {
    if (!drag) return;
    if (drag.row && drag.a.id === "need") page.room.setByHand(drag.a.h);   // a hand-set size is the one to come back to
    drag.ids.forEach((id) => el[id]?.classList.remove("live")); document.body.classList.remove("dragging"); drag = null;
    gripsBox.querySelector(".grip.on")?.classList.remove("on");
    page.save();
  }
  addEventListener("mouseup", endDrag);

  function countByType() {
    const counts = new Map();
    let total = 0;
    for (const c of page.L.cols) for (const m of c.mods) { counts.set(m.type, (counts.get(m.type) || 0) + 1); total++; }
    return { counts, total };
  }

  function refuseToast(reason) {
    const msg = reason === "max_mods" ? "Maximum of 16 modules reached"
      : reason === "col_full" ? "That column is full (8 modules max)"
      : reason === "no_room" ? "Not enough vertical space in that column"
      : reason === "max_cols" ? "Maximum of 6 columns reached"
      : reason === "last_mod" ? "Keep at least one module on the board"
      : "Cannot place module there";
    page.toast(msg, "", { ms: 2600 });
  }

  function snapshotLayout(lay = page.L) {
    return JSON.parse(JSON.stringify(lay));
  }

  function performUndo() {
    if (!page.undoSnap) return;
    const prev = page.undoSnap;
    page.undoSnap = null;
    page.L = prev;
    if (openOptId && !page.store.find(openOptId)) closeOptions();
    page.tiles.sync();
    page.layout();
    if (page.editing) renderDrawer();
    page.save(true);
    page.toast("Undone", "", { ms: 2200 });
  }

  function setEditing(on, { instant = false } = {}) {
    if (page.editing === on) return;
    endDrag();
    page.editing = on;
    document.body.classList.toggle("editing", on);
    document.body.toggleAttribute("data-keys", on);   // Escape and Ctrl+Z (ui/typing.js)
    editBtn.classList.toggle("on", on);
    editBtn.setAttribute("aria-pressed", String(on));
    clearTimeout(editAnimT);
    const anim = !calm && !instant;
    if (!on) {
      closeOptions();
      cancelModDrag();
      page.dropUndo();
      page.L = page.layoutForSave(page.L) || normalize(PRESETS.default, page.registry);
      page.tiles.sync();
      if (page.saveTimer) page.save(true);   // every edit already saves: only flush a pending one
      if (anim) {
        document.body.classList.add("edit-anim");
        drawerBox.classList.remove("open");
      } else {
        document.body.classList.remove("edit-anim");
        drawerBox.classList.remove("open");
        drawerBox.hidden = true;
      }
      page.layout();
      if (anim) {
        editAnimT = setTimeout(() => {
          document.body.classList.remove("edit-anim");
          if (!page.editing) drawerBox.hidden = true;
        }, 240);
      }
    } else {
      settingsWatch.editing();
      renderDrawer();
      addons.refresh();
      if (!page.saveTimer) page.store.reload().catch((e) => page.hudLog("modules not read again: " + e));   // a folder may have been put there by hand
      drawerBox.hidden = false;
      if (anim) {
        document.body.classList.add("edit-anim");
        drawerBox.classList.remove("open");
        void drawerBox.offsetWidth;
        drawerBox.classList.add("open");
      } else {
        drawerBox.classList.add("open");
      }
      page.layout();
      if (anim) {
        editAnimT = setTimeout(() => {
          document.body.classList.remove("edit-anim");
        }, 240);
      }
    }
  }

  function applyLayoutChange(next, { immediate = false, carry = true, undoLabel = null, highlightId = null } = {}) {
    if (!next) return;
    const snap = undoLabel ? page.room.ungrow(snapshotLayout(page.L)) : null;
    page.L = carry ? carryContent(page.L, next) : next;
    page.tiles.sync();
    page.layout();
    if (page.editing) renderDrawer();
    if (highlightId && el[highlightId]) {
      const node = el[highlightId];
      node.classList.remove("tile-hi");
      void node.offsetWidth;
      node.classList.add("tile-hi");
      setTimeout(() => node.classList.remove("tile-hi"), 1200);
    }
    page.save(immediate);
    page.undoSnap = snap;
    if (undoLabel) page.toast(undoLabel, "", { ms: 6000, action: "Undo", onAction: performUndo });
  }

  function renderDrawer() {
    const prevScroll = drawerBox.querySelector(".dr-list")?.scrollTop || 0;
    const active = document.activeElement;
    const key = drawerBox.contains(active) && (active.id ? "id" : active.getAttributeNames().find((name) => name.startsWith("data-")));
    const { counts, total } = countByType();
    const atCap = total >= 16;
    const items = [...page.registry.values()].filter((m) => {
      const n = counts.get(m.id) || 0;
      return m.multiple ? !atCap : n === 0 && !atCap;
    });
    const readsLine = (m) => (m.source === "custom" ? `<div class="dr-reads">reads: ${m.data?.length ? esc(m.data.join(", ")) : "none"}</div>` : "");
    drawerBox.innerHTML = `
      <div class="dr-rm-hint" aria-hidden="true">Drop here to remove</div>
      <div class="dr-head"><h3>Edit layout</h3><button class="btn" type="button" id="drDone">Done</button></div>
      <div class="dr-sec">
        <div class="dr-lbl">Presets</div>
        <div class="dr-row">
          <button class="btn quiet" type="button" data-preset="default">Default</button>
          <button class="btn quiet" type="button" data-preset="focus">Focus</button>
          <button class="btn quiet" type="button" data-preset="ops">Ops</button>
          <button class="btn quiet" type="button" data-preset="minimal">Minimal</button>
        </div>
        <div class="dr-row">
          <button class="btn quiet" type="button" id="drAddCol"${page.L.cols.length >= 6 ? " disabled" : ""}>+ Column</button>
          <button class="btn quiet" type="button" id="drExport">Export</button>
          <button class="btn quiet" type="button" id="drImport">Import</button>
        </div>
        <label class="dr-sync"><input type="checkbox" id="syncToggle"${page.layoutSync ? " checked" : ""}><span>Sync layout between machines</span></label>
      </div>
      <div class="dr-list">
        ${page.waitingTiles.length ? `
          <div class="dr-lbl">No room for these</div>
          ${page.waitingTiles.map((w, wi) => {
            const man = page.registry.get(w.type);
            const title = man?.name || w.type;
            const desc = man ? (man.description || "") : "Not installed here";
            return `
              <div class="dr-item">
                <div class="dr-prev" aria-hidden="true"><i></i><i></i><i></i></div>
                <div class="dr-meta">
                  <div class="dr-title"><span>${esc(title)}</span></div>
                  <div class="dr-desc">${esc(desc)}</div>
                </div>
                <button class="btn dr-add" type="button" id="drWait-${esc(w.id || wi)}" data-add-waiting="${wi}"${atCap ? " disabled" : ""}>Add</button>
              </div>`;
          }).join("")}
        ` : ""}
        <div class="dr-lbl">Add modules ${atCap ? "(16 max reached)" : ""}</div>
        ${items.length ? items.map((m) => `
          <div class="dr-item" data-drag-type="${esc(m.id)}" title="Drag onto a column or click Add">
            <div class="dr-prev" aria-hidden="true"><i></i><i></i><i></i></div>
            <div class="dr-meta">
              <div class="dr-title"><span>${esc(m.name || m.id)}</span>${m.source === "custom" ? '<span class="dr-chip">Custom</span>' : ""}</div>
              <div class="dr-desc">${esc(m.description || "")}</div>
              ${readsLine(m)}
            </div>
            <button class="btn dr-add" type="button" data-add-type="${esc(m.id)}">Add</button>
          </div>`).join("") : `<div class="empty">${atCap ? "Maximum of 16 modules reached." : "Every available module is on the board."}</div>`}
        ${addons.section()}
        <div class="dr-row"><button class="btn quiet" type="button" id="drSetup">Setup…</button></div>
      </div>`;
    const listEl = drawerBox.querySelector(".dr-list");
    if (listEl && prevScroll) listEl.scrollTop = prevScroll;
    if (key) {
      const next = [...drawerBox.querySelectorAll("button, input, select, textarea")].find((el) => el.getAttribute(key) === active.getAttribute(key));
      if (next && !next.disabled) {
        next.focus({ preventScroll: true });
        if (typeof active.selectionStart === "number") next.setSelectionRange(active.selectionStart, active.selectionEnd, active.selectionDirection);
      }
    }
  }

  async function removeTile(id, label) {
    const entry = page.store.find(id);
    if (!await page.tiles.flushData(id)) return page.toast("The tile stays: its last change could not be saved. Remove it again to give that change up.");
    if (!entry || page.store.find(id)?.type !== entry.type) return;
    if (countByType().total <= 1) return refuseToast("last_mod");
    if (openOptId === id) closeOptions();
    applyLayoutChange(removeModule(page.L, id, { keepEmpty: true }), { undoLabel: "Removed " + label });
  }

  function closeOptions() {
    openOptId = null;
    optBox.hidden = true;
    optBox.innerHTML = "";
  }

  function openOptions(id) {
    const m = page.store.find(id);
    const manifest = m && page.registry.get(m.type);
    if (!m || !manifest || !manifest.options?.length) return;
    openOptId = id;
    const opts = { ...defaultOpts(manifest), ...(m.opts || {}) };
    optBox.innerHTML = `
      <div class="dr-head"><h3>${esc(manifest.name || m.type)} options</h3><button class="btn" type="button" id="optClose">Close</button></div>
      <div class="opt-body">
        ${manifest.options.map((o) => {
          const val = opts[o.key] ?? o.default ?? "";
          if (o.type === "toggle") {
            return `<label class="opt-toggle"><span>${esc(o.label || o.key)}</span><input type="checkbox" data-opt-key="${esc(o.key)}"${val ? " checked" : ""}></label>`;
          }
          if (o.type === "select") {
            return `<label class="opt-field"><span>${esc(o.label || o.key)}</span><select data-opt-key="${esc(o.key)}">${(o.choices || []).map((ch) => `<option value="${esc(ch)}"${String(val) === String(ch) ? " selected" : ""}>${esc(ch)}</option>`).join("")}</select></label>`;
          }
          const kind = o.type === "number" ? "number" : "text";
          return `<label class="opt-field"><span>${esc(o.label || o.key)}</span><input type="${kind}" data-opt-key="${esc(o.key)}" value="${esc(val)}"></label>`;
        }).join("")}
      </div>`;
    optBox.hidden = false;
    optBox.querySelector("input, select, button")?.focus();
  }

  optBox.addEventListener("click", (e) => { if (e.target.id === "optClose") closeOptions(); });
  optBox.addEventListener("change", onOptChange);
  optBox.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target.matches('input[type="text"], input[type="number"]')) e.target.blur();
  });
  function onOptChange(e) {
    const inp = e.target.closest("[data-opt-key]");
    if (!inp || !openOptId) return;
    const m = page.store.find(openOptId);
    const manifest = m && page.registry.get(m.type);
    if (!m || !manifest) return;
    const def = manifest.options.find((o) => o.key === inp.dataset.optKey);
    if (!def) return;
    const nextOpts = { ...defaultOpts(manifest), ...(m.opts || {}) };
    if (def.type === "toggle") nextOpts[def.key] = inp.checked;
    else if (def.type === "number") { const n = Number(inp.value); nextOpts[def.key] = Number.isFinite(n) ? n : (def.default ?? 0); }
    else nextOpts[def.key] = inp.value;
    m.opts = nextOpts;
    page.tiles.setOpts(m.id);
    page.save();
  }

  drawerBox.addEventListener("click", async (e) => {
    if (e.target.id === "drDone") return setEditing(false);
    if (e.target.id === "drSetup") {
      try {
        const res = await page.api("/api/setup/window", { on: true });
        if (!res?.ok) page.toast(res?.error || "Could not open setup.");
      } catch {
        page.toast("The HUD did not respond.");
      }
      return;
    }
    const preset = e.target.dataset.preset;
    if (preset && PRESETS[preset]) {
      const next = normalize(PRESETS[preset], page.registry);
      if (next) applyLayoutChange(next, { undoLabel: `Applied ${e.target.textContent.trim()} preset` });
      return;
    }
    if (e.target.id === "drAddCol") {
      if (page.L.cols.length >= 6) return refuseToast("max_cols");
      applyLayoutChange(insertColumn(page.L, page.L.cols.length, { minW: minColShare() }), { carry: false });
      return;
    }
    if (e.target.id === "drExport") {
      const json = exportLayout(page.layoutForSave(page.L) || page.L);
      const blob = new Blob([json], { type: "application/json" });
      const a = document.createElement("a");
      a.href = URL.createObjectURL(blob);
      a.download = "hud-layout.json";
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
      return;
    }
    if (e.target.id === "drImport") {
      importFile.value = "";
      importFile.click();
      return;
    }
    const waitIdx = e.target.dataset.addWaiting;
    if (waitIdx !== undefined) {
      const wi = +waitIdx;
      const tile = page.waitingTiles[wi];
      if (!tile) return;
      const best = pickBestColumn(page.L, tile.type, { availH: page.geo?.availH, gap: GAP, minHOf: minHOfType });
      if (!best.ok) return refuseToast(best.reason);
      const next = addModule(page.L, tile.type, { col: best.col, id: tile.id });
      const added = next.cols[best.col].mods.at(-1);
      if (added.type !== tile.type) return;
      Object.assign(added, tile.opts && { opts: tile.opts }, tile.data && { data: tile.data });
      page.waitingTiles = page.waitingTiles.filter((_, idx) => idx !== wi);
      applyLayoutChange(next, { carry: false, highlightId: added.id });
      return;
    }
    const addType = e.target.dataset.addType;
    if (addType) {
      const best = pickBestColumn(page.L, addType, { availH: page.geo?.availH, gap: GAP, minHOf: minHOfType });
      if (!best.ok) return refuseToast(best.reason);
      const manifest = page.registry.get(addType);
      const next = addModule(page.L, addType, { col: best.col });
      const added = next.cols[best.col]?.mods.at(-1);
      if (manifest?.options?.length && added && added.type === addType && !added.opts) added.opts = defaultOpts(manifest);
      applyLayoutChange(next, { carry: false, highlightId: added?.id });
    }
  });

  drawerBox.addEventListener("change", async (e) => {
    if (e.target.id !== "syncToggle") return;
    page.layoutSync = e.target.checked;
    settingsWatch.editing();
    try { page.savedRev(await page.api("/api/layout", { sync: page.layoutSync })); } catch (err) { page.toast("Could not update sync setting"); }
  });

  importFile.addEventListener("change", async () => {
    const f = importFile.files?.[0];
    if (!f) return;
    try {
      const text = await f.text();
      const next = importLayout(text, page.registry);
      if (!next) return page.toast("Could not import layout", "Invalid file or no known modules.");
      applyLayoutChange(next, { immediate: true, undoLabel: "Layout imported" });
    } catch (e) { page.toast("Could not read file"); }
  });

  editColsBox.addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-rm-col]");
    if (!btn || btn.disabled) return;
    const ci = +btn.dataset.rmCol;
    const mt = mergeTarget(page.L, ci, { availH: page.geo?.availH, gap: GAP, minHOf: minHOfType });
    if (!mt.dir) return refuseToast(mt.reason);
    const label = mt.dir === "remove" ? "Removed empty column" : `Merged column ${ci + 1}`;
    applyLayoutChange(removeColumn(page.L, ci, { availH: page.geo?.availH, gap: GAP, minHOf: minHOfType }), { undoLabel: label });
  });

  modsBox.addEventListener("click", (e) => {
    if (!page.editing) return;
    const opt = e.target.closest("[data-opt-mod]");
    if (opt) { openOptions(opt.dataset.optMod); return; }
    const rm = e.target.closest("[data-rm-mod]");
    if (rm) {
      const id = rm.dataset.rmMod;
      const entry = page.store.find(id);
      const label = page.registry.get(entry?.type)?.name || entry?.type || id;
      removeTile(id, label);
    }
  });

  // Pointer drag-and-drop for mounted modules and drawer items
  function hitDropTarget(x, y) {
    if (!drawerBox.hidden) {
      const dr = drawerBox.getBoundingClientRect();
      if (x >= dr.left && x <= dr.right && y >= dr.top && y <= dr.bottom) {
        if (modDrag?.kind !== "move") return null;
        return { kind: "remove", refused: countByType().total <= 1 ? "last_mod" : null };
      }
    }
    if (!page.geo?.colRects?.length) return null;
    const t = hitDropZone(page.geo.colRects, x, y, { dragId: modDrag?.id, gap: GAP });
    if (!t) return null;
    if (t.kind === "new-col") {
      if (page.L.cols.length >= 6) t.refused = "max_cols";
      else if (modDrag.kind === "add" && countByType().total >= 16) t.refused = "max_mods";
      else if (page.geo.availH && minHOfType(modDrag.type) > page.geo.availH) t.refused = "no_room";
    } else if (t.kind === "slot") {
      const fit = canFitInColumn(page.L, t.col, modDrag.type, {
        availH: page.geo.availH,
        gap: GAP,
        minHOf: minHOfType,
        moveId: modDrag.kind === "move" ? modDrag.id : null,
      });
      if (!fit.ok) t.refused = fit.reason;
    }
    return t;
  }

  function cancelModDrag() {
    if (!modDrag) return;
    if (modDrag.kind === "move") el[modDrag.id]?.classList.remove("is-dragging");
    modDrag = null;
    dropLine.style.display = "none";
    dropLine.classList.remove("vert");
    dragGhost.style.display = "none";
    dragGhost.classList.remove("bad");
    drawerBox.classList.remove("drop-rm");
    for (const z of editColsBox.querySelectorAll(".ecol-empty.over")) z.classList.remove("over");
    document.body.classList.remove("dragging");
  }

  addEventListener("pointerdown", (e) => {
    if (!page.editing || e.button !== 0) return;
    if (e.target.closest("button[data-add-type], button[data-opt-mod], button[data-rm-mod], .grip")) return;
    const dragMod = e.target.closest("[data-drag-mod]") || e.target.closest(".mod[data-mod-id]");
    const dragItem = e.target.closest("[data-drag-type]");
    if (!dragMod && !dragItem) return;
    e.preventDefault();
    if (dragMod) {
      const id = dragMod.dataset.dragMod || dragMod.dataset.modId;
      const entry = page.store.find(id);
      if (!entry) return;
      const label = page.registry.get(entry.type)?.name || entry.type || id;
      modDrag = { kind: "move", id, type: entry.type, label, x0: e.clientX, y0: e.clientY, moved: false, target: null };
    } else {
      const type = dragItem.dataset.dragType;
      const label = page.registry.get(type)?.name || type;
      modDrag = { kind: "add", type, label, x0: e.clientX, y0: e.clientY, moved: false, target: null };
    }
  });

  addEventListener("pointermove", (e) => {
    if (!modDrag) return;
    if (e.buttons === 0) return cancelModDrag();
    if (!modDrag.moved && Math.hypot(e.clientX - modDrag.x0, e.clientY - modDrag.y0) < 5) return;
    modDrag.moved = true;
    document.body.classList.add("dragging");
    if (modDrag.kind === "move") el[modDrag.id]?.classList.add("is-dragging");
    dragGhost.textContent = modDrag.label;
    dragGhost.style.display = "block";
    dragGhost.style.left = (e.clientX + 12) + "px";
    dragGhost.style.top = (e.clientY + 12) + "px";
    const t = hitDropTarget(e.clientX, e.clientY);
    modDrag.target = t;
    dragGhost.classList.toggle("bad", !!t?.refused);
    drawerBox.classList.toggle("drop-rm", !!(t?.kind === "remove" && !t.refused));
    for (const z of editColsBox.querySelectorAll(".ecol-empty")) {
      z.classList.toggle("over", !!(t?.kind === "slot" && t.empty && !t.refused && +z.dataset.emptyCol === t.col));
    }
    if (!t || t.refused || t.kind === "remove" || t.empty) {
      dropLine.style.display = "none";
      dropLine.classList.remove("vert");
    } else if (t.kind === "new-col") {
      dropLine.classList.add("vert");
      dropLine.style.display = "block";
      dropLine.style.left = t.lineX + "px";
      dropLine.style.top = t.y + "px";
      dropLine.style.width = "4px";
      dropLine.style.height = t.h + "px";
    } else {
      dropLine.classList.remove("vert");
      dropLine.style.display = "block";
      dropLine.style.left = t.x + "px";
      dropLine.style.top = t.lineY + "px";
      dropLine.style.width = t.w + "px";
      dropLine.style.height = "4px";
    }
  });

  addEventListener("pointerup", () => {
    if (!modDrag) return;
    const d = modDrag;
    cancelModDrag();
    if (!d.moved || !d.target) return;
    if (d.target.refused) { refuseToast(d.target.refused); return; }
    if (d.target.kind === "remove" && d.kind === "move") {
      removeTile(d.id, d.label);
      return;
    }
    const moved = (next) => { if (JSON.stringify(next) !== JSON.stringify(page.L)) applyLayoutChange(next, { carry: false, undoLabel: "Moved " + d.label }); };
    if (d.target.kind === "new-col") {
      if (d.kind === "move") {
        moved(moveModuleToNewColumn(page.L, d.id, d.target.at, { keepEmpty: true, minW: minColShare() }));
      } else {
        const manifest = page.registry.get(d.type);
        const next = addModuleToNewColumn(page.L, d.type, d.target.at, { minW: minColShare() });
        const added = next.cols[d.target.at]?.mods[0];
        if (manifest?.options?.length && added && added.type === d.type && !added.opts) added.opts = defaultOpts(manifest);
        applyLayoutChange(next, { carry: false, highlightId: added?.id });
      }
      return;
    }
    if (d.target.kind === "slot") {
      if (d.kind === "move") {
        moved(moveModule(page.L, d.id, d.target.col, d.target.index, { keepEmpty: true }));
      } else {
        const manifest = page.registry.get(d.type);
        const next = addModule(page.L, d.type, { col: d.target.col, index: d.target.index });
        const added = next.cols[d.target.col]?.mods[d.target.index];
        if (manifest?.options?.length && added && added.type === d.type && !added.opts) added.opts = defaultOpts(manifest);
        applyLayoutChange(next, { carry: false, highlightId: added?.id });
      }
    }
  });
  addEventListener("pointercancel", cancelModDrag);

  addEventListener("keydown", (e) => {
    if (page.editing && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "z" && !e.target.closest?.("input, textarea, select")) {
      if (page.undoSnap) { e.preventDefault(); performUndo(); }
      return;
    }
    if (e.key !== "Escape") return;
    if (addons.isOpen()) return;
    if (modDrag) { cancelModDrag(); return; }
    if (!optBox.hidden) { closeOptions(); return; }
    if (page.editing) setEditing(false);
  });

  editBtn.addEventListener("click", () => setEditing(!page.editing));
  resetBtn.addEventListener("click", () => {
    const btn = resetBtn;
    if (!resetArm) {
      resetArm = true;
      btn.textContent = "Click again to reset";
      btn.classList.add("confirm");
      clearTimeout(resetTimer);
      resetTimer = setTimeout(() => { resetArm = false; btn.textContent = "Reset layout"; btn.classList.remove("confirm"); }, 3000);
      return;
    }
    resetArm = false;
    clearTimeout(resetTimer);
    btn.textContent = "Reset layout";
    btn.classList.remove("confirm");
    const next = normalize(PRESETS.default, page.registry);
    applyLayoutChange(next, { immediate: true, undoLabel: "Layout reset" });
  });

  return {
    setEditing,
    renderDrawer,
    endDrag,
    get drag() { return drag; },
  };
}
