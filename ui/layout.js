// Dashboard layout engine (no DOM): v4 schema, v3 migration, presets, normalization, and immutable edits.
import { migrateLayout } from "./projects.js";

const ID_RE = /^[a-z0-9_-]{1,40}$/;
const MAX_COLS = 6;
const MAX_MODS_PER_COL = 8;
const MAX_MODS = 16;
const MAX_BYTES = 65536;
const DEFAULT_HEAD = 60;

const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const cloneJson = (v) => JSON.parse(JSON.stringify(v));

function cloneEntry(m) {
  const out = { id: m.id, type: m.type, h: m.h };
  if (isObj(m.opts)) out.opts = cloneJson(m.opts);
  if (isObj(m.data)) out.data = cloneJson(m.data);
  return out;
}

function cloneLayout(L) {
  if (!isObj(L)) return { v: 4, head: DEFAULT_HEAD, cols: [] };
  return {
    v: 4,
    head: Number.isFinite(L.head) && L.head > 0 ? L.head : DEFAULT_HEAD,
    cols: Array.isArray(L.cols)
      ? L.cols.map((c) => ({
          w: Number.isFinite(c?.w) && c.w > 0 ? c.w : 1,
          mods: Array.isArray(c?.mods) ? c.mods.map(cloneEntry) : [],
        }))
      : [],
  };
}

function renorm(list, key) {
  if (!list.length) return;
  let sum = 0;
  for (const item of list) sum += Number.isFinite(item[key]) && item[key] > 0 ? item[key] : 0;
  if (sum <= 0) {
    const eq = 1 / list.length;
    for (const item of list) item[key] = eq;
    return;
  }
  for (const item of list) item[key] = (Number.isFinite(item[key]) && item[key] > 0 ? item[key] : 0) / sum;
}

function typeLookup(knownTypes) {
  if (!knownTypes) return { check: false, has: () => true, manifest: () => null };
  if (knownTypes instanceof Map) {
    return { check: true, has: (t) => knownTypes.has(t), manifest: (t) => knownTypes.get(t) || null };
  }
  if (knownTypes instanceof Set) {
    return { check: true, has: (t) => knownTypes.has(t), manifest: () => null };
  }
  if (Array.isArray(knownTypes)) {
    const map = new Map();
    for (const item of knownTypes) {
      if (typeof item === "string") map.set(item, null);
      else if (isObj(item) && typeof item.id === "string") map.set(item.id, item);
    }
    return { check: true, has: (t) => map.has(t), manifest: (t) => map.get(t) || null };
  }
  if (isObj(knownTypes)) {
    return {
      check: true,
      has: (t) => Object.prototype.hasOwnProperty.call(knownTypes, t),
      manifest: (t) => (isObj(knownTypes[t]) ? knownTypes[t] : null),
    };
  }
  return { check: false, has: () => true, manifest: () => null };
}

export const PRESETS = {
  default: {
    v: 4,
    head: 60,
    cols: [
      { w: 0.28, mods: [{ id: "need", type: "need", h: 0.30 }, { id: "resume", type: "resume", h: 0.70 }] },
      { w: 0.48, mods: [{ id: "brain", type: "brain", h: 1 }] },
      { w: 0.24, mods: [{ id: "usage", type: "usage", h: 0.60 }, { id: "clock", type: "clock", h: 0.40 }] },
    ],
  },
  focus: {
    v: 4,
    head: 60,
    cols: [
      { w: 0.34, mods: [{ id: "need", type: "need", h: 0.30 }, { id: "resume", type: "resume", h: 0.70 }] },
      { w: 0.66, mods: [{ id: "brain", type: "brain", h: 1 }] },
    ],
  },
  ops: {
    v: 4,
    head: 60,
    cols: [
      { w: 0.30, mods: [{ id: "need", type: "need", h: 0.40 }, { id: "agents", type: "agents", h: 0.60 }] },
      { w: 0.40, mods: [{ id: "activity", type: "activity", h: 0.50 }, { id: "git", type: "git", h: 0.50 }] },
      { w: 0.30, mods: [{ id: "machines", type: "machines", h: 0.34 }, { id: "usage", type: "usage", h: 0.36 }, { id: "vitals", type: "vitals", h: 0.30 }] },
    ],
  },
  minimal: {
    v: 4,
    head: 60,
    cols: [
      { w: 0.60, mods: [{ id: "need", type: "need", h: 1 }] },
      { w: 0.40, mods: [{ id: "usage", type: "usage", h: 0.60 }, { id: "clock", type: "clock", h: 0.40 }] },
    ],
  },
};

