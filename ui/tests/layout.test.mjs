import test from "node:test";
import assert from "node:assert";
import {
  PRESETS,
  migrateV3,
  normalize,
  validate,
  addModule,
  removeModule,
  moveModule,
  addColumn,
  removeColumn,
  exportLayout,
  importLayout,
  dropSlot,
  carryContent,
  restoreNeedHeight,
  canFitInColumn,
  pickBestColumn,
  mergeTarget,
  insertColumn,
  moveModuleToNewColumn,
  addModuleToNewColumn,
  hitDropZone,
} from "../layout.js";

const RECTS = [{ id: "a", y: 0, h: 100 }, { id: "b", y: 110, h: 100 }, { id: "c", y: 220, h: 100 }];

test("dropping a between b and c in the same column gives b, a, c", () => {
  const L = { v: 4, head: 60, cols: [{ w: 1, mods: RECTS.map((r) => ({ id: r.id, type: r.id, h: 1 / 3 })) }] };
  const { index } = dropSlot(RECTS, 215, "a");
  assert.deepStrictEqual(moveModule(L, "a", 0, index).cols[0].mods.map((m) => m.id), ["b", "a", "c"]);
});

test("dropSlot handles another column, the bottom, a lone module and an empty column", () => {
  assert.strictEqual(dropSlot(RECTS, 215).index, 2);
  assert.deepStrictEqual(dropSlot(RECTS, 999, "a"), { index: 2, lineY: 324 });
  assert.deepStrictEqual(dropSlot([RECTS[0]], 10, "a"), { index: 0, lineY: -6 });
  assert.strictEqual(dropSlot([], 10, "a").empty, true);
});

const TYPES = new Map([
  ["need", { id: "need", kind: "page", multiple: false }],
  ["resume", { id: "resume", kind: "page", multiple: false }],
  ["brain", { id: "brain", kind: "page", multiple: false }],
  ["vitals", { id: "vitals", kind: "page", multiple: false }],
  ["todo", { id: "todo", kind: "page", multiple: false }],
  ["usage", { id: "usage", kind: "frame", multiple: false }],
  ["clock", { id: "clock", kind: "frame", multiple: true }],
  ["agents", { id: "agents", kind: "frame", multiple: false }],
  ["activity", { id: "activity", kind: "frame", multiple: false }],
  ["git", { id: "git", kind: "frame", multiple: false }],
  ["machines", { id: "machines", kind: "frame", multiple: false }],
]);

test("presets_are_valid_and_match_spec", () => {
  for (const [k, p] of Object.entries(PRESETS)) {
    assert.deepStrictEqual(validate(p), { ok: true }, k);
  }
  assert.deepStrictEqual(
    PRESETS.default.cols.map((c) => [c.w, c.mods.map((m) => [m.id, m.h])]),
    [
      [0.28, [["need", 0.30], ["resume", 0.70]]],
      [0.48, [["brain", 1]]],
      [0.24, [["usage", 0.60], ["clock", 0.40]]],
    ],
  );
  assert.deepStrictEqual(
    PRESETS.focus.cols.map((c) => c.mods.map((m) => m.type)),
    [["need", "resume"], ["brain"]],
  );
  assert.deepStrictEqual(
    PRESETS.ops.cols.map((c) => c.mods.map((m) => m.type)),
    [["need", "agents"], ["activity", "git"], ["machines", "usage", "vitals"]],
  );
  assert.deepStrictEqual(
    PRESETS.minimal.cols.map((c) => c.mods.map((m) => m.type)),
    [["need"], ["usage", "clock"]],
  );
});

