import test from "node:test";
import assert from "node:assert";
import { createSettingsWatch, createSettingsSaver } from "../settings-watch.js";

function rig(extra = {}) {
  const t = { now: 0, reads: 0, applied: [] };
  const w = createSettingsWatch({
    read: extra.read || (async () => { t.reads++; return { bg_opacity: 0.3 }; }),
    apply: (s) => t.applied.push(s), now: () => t.now });
  return { t, w };
}

// The page may have rested for hours between reading the settings and the first state it hears.
test("the_first_rev_reads_too", async () => {
  const { t, w } = rig(); await w.seen(1); await w.seen(1);
  assert.strictEqual(t.reads, 1);
});
test("a_new_rev_reads_and_applies_once", async () => {
  const { t, w } = rig(); await w.seen(1); await w.seen(2); await w.seen(2);
  assert.strictEqual(t.reads, 2);
  assert.deepStrictEqual(t.applied, [{ bg_opacity: 0.3 }, { bg_opacity: 0.3 }]);
});
test("ignores_revs_while_editing", async () => {
  const { t, w } = rig(); w.editing(); await w.seen(1);
  t.now = 500; await w.seen(2);
  assert.strictEqual(t.applied.length, 0);
  t.now = 1600; await w.seen(2);
  assert.strictEqual(t.applied.length, 1);
});
test("one_read_in_flight", async () => {
  let reads = 0, release;
  const { w } = rig({ read: () => { reads++; return reads > 1 ? Promise.resolve({}) : new Promise((r) => { release = () => r({}); }); } });
  const a = w.seen(2); const b = w.seen(3);
  assert.strictEqual(reads, 1);
  release(); await a; await b;
  await w.seen(3);
  assert.strictEqual(reads, 2);
});
test("edit_during_read_defers_apply", async () => {
  let reads = 0, release, now = 0; const applied = [];
  const w = createSettingsWatch({
    read: () => { reads++; return reads > 1 ? Promise.resolve({ n: 2 }) : new Promise((r) => { release = () => r({ n: 1 }); }); },
    apply: (s) => applied.push(s), now: () => now });
  const a = w.seen(2);
  w.editing(); release(); await a;
  assert.strictEqual(applied.length, 0);
  now = 2000; await w.seen(2);
  assert.strictEqual(applied.length, 1);
});

test("an_update_that_could_not_be_applied_stays_pending", async () => {
  let busy = true; const applied = [];
  const w = createSettingsWatch({ read: async () => ({ n: 1 }), apply: (s) => (busy ? false : applied.push(s)), now: () => 0 });
  await w.seen(1); await w.seen(2);
  assert.strictEqual(applied.length, 0);
  busy = false; await w.seen(2); await w.seen(2);
  assert.strictEqual(applied.length, 1);
});

test("settings_saver_merges_pending_changes", () => {
  const saved = [], timers = [];
  let nextId = 1;
  const save = createSettingsSaver({
    save: (c) => saved.push(c),
    delayMs: 250,
    setTimeout: (fn, ms) => { const t = { id: nextId++, fn, ms, cleared: false }; timers.push(t); return t; },
    clearTimeout: (t) => { if (t) t.cleared = true; },
  });
  save({ bg_opacity: 0.5 });
  save({ on_top: true });
  save({ bg_opacity: 0.7 }, true);
  assert.strictEqual(timers[0].cleared, true);
  assert.strictEqual(timers[1].cleared, true);
  assert.strictEqual(timers[2].ms, 0);
  timers[2].fn();
  assert.deepStrictEqual(saved, [{ bg_opacity: 0.7, on_top: true }]);
  save({ compact: true });
  timers[3].fn();
  assert.deepStrictEqual(saved, [{ bg_opacity: 0.7, on_top: true }, { compact: true }]);
});