export function migrateV3(v3) {
  if (!isObj(v3) || !Array.isArray(v3.cols)) return null;
  const copy = {
    head: Number.isFinite(v3.head) && v3.head > 0 ? v3.head : DEFAULT_HEAD,
    cols: v3.cols
      .filter((c) => isObj(c) && Array.isArray(c.mods))
      .map((c) => ({
        w: c.w,
        mods: c.mods.filter((m) => Array.isArray(m) && typeof m[0] === "string").map((m) => [m[0], m[1]]),
      })),
  };
  migrateLayout(copy);
  return {
    v: 4,
    head: copy.head,
    cols: copy.cols.map((c) => ({
      w: Number.isFinite(c.w) && c.w > 0 ? c.w : 1,
      mods: c.mods.map(([type, h]) => ({
        id: type,
        type,
        h: Number.isFinite(h) && h > 0 ? h : 1,
      })),
    })),
  };
}

export function normalize(layout, knownTypes, { dropUnknown = false } = {}) {
  if (!isObj(layout) || !Array.isArray(layout.cols)) return null;
  const head = Number.isFinite(layout.head) && layout.head > 0 ? layout.head : DEFAULT_HEAD;
  const lookup = typeLookup(knownTypes);
  const seenIds = new Set();
  const seenTypes = new Set();
  const taken = new Set(layout.cols.flatMap((c) => (Array.isArray(c?.mods) ? c.mods : []).map((m) => m?.id)));
  const cols = [];
  let total = 0;

  for (const col of layout.cols) {
    if (cols.length >= MAX_COLS || total >= MAX_MODS) break;
    if (!isObj(col) || !Array.isArray(col.mods)) continue;
    const mods = [];
    for (const m of col.mods) {
      if (mods.length >= MAX_MODS_PER_COL || total >= MAX_MODS) break;
      if (!isObj(m) || typeof m.type !== "string" || !ID_RE.test(m.type)) continue;
      if (dropUnknown && lookup.check && !lookup.has(m.type)) continue;
      const man = lookup.manifest(m.type);
      const rawId = typeof m.id === "string" && ID_RE.test(m.id) ? m.id : null;
      const id = man?.kind === "page" ? m.type : rawId === TOP_BAR ? nextId(m.type, taken) : rawId;
      if (!id || seenIds.has(id)) continue;
      if (man && !man.multiple && man.source !== "custom" && seenTypes.has(m.type)) continue;   // an add-on's tile holds what the user put in, and an update may have changed this
      const h = Number.isFinite(m.h) && m.h > 0 ? m.h : 1 / Math.max(1, col.mods.length);
      const entry = { id, type: m.type, h };
      if (isObj(m.opts)) entry.opts = cloneJson(m.opts);
      if (isObj(m.data)) entry.data = cloneJson(m.data);
      seenIds.add(id);
      seenTypes.add(m.type);
      total++;
      mods.push(entry);
    }
    if (!mods.length) continue;
    renorm(mods, "h");
    const w = Number.isFinite(col.w) && col.w > 0 ? col.w : 1 / Math.max(1, layout.cols.length);
    cols.push({ w, mods });
  }

  if (!cols.length) return null;
  renorm(cols, "w");
  return { v: 4, head, cols };
}