test("migrateV3_converts_pairs_merges_now_and_never_mutates", () => {
  const v3 = {
    head: 60,
    cols: [
      { w: 0.28, mods: [["need", 0.3], ["resume", 0.7]] },
      { w: 0.48, mods: [["brain", 1]] },
      { w: 0.24, mods: [["now", 0.26], ["todo", 0.27], ["usage", 0.30], ["music", 0.17]] },
    ],
  };
  const snap = JSON.stringify(v3);
  const v4 = migrateV3(v3);
  assert.strictEqual(JSON.stringify(v3), snap);
  assert.strictEqual(v4.v, 4);
  assert.deepStrictEqual(v4.cols[2].mods.map((m) => m.id), ["todo", "usage", "music"]);
  assert.ok(Math.abs(v4.cols[2].mods[0].h - 0.53) < 1e-9);
  assert.strictEqual(migrateV3(null), null);
});

test("normalize_drops_unknowns_with_dropUnknown_dupes_empty_cols_renorms_and_enforces_limits", () => {
  const raw = {
    v: 4,
    head: 60,
    cols: [
      { w: 2, mods: [{ id: "need", type: "need", h: 1 }, { id: "need-2", type: "need", h: 1 }, { id: "bogus", type: "bogus", h: 1 }] },
      { w: 1, mods: [{ id: "bogus2", type: "nope", h: 1 }] },
      { w: 2, mods: [{ id: "clock", type: "clock", h: 3 }, { id: "clock", type: "clock", h: 1 }, { id: "clock-2", type: "clock", h: 1 }] },
    ],
  };
  const snap = JSON.stringify(raw);
  const out = normalize(raw, TYPES, { dropUnknown: true });
  assert.strictEqual(JSON.stringify(raw), snap);
  assert.strictEqual(out.cols.length, 2);
  assert.ok(Math.abs(out.cols[0].w - 0.5) < 1e-9);
  assert.ok(Math.abs(out.cols[1].w - 0.5) < 1e-9);
  assert.deepStrictEqual(out.cols[0].mods.map((m) => m.id), ["need"]);
  assert.deepStrictEqual(out.cols[1].mods.map((m) => m.id), ["clock", "clock-2"]);
  assert.ok(Math.abs(out.cols[1].mods[0].h - 0.75) < 1e-9);
  assert.ok(Math.abs(out.cols[1].mods[1].h - 0.25) < 1e-9);
  assert.strictEqual(normalize({ v: 4, cols: [{ w: 1, mods: [{ id: "nope", type: "nope", h: 1 }] }] }, TYPES, { dropUnknown: true }), null);

  // Cap of 16 modules across at most 6 columns
  const manyCols = Array.from({ length: 7 }, (_, ci) => ({
    w: 1,
    mods: Array.from({ length: 4 }, (_, mi) => ({ id: `c-${ci}-${mi}`, type: "clock", h: 1 })),
  }));
  const capped = normalize({ v: 4, cols: manyCols }, TYPES);
  assert.ok(capped.cols.length <= 6);
  const total = capped.cols.reduce((a, c) => a + c.mods.length, 0);
  assert.strictEqual(total, 16);
});

test("normalize_keeps_unknown_types_by_default_and_drops_bad_ids_or_types", () => {
  const raw = {
    v: 4,
    head: 60,
    cols: [
      {
        w: 1,
        mods: [
          { id: "need", type: "need", h: 0.4 },
          { id: "weather-1", type: "weather", h: 0.6, opts: { city: "Lisbon" }, data: { temp: 22 } },
          { id: "bad id!", type: "weather", h: 0.5 },
          { id: "bad-type", type: "nope!", h: 0.5 },
          { id: "weather-1", type: "weather", h: 0.5 },
        ],
      },
    ],
  };
  const out = normalize(raw, TYPES);
  assert.strictEqual(out.cols.length, 1);
  assert.deepStrictEqual(out.cols[0].mods, [
    { id: "need", type: "need", h: 0.4 },
    { id: "weather-1", type: "weather", h: 0.6, opts: { city: "Lisbon" }, data: { temp: 22 } },
  ]);
  const dropped = normalize(raw, TYPES, { dropUnknown: true });
  assert.deepStrictEqual(dropped.cols[0].mods, [{ id: "need", type: "need", h: 1 }]);
});