export function validate(layout) {
  if (!isObj(layout)) return { ok: false, error: "not an object" };
  if (layout.v !== 4) return { ok: false, error: "bad version" };
  if (!Number.isFinite(layout.head) || layout.head <= 0) return { ok: false, error: "bad head" };
  if (!Array.isArray(layout.cols) || layout.cols.length < 1 || layout.cols.length > MAX_COLS) {
    return { ok: false, error: "cols out of range" };
  }
  const seen = new Set();
  let total = 0;
  let wSum = 0;
  for (const col of layout.cols) {
    if (!isObj(col) || !Number.isFinite(col.w) || col.w <= 0) return { ok: false, error: "bad col width" };
    wSum += col.w;
    if (!Array.isArray(col.mods) || col.mods.length < 1 || col.mods.length > MAX_MODS_PER_COL) {
      return { ok: false, error: "mods out of range" };
    }
    let hSum = 0;
    for (const m of col.mods) {
      if (!isObj(m)) return { ok: false, error: "bad module" };
      if (typeof m.id !== "string" || !ID_RE.test(m.id)) return { ok: false, error: "bad id" };
      if (typeof m.type !== "string" || !ID_RE.test(m.type)) return { ok: false, error: "bad type" };
      if (seen.has(m.id)) return { ok: false, error: "duplicate id" };
      if (!Number.isFinite(m.h) || m.h <= 0) return { ok: false, error: "bad height" };
      if (m.opts !== undefined && !isObj(m.opts)) return { ok: false, error: "bad opts" };
      if (m.data !== undefined && !isObj(m.data)) return { ok: false, error: "bad data" };
      seen.add(m.id);
      total++;
      hSum += m.h;
    }
    if (Math.abs(hSum - 1) > 0.02) return { ok: false, error: "col heights do not sum to 1" };
  }
  if (total > MAX_MODS) return { ok: false, error: "too many modules" };
  if (Math.abs(wSum - 1) > 0.02) return { ok: false, error: "col widths do not sum to 1" };
  if (JSON.stringify(layout).length > MAX_BYTES) return { ok: false, error: "too large" };
  return { ok: true };
}

const TOP_BAR = "head";   // the page's own box: no tile may be called that

function nextId(type, used, preferred) {
  if (typeof preferred === "string" && ID_RE.test(preferred) && !used.has(preferred) && preferred !== TOP_BAR) return preferred;
  if (!used.has(type) && type !== TOP_BAR) return type;
  for (let n = 2; n < 1000; n++) {
    const suffix = "-" + n;
    const base = type.slice(0, 40 - suffix.length);
    const candidate = base + suffix;
    if (!used.has(candidate)) return candidate;
  }
  return null;
}

export function addModule(layout, type, { col, index, id } = {}) {
  const L = cloneLayout(layout);
  if (typeof type !== "string" || !ID_RE.test(type) || !L.cols.length) return L;
  const all = L.cols.flatMap((c) => c.mods);
  if (all.length >= MAX_MODS) return L;
  const ci = col == null ? L.cols.length - 1 : Math.max(0, Math.min(L.cols.length - 1, col));
  const c = L.cols[ci];
  if (c.mods.length >= MAX_MODS_PER_COL) return L;
  const modId = nextId(type, new Set(all.map((m) => m.id)), id);
  if (!modId) return L;
  const n = c.mods.length;
  const share = 1 / (n + 1);
  for (const m of c.mods) m.h *= 1 - share;
  const idx = index == null ? n : Math.max(0, Math.min(n, index));
  c.mods.splice(idx, 0, { id: modId, type, h: share });
  renorm(c.mods, "h");
  return L;
}

const hasKeys = (v) => isObj(v) && Object.keys(v).length > 0;

export function carryContent(prev, next) {
  if (!isObj(next) || !Array.isArray(next.cols)) return next;
  if (!isObj(prev) || !Array.isArray(prev.cols)) return cloneLayout(next);
  const out = cloneLayout(next);
  const byId = new Map();
  const byType = new Map();
  for (const c of prev.cols) {
    if (!isObj(c) || !Array.isArray(c.mods)) continue;
    for (const m of c.mods) {
      if (!isObj(m) || typeof m.id !== "string" || typeof m.type !== "string") continue;
      byId.set(m.id, m);
      let list = byType.get(m.type);
      if (!list) { list = []; byType.set(m.type, list); }
      list.push(m);
    }
  }
  const usedOpts = new Set();
  const usedData = new Set();
  const matched = new Set();
  for (const c of out.cols) {
    for (const m of c.mods) {
      const exact = byId.get(m.id);
      if (exact && exact.type === m.type) {
        matched.add(m);
        usedOpts.add(exact);
        usedData.add(exact);
        if (!hasKeys(m.opts) && hasKeys(exact.opts)) m.opts = cloneJson(exact.opts);
        if (!hasKeys(m.data) && hasKeys(exact.data)) m.data = cloneJson(exact.data);
      }
    }
  }
  for (const c of out.cols) {
    for (const m of c.mods) {
      if (matched.has(m)) continue;
      const list = byType.get(m.type) || [];
      if (!hasKeys(m.opts)) {
        const p = list.find((item) => !usedOpts.has(item) && hasKeys(item.opts));
        if (p) { m.opts = cloneJson(p.opts); usedOpts.add(p); }
      }
      if (!hasKeys(m.data)) {
        const p = list.find((item) => !usedData.has(item) && hasKeys(item.data));
        if (p) { m.data = cloneJson(p.data); usedData.add(p); }
      }
    }
  }
  return out;
}

export function restoreNeedHeight(h, strip, fallback = 0.30) {
  const floor = Number.isFinite(strip) && strip > 0 ? strip + 0.01 : 0.12;
  return Number.isFinite(h) && h > floor && h < 0.6 ? h : fallback;
}

export function canFitInColumn(layout, colIndex, type, { availH, gap = 22, minHOf, moveId = null } = {}) {
  if (!isObj(layout) || !Array.isArray(layout.cols) || colIndex < 0 || colIndex >= layout.cols.length) {
    return { ok: false, reason: "bad_col" };
  }
  if (moveId) {
    const fromCol = layout.cols.findIndex((c) => Array.isArray(c.mods) && c.mods.some((m) => m.id === moveId));
    if (fromCol === colIndex) return { ok: true };
  } else {
    const total = layout.cols.reduce((a, c) => a + (Array.isArray(c.mods) ? c.mods.length : 0), 0);
    if (total >= MAX_MODS) return { ok: false, reason: "max_mods" };
  }
  const col = layout.cols[colIndex];
  if (col.mods.length >= MAX_MODS_PER_COL) return { ok: false, reason: "col_full" };
  if (Number.isFinite(availH) && availH > 0 && typeof minHOf === "function") {
    const req = col.mods.reduce((s, m) => s + minHOf(m.type), 0) + minHOf(type) + gap * col.mods.length;
    if (req > availH) return { ok: false, reason: "no_room" };
  }
  return { ok: true };
}

export function pickBestColumn(layout, type, { availH, gap = 22, minHOf } = {}) {
  if (!isObj(layout) || !Array.isArray(layout.cols) || !layout.cols.length) {
    return { col: -1, ok: false, reason: "bad_col" };
  }
  const total = layout.cols.reduce((a, c) => a + (Array.isArray(c.mods) ? c.mods.length : 0), 0);
  if (total >= MAX_MODS) return { col: -1, ok: false, reason: "max_mods" };
  let bestCi = -1;
  let bestFree = -Infinity;
  let bestCount = Infinity;
  let allFull = true;
  for (let ci = 0; ci < layout.cols.length; ci++) {
    const fit = canFitInColumn(layout, ci, type, { availH, gap, minHOf });
    if (!fit.ok) {
      if (fit.reason !== "col_full") allFull = false;
      continue;
    }
    const col = layout.cols[ci];
    const used = col.mods.length
      ? col.mods.reduce((s, m) => s + (typeof minHOf === "function" ? minHOf(m.type) : 64), 0) + gap * (col.mods.length - 1)
      : 0;
    const free = (Number.isFinite(availH) && availH > 0 ? availH : 10000) - used;
    if (free > bestFree || (free === bestFree && col.mods.length < bestCount)) {
      bestCi = ci;
      bestFree = free;
      bestCount = col.mods.length;
    }
  }
  if (bestCi >= 0) return { col: bestCi, ok: true };
  return { col: -1, ok: false, reason: allFull ? "col_full" : "no_room" };
}

export function removeModule(layout, id, { keepEmpty = false } = {}) {
  const L = cloneLayout(layout);
  const total = L.cols.reduce((a, c) => a + c.mods.length, 0);
  if (total <= 1) return L;
  for (let ci = 0; ci < L.cols.length; ci++) {
    const c = L.cols[ci];
    const mi = c.mods.findIndex((m) => m.id === id);
    if (mi < 0) continue;
    c.mods.splice(mi, 1);
    if (c.mods.length === 0 && !keepEmpty && L.cols.length > 1) {
      L.cols.splice(ci, 1);
      renorm(L.cols, "w");
    } else if (c.mods.length > 0) {
      renorm(c.mods, "h");
    }
    break;
  }
  return L;
}