test("migrateV3_with_dropUnknown_drops_removed_modules", () => {
  const v3 = {
    head: 60,
    cols: [{ w: 1, mods: [["need", 0.5], ["old-removed", 0.5]] }],
  };
  const v4 = normalize(migrateV3(v3), TYPES, { dropUnknown: true });
  assert.deepStrictEqual(v4.cols[0].mods, [{ id: "need", type: "need", h: 1 }]);
});

test("add_remove_move_module_are_immutable_and_keep_shares_normalized", () => {
  const base = PRESETS.minimal;
  const snap = JSON.stringify(base);
  const a1 = addModule(base, "clock", { col: 1, index: 1 });
  assert.strictEqual(JSON.stringify(base), snap);
  assert.deepStrictEqual(a1.cols[1].mods.map((m) => m.id), ["usage", "clock-2", "clock"]);
  const hSum = a1.cols[1].mods.reduce((s, m) => s + m.h, 0);
  assert.ok(Math.abs(hSum - 1) < 1e-9);
  assert.ok(Math.abs(a1.cols[1].mods[1].h - 1 / 3) < 1e-9);

  const a2 = addModule(a1, "clock", { col: 1 });
  assert.strictEqual(a2.cols[1].mods[3].id, "clock-3");

  const moved = moveModule(a1, "clock-2", 0, 0);
  assert.deepStrictEqual(moved.cols[0].mods.map((m) => m.id), ["clock-2", "need"]);
  assert.deepStrictEqual(moved.cols[1].mods.map((m) => m.id), ["usage", "clock"]);

  const emptied = moveModule(base, "need", 1, 0);
  assert.strictEqual(emptied.cols.length, 1);
  assert.strictEqual(emptied.cols[0].w, 1);
  assert.deepStrictEqual(emptied.cols[0].mods.map((m) => m.id), ["need", "usage", "clock"]);

  const rm = removeModule(base, "need");
  assert.strictEqual(rm.cols.length, 1);
  assert.deepStrictEqual(rm.cols[0].mods.map((m) => m.id), ["usage", "clock"]);
  // Refuses removing last module
  const single = { v: 4, head: 60, cols: [{ w: 1, mods: [{ id: "need", type: "need", h: 1 }] }] };
  assert.strictEqual(removeModule(single, "need").cols[0].mods.length, 1);
});

test("addColumn_and_removeColumn_behaviour", () => {
  const withCol = addColumn(PRESETS.minimal);
  assert.strictEqual(withCol.cols.length, 3);
  assert.deepStrictEqual(withCol.cols[2].mods, []);
  assert.ok(Math.abs(withCol.cols[2].w - 1 / 3) < 1e-9);

  const rmEmpty = removeColumn(withCol, 2);
  assert.strictEqual(rmEmpty.cols.length, 2);
  assert.ok(Math.abs(rmEmpty.cols.reduce((s, c) => s + c.w, 0) - 1) < 1e-9);

  const rmMerged = removeColumn(PRESETS.minimal, 1);
  assert.strictEqual(rmMerged.cols.length, 1);
  assert.deepStrictEqual(rmMerged.cols[0].mods.map((m) => m.id), ["need", "usage", "clock"]);
  assert.strictEqual(rmMerged.cols[0].w, 1);
});

test("export_and_import_strip_data_and_reject_bad_input", () => {
  const L = {
    v: 4,
    head: 60,
    cols: [
      { w: 1, mods: [{ id: "clock", type: "clock", h: 1, opts: { seconds: true }, data: { secret: 42 }, extra: "drop" }] },
    ],
  };
  const json = exportLayout(L);
  assert.ok(!json.includes("secret"));
  const imp = importLayout(json, TYPES);
  assert.deepStrictEqual(imp.cols[0].mods[0], { id: "clock", type: "clock", h: 1, opts: { seconds: true } });

  assert.strictEqual(importLayout("not json", TYPES), null);
  assert.strictEqual(importLayout(JSON.stringify({ v: 3, cols: [] }), TYPES), null);
  assert.deepStrictEqual(
    importLayout(JSON.stringify({ v: 4, cols: [{ w: 1, mods: [{ id: "x", type: "unknown", h: 1, opts: { a: 1 }, data: { secret: 1 } }] }] }), TYPES),
    { v: 4, head: 60, cols: [{ w: 1, mods: [{ id: "x", type: "unknown", h: 1, opts: { a: 1 } }] }] },
  );
  assert.strictEqual(importLayout("x".repeat(70000), TYPES), null);
});

test("carryContent_preserves_data_and_opts_without_mutating_or_stealing", () => {
  const prev = {
    v: 4,
    head: 60,
    cols: [
      {
        w: 0.5,
        mods: [
          { id: "notes", type: "notes", h: 0.5, opts: { size: "large" }, data: { text: "keep me" } },
          { id: "clock", type: "clock", h: 0.5, opts: { zones: "UTC" } },
        ],
      },
      {
        w: 0.5,
        mods: [
          { id: "feed-2", type: "feed", h: 1, opts: { url: "http://127.0.0.1:9000/a" }, data: { cached: 1 } },
        ],
      },
    ],
  };
  const next = {
    v: 4,
    head: 60,
    cols: [
      {
        w: 1,
        mods: [
          { id: "notes-2", type: "notes", h: 0.25 },
          { id: "clock", type: "clock", h: 0.25 },
          { id: "clock-2", type: "clock", h: 0.25 },
          { id: "feed", type: "feed", h: 0.25, opts: { url: "http://127.0.0.1:9000/imported" } },
        ],
      },
    ],
  };
  const snapPrev = JSON.stringify(prev);
  const snapNext = JSON.stringify(next);
  const out = carryContent(prev, next);
  assert.strictEqual(JSON.stringify(prev), snapPrev);
  assert.strictEqual(JSON.stringify(next), snapNext);
  const mods = out.cols[0].mods;
  assert.deepStrictEqual(mods[0].opts, { size: "large" });
  assert.deepStrictEqual(mods[0].data, { text: "keep me" });
  assert.deepStrictEqual(mods[1].opts, { zones: "UTC" });
  assert.strictEqual(mods[2].opts, undefined);
  assert.deepStrictEqual(mods[3].opts, { url: "http://127.0.0.1:9000/imported" });
  assert.deepStrictEqual(mods[3].data, { cached: 1 });
});

test("restoreNeedHeight_rejects_strip_share_and_restores_user_height", () => {
  assert.strictEqual(restoreNeedHeight(0.08, 0.08), 0.30);
  assert.strictEqual(restoreNeedHeight(0.085, 0.08), 0.30);
  assert.strictEqual(restoreNeedHeight(0.42, 0.08), 0.42);
  assert.strictEqual(restoreNeedHeight(0.70, 0.08), 0.30);
  assert.strictEqual(restoreNeedHeight(null, 0.08), 0.30);
  assert.strictEqual(restoreNeedHeight(0.08, 0.08, null), null);
});

test("canFitInColumn_and_pickBestColumn_respect_min_h_and_caps", () => {
  const minHOf = (t) => ({ need: 150, usage: 150, clock: 100, notes: 100 }[t] || 64);
  const L = {
    v: 4,
    head: 60,
    cols: [
      { w: 0.4, mods: [{ id: "need", type: "need", h: 0.5 }, { id: "usage", type: "usage", h: 0.5 }] },
      { w: 0.3, mods: [{ id: "clock", type: "clock", h: 1 }] },
      { w: 0.3, mods: [] },
    ],
  };
  assert.deepStrictEqual(pickBestColumn(L, "notes", { availH: 500, gap: 22, minHOf }), { col: 2, ok: true });
  const twoCols = { v: 4, head: 60, cols: L.cols.slice(0, 2) };
  assert.deepStrictEqual(pickBestColumn(twoCols, "notes", { availH: 500, gap: 22, minHOf }), { col: 1, ok: true });
  assert.deepStrictEqual(canFitInColumn(twoCols, 0, "usage", { availH: 400, gap: 22, minHOf }), { ok: false, reason: "no_room" });
  assert.deepStrictEqual(canFitInColumn(twoCols, 0, "need", { availH: 400, gap: 22, minHOf, moveId: "need" }), { ok: true });

  const fullCol = {
    v: 4,
    head: 60,
    cols: [{ w: 1, mods: Array.from({ length: 8 }, (_, i) => ({ id: `c${i}`, type: "clock", h: 1 / 8 })) }],
  };
  assert.deepStrictEqual(canFitInColumn(fullCol, 0, "notes", { availH: 2000, gap: 22, minHOf }), { ok: false, reason: "col_full" });

  const maxed = {
    v: 4,
    head: 60,
    cols: [
      { w: 0.5, mods: Array.from({ length: 8 }, (_, i) => ({ id: `a${i}`, type: "clock", h: 1 / 8 })) },
      { w: 0.5, mods: Array.from({ length: 8 }, (_, i) => ({ id: `b${i}`, type: "clock", h: 1 / 8 })) },
    ],
  };
  assert.deepStrictEqual(pickBestColumn(maxed, "notes", { availH: 2000, gap: 22, minHOf }), { col: -1, ok: false, reason: "max_mods" });
});