export function moveModule(layout, id, col, index, { keepEmpty = false } = {}) {
  const L = cloneLayout(layout);
  if (!L.cols.length) return L;
  let fromCol = -1;
  let fromIdx = -1;
  for (let ci = 0; ci < L.cols.length; ci++) {
    const mi = L.cols[ci].mods.findIndex((m) => m.id === id);
    if (mi >= 0) {
      fromCol = ci;
      fromIdx = mi;
      break;
    }
  }
  if (fromCol < 0) return L;
  const toCol = Math.max(0, Math.min(L.cols.length - 1, col ?? fromCol));
  if (toCol === fromCol) {
    const c = L.cols[fromCol];
    const [m] = c.mods.splice(fromIdx, 1);
    const idx = index == null ? c.mods.length : Math.max(0, Math.min(c.mods.length, index));
    c.mods.splice(idx, 0, m);
    return L;
  }
  const dest = L.cols[toCol];
  if (dest.mods.length >= MAX_MODS_PER_COL) return L;
  const [m] = L.cols[fromCol].mods.splice(fromIdx, 1);
  const n = dest.mods.length;
  const share = 1 / (n + 1);
  for (const item of dest.mods) item.h *= 1 - share;
  m.h = share;
  const idx = index == null ? n : Math.max(0, Math.min(n, index));
  dest.mods.splice(idx, 0, m);
  renorm(dest.mods, "h");
  if (L.cols[fromCol].mods.length === 0 && !keepEmpty && L.cols.length > 1) {
    L.cols.splice(fromCol, 1);
    renorm(L.cols, "w");
  } else if (L.cols[fromCol].mods.length > 0) {
    renorm(L.cols[fromCol].mods, "h");
  }
  return L;
}

// Where a pointer at height y drops among a column's module rects. The dragged module is left out, so the index is what moveModule expects.
export function dropSlot(rects, y, dragId) {
  if (!rects.length) return { index: 0, lineY: null, empty: true };
  const others = rects.filter((r) => r.id !== dragId);
  const i = others.findIndex((r) => y < r.y + r.h / 2);
  if (i >= 0) return { index: i, lineY: others[i].y - 6 };
  const last = others.at(-1);
  return { index: others.length, lineY: last ? last.y + last.h + 4 : rects[0].y - 6 };
}

export function hitDropZone(colRects, x, y, { dragId = null, gap = 22, edge = 12, gapPad = 4 } = {}) {
  if (!Array.isArray(colRects) || !colRects.length) return null;
  const first = colRects[0];
  const last = colRects[colRects.length - 1];
  if (y < first.y - 16 || y > first.y + first.h + 20) return null;
  if (x >= first.x - gap - 10 && x <= first.x + edge) {
    return { kind: "new-col", at: 0, lineX: Math.max(4, first.x - gap / 2 - 2), y: first.y, h: first.h };
  }
  if (x >= last.x + last.w - edge && x <= last.x + last.w + gap) {
    return { kind: "new-col", at: colRects.length, lineX: last.x + last.w + gap / 2 - 2, y: last.y, h: last.h };
  }
  for (let i = 0; i < colRects.length - 1; i++) {
    const gapLeft = colRects[i].x + colRects[i].w;
    const gapRight = colRects[i + 1].x;
    if (x >= gapLeft - gapPad && x <= gapRight + gapPad) {
      return { kind: "new-col", at: i + 1, lineX: (gapLeft + gapRight) / 2 - 2, y: colRects[i].y, h: colRects[i].h };
    }
  }
  const col = colRects.find((c) => x >= c.x && x <= c.x + c.w);
  if (!col) return null;
  return { kind: "slot", col: col.ci, ...dropSlot(col.mods, y, dragId), x: col.x, w: col.w };
}

export function insertColumn(layout, at, { width, minW = 0.16 } = {}) {
  const L = cloneLayout(layout);
  if (L.cols.length >= MAX_COLS) return L;
  const n = L.cols.length;
  const pos = at == null ? n : Math.max(0, Math.min(n, at));
  const share = Number.isFinite(width) && width > 0 && width < 1 ? width : Math.min(0.28, 1 / (n + 1));
  const surpluses = L.cols.map((c) => Math.max(0, c.w - minW));
  const surplusSum = surpluses.reduce((a, b) => a + b, 0);
  if (surplusSum >= share && surplusSum > 0) {
    for (let i = 0; i < L.cols.length; i++) L.cols[i].w -= share * (surpluses[i] / surplusSum);
  } else {
    for (const c of L.cols) c.w *= 1 - share;
  }
  L.cols.splice(pos, 0, { w: share, mods: [] });
  renorm(L.cols, "w");
  return L;
}

export function addColumn(layout, opts) {
  if (opts === undefined) {
    const n = Array.isArray(layout?.cols) ? layout.cols.length : 0;
    return insertColumn(layout, n, { width: 1 / (n + 1) });
  }
  return insertColumn(layout, layout?.cols?.length, opts);
}

export function moveModuleToNewColumn(layout, id, at, { keepEmpty = false, minW = 0.16 } = {}) {
  if (!isObj(layout) || !Array.isArray(layout.cols) || layout.cols.length >= MAX_COLS) return cloneLayout(layout);
  const ci = layout.cols.findIndex((c) => Array.isArray(c.mods) && c.mods.some((m) => m.id === id));
  if (ci < 0) return cloneLayout(layout);
  const pos = Math.max(0, Math.min(layout.cols.length, at ?? layout.cols.length));
  // alone in its column and dropped on its own edge: it is already there
  if (layout.cols[ci].mods.length === 1 && (pos === ci || pos === ci + 1)) return cloneLayout(layout);
  const withCol = insertColumn(layout, pos, { minW });
  return moveModule(withCol, id, pos, 0, { keepEmpty });
}

export function addModuleToNewColumn(layout, type, at, { id, minW = 0.16 } = {}) {
  if (!isObj(layout) || !Array.isArray(layout.cols) || layout.cols.length >= MAX_COLS) return cloneLayout(layout);
  if (typeof type !== "string" || !ID_RE.test(type)) return cloneLayout(layout);
  const total = layout.cols.reduce((a, c) => a + (Array.isArray(c.mods) ? c.mods.length : 0), 0);
  if (total >= MAX_MODS) return cloneLayout(layout);
  const pos = Math.max(0, Math.min(layout.cols.length, at ?? layout.cols.length));
  const withCol = insertColumn(layout, pos, { minW });
  return addModule(withCol, type, { col: pos, index: 0, id });
}

export function mergeTarget(layout, col, { availH, gap = 22, minHOf } = {}) {
  if (!isObj(layout) || !Array.isArray(layout.cols) || layout.cols.length <= 1 || col < 0 || col >= layout.cols.length) {
    return { dir: null, target: null, reason: "only_col" };
  }
  const removed = layout.cols[col];
  if (!removed.mods.length) return { dir: "remove", target: null };
  const fits = (ti) => {
    const dest = layout.cols[ti];
    if (!dest) return { ok: false };
    if (dest.mods.length + removed.mods.length > MAX_MODS_PER_COL) return { ok: false, reason: "col_full" };
    if (Number.isFinite(availH) && availH > 0 && typeof minHOf === "function") {
      const merged = [...dest.mods, ...removed.mods];
      const req = merged.reduce((s, m) => s + minHOf(m.type), 0) + gap * Math.max(0, merged.length - 1);
      if (req > availH) return { ok: false, reason: "no_room" };
    }
    return { ok: true };
  };
  const l = col > 0 ? fits(col - 1) : { ok: false };
  if (l.ok) return { dir: "left", target: col - 1 };
  const r = col < layout.cols.length - 1 ? fits(col + 1) : { ok: false };
  if (r.ok) return { dir: "right", target: col + 1 };
  return { dir: null, target: null, reason: l.reason === "no_room" || r.reason === "no_room" ? "no_room" : "col_full" };
}

export function removeColumn(layout, col, opts) {
  const L = cloneLayout(layout);
  const mt = mergeTarget(L, col, opts);
  if (!mt.dir) return L;
  if (mt.target !== null) {
    L.cols[mt.target].mods.push(...L.cols[col].mods);
    renorm(L.cols[mt.target].mods, "h");
  }
  L.cols.splice(col, 1);
  renorm(L.cols, "w");
  return L;
}

function stripData(layout) {
  const out = cloneLayout(layout);
  for (const c of out.cols) {
    for (const m of c.mods) delete m.data;
  }
  return out;
}

export function exportLayout(layout) {
  const clean = normalize(layout);
  return clean ? JSON.stringify(stripData(clean), null, 2) : "";
}

export function importLayout(text, knownTypes) {
  if (typeof text !== "string" || !text.length || text.length > MAX_BYTES) return null;
  let raw;
  try {
    raw = JSON.parse(text);
  } catch {
    return null;
  }
  if (!isObj(raw) || raw.v !== 4 || !Array.isArray(raw.cols)) return null;
  const clean = normalize(raw, knownTypes);
  if (!clean) return null;
  return stripData(clean);
}