test("keepEmpty_keeps_empty_column_until_normalize", () => {
  const L = PRESETS.minimal;
  const rm = removeModule(L, "need", { keepEmpty: true });
  assert.strictEqual(rm.cols.length, 2);
  assert.deepStrictEqual(rm.cols[0].mods, []);
  const mv = moveModule(L, "need", 1, 0, { keepEmpty: true });
  assert.strictEqual(mv.cols.length, 2);
  assert.deepStrictEqual(mv.cols[0].mods, []);
  assert.strictEqual(normalize(mv, TYPES).cols.length, 1);
});

test("insertColumn_moveModuleToNewColumn_and_addModuleToNewColumn", () => {
  const base = { v: 4, head: 60, cols: [{ w: 0.70, mods: [{ id: "need", type: "need", h: 1 }] }, { w: 0.30, mods: [{ id: "clock", type: "clock", h: 1 }] }] };
  const ins = insertColumn(base, 1, { minW: 0.16 });
  assert.strictEqual(ins.cols.length, 3);
  assert.deepStrictEqual(ins.cols[1].mods, []);
  assert.ok(ins.cols[1].w > 0.20 && ins.cols[1].w < 0.29);
  assert.ok(ins.cols[0].w < 0.70 && ins.cols[2].w > 0.20, "surplus taken from wider column");

  const moved = moveModuleToNewColumn(base, "need", 2, { keepEmpty: true });
  assert.strictEqual(moved.cols.length, 3);
  assert.deepStrictEqual(moved.cols[0].mods, []);
  assert.deepStrictEqual(moved.cols[2].mods.map((m) => m.id), ["need"]);

  const added = addModuleToNewColumn(base, "notes", 0);
  assert.strictEqual(added.cols.length, 3);
  assert.deepStrictEqual(added.cols[0].mods.map((m) => m.id), ["notes"]);
});

test("moveModuleToNewColumn leaves a lone module dropped on its own edge alone", () => {
  const base = { v: 4, head: 60, cols: [{ w: 0.3, mods: [{ id: "need", type: "need", h: 1 }] }, { w: 0.7, mods: [{ id: "clock", type: "clock", h: 1 }] }] };
  for (const at of [0, 1]) assert.deepStrictEqual(moveModuleToNewColumn(base, "need", at, { keepEmpty: true }), base);
  for (const at of [1, 2]) assert.deepStrictEqual(moveModuleToNewColumn(base, "clock", at, { keepEmpty: true }), base);
});

test("mergeTarget_and_removeColumn_respect_room_and_capacity", () => {
  const minHOf = (t) => ({ need: 150, usage: 150, clock: 100 }[t] || 64);
  const L = {
    v: 4,
    head: 60,
    cols: [
      { w: 0.34, mods: [{ id: "need", type: "need", h: 0.5 }, { id: "usage", type: "usage", h: 0.5 }] },
      { w: 0.33, mods: [{ id: "clock", type: "clock", h: 1 }] },
      { w: 0.33, mods: [] },
    ],
  };
  assert.deepStrictEqual(mergeTarget(L, 2, { availH: 500, gap: 22, minHOf }), { dir: "remove", target: null });
  assert.deepStrictEqual(mergeTarget(L, 1, { availH: 500, gap: 22, minHOf }), { dir: "left", target: 0 });
  assert.deepStrictEqual(mergeTarget(L, 1, { availH: 400, gap: 22, minHOf }), { dir: "right", target: 2 });
  const two = { v: 4, head: 60, cols: L.cols.slice(0, 2) };
  assert.deepStrictEqual(mergeTarget(two, 1, { availH: 400, gap: 22, minHOf }), { dir: null, target: null, reason: "no_room" });
  assert.strictEqual(removeColumn(two, 1, { availH: 400, gap: 22, minHOf }).cols.length, 2);
});

test("hitDropZone_detects_edges_gaps_and_slots", () => {
  const colRects = [
    { ci: 0, x: 22, y: 110, w: 300, h: 600, mods: [{ id: "a", y: 110, h: 280 }, { id: "b", y: 412, h: 298 }] },
    { ci: 1, x: 344, y: 110, w: 300, h: 600, mods: [] },
  ];
  assert.deepStrictEqual(hitDropZone(colRects, 20, 200), { kind: "new-col", at: 0, lineX: 9, y: 110, h: 600 });
  assert.deepStrictEqual(hitDropZone(colRects, 650, 200), { kind: "new-col", at: 2, lineX: 653, y: 110, h: 600 });
  assert.deepStrictEqual(hitDropZone(colRects, 333, 200), { kind: "new-col", at: 1, lineX: 331, y: 110, h: 600 });
  const slot0 = hitDropZone(colRects, 150, 600, { dragId: "a" });
  assert.strictEqual(slot0.kind, "slot");
  assert.strictEqual(slot0.col, 0);
  assert.strictEqual(slot0.index, 1);
  const slot1 = hitDropZone(colRects, 450, 200);
  assert.strictEqual(slot1.kind, "slot");
  assert.strictEqual(slot1.col, 1);
  assert.strictEqual(slot1.empty, true);
  assert.strictEqual(hitDropZone(colRects, 150, 20), null);
});

test("no_tile_may_take_the_top_bars_name", () => {
  const L = normalize({ v: 4, cols: [{ w: 1, mods: [{ id: "head", type: "weather", h: 1, data: { n: 1 } }] }] }, TYPES);
  assert.deepStrictEqual(L.cols[0].mods, [{ id: "weather", type: "weather", h: 1, data: { n: 1 } }]);
  const added = addModule(L, "head", { col: 0 });
  assert.strictEqual(added.cols[0].mods[1].id, "head-2");
  // and it gets one that no other tile has: that tile's settings are found by it
  const two = normalize({ v: 4, cols: [{ w: 1, mods: [{ id: "head", type: "head", h: 1, data: { n: 1 } }, { id: "head-2", type: "head", h: 1, data: { n: 2 } }] }] });
  assert.deepStrictEqual(two.cols[0].mods.map((m) => [m.id, m.data.n]), [["head-3", 1], ["head-2", 2]]);
});

test("an update that allows an add-on only once keeps the tiles that are there, with what they hold", () => {
  const reg = new Map([["memo", { id: "memo", kind: "frame", source: "custom", multiple: false }], ["agents", { id: "agents", kind: "frame", source: "builtin", multiple: false }]]);
  const two = (type) => ({ v: 4, cols: [{ w: 1, mods: [{ id: type, type, h: 0.5 }, { id: type + "-2", type, h: 0.5, data: { text: "mine" } }] }] });
  const ids = (l) => l.cols.flatMap((c) => c.mods.map((m) => m.id));
  assert.deepEqual(ids(normalize(two("memo"), reg)), ["memo", "memo-2"]);
  assert.deepEqual(ids(normalize(two("agents"), reg)), ["agents"]);
});
