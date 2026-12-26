import test from "node:test";
import assert from "node:assert";
import { createGlowGate } from "../glow.js";
import { BASE } from "../theme.js";

const C = { g: [[1, 2, 3], [4, 5, 6], [7, 8, 9]], acc: [10, 11, 12] };

function setup(opts = {}) {
  let clock = 0, q = [];
  const timers = [], mounts = [], levels = [], c = { unmount: 0 };
  const gate = createGlowGate({
    mount: (s) => mounts.push(s), unmount: () => c.unmount++, level: (k) => levels.push(k),
    raf: (fn) => q.push(fn), now: () => clock,
    setTimeout: (fn, ms) => { const t = { fn, ms, off: false }; timers.push(t); return t; },
    clearTimeout: (t) => { if (t) t.off = true; },
    ...opts,
  });
  const advance = (ms) => { // 16 ms frames
    for (let left = ms; left > 0; ) { const d = Math.min(16, left); clock += d; left -= d; const run = q; q = []; run.forEach((f) => f(clock)); }
  };
  const last = () => levels[levels.length - 1];
  return { gate, mounts, levels, c, timers, advance, last };
}

test("no_music_mounts_nothing", () => {
  const t = setup();
  t.gate.music(false, null); t.gate.music(false, null); t.gate.music(false, null);
  assert.strictEqual(t.mounts.length, 0);
  assert.strictEqual(t.gate.state(), "off");
});

test("music_with_cover_mounts_and_fades_in_over_2600ms", () => {
  const t = setup();
  t.gate.music(true, C);
  assert.deepStrictEqual(t.mounts, [C]);
  t.advance(1300);
  assert.ok(t.last() > 0 && t.last() < 1);
  t.advance(1400);
  assert.strictEqual(t.last(), 1);
  assert.strictEqual(t.gate.state(), "on");
});

test("level_calls_are_throttled_and_start_at_zero", () => {
  const t = setup();
  t.gate.music(true, C);
  t.advance(2700);
  assert.strictEqual(t.levels[0], 0);
  assert.ok(t.levels.length < 2700 / 40 + 3);
});

test("music_without_cover_waits_and_never_mounts_base", () => {
  const t = setup();
  t.gate.music(true, null);
  assert.strictEqual(t.gate.state(), "waiting");
  assert.strictEqual(t.mounts.length, 0);
  assert.strictEqual(t.timers.length, 0, "no fallback timer to BASE");
  t.advance(60000);
  assert.strictEqual(t.mounts.length, 0, "still no mount after a long wait");
  assert.strictEqual(t.gate.state(), "waiting");
  t.gate.music(true, C);
  assert.deepStrictEqual(t.mounts, [C]);
  assert.ok(t.mounts.every((m) => m !== BASE));
});

test("unpausing_without_cover_waits_instead_of_mounting_base", () => {
  const t = setup();
  t.gate.paused(true);
  t.gate.music(true, null);
  t.gate.paused(false);
  assert.strictEqual(t.mounts.length, 0);
  assert.strictEqual(t.gate.state(), "waiting");
  t.gate.music(true, C);
  assert.deepStrictEqual(t.mounts, [C]);
});

test("cover_arriving_while_waiting_mounts_cover", () => {
  const t = setup();
  t.gate.music(true, null);
  t.gate.music(true, C);
  assert.deepStrictEqual(t.mounts, [C]);
  t.timers.forEach((x) => { if (!x.off) x.fn(); });
  assert.strictEqual(t.mounts.length, 1);
});

test("stop_fades_out_then_unmounts", () => {
  const t = setup();
  t.gate.music(true, C); t.advance(2700);
  t.gate.music(false, null);
  assert.strictEqual(t.gate.state(), "out");
  t.advance(2700);
  assert.strictEqual(t.last(), 0);
  assert.strictEqual(t.c.unmount, 1);
  assert.strictEqual(t.gate.state(), "off");
});

test("restart_during_fade_out_reverses_without_remount", () => {
  const t = setup();
  t.gate.music(true, C); t.advance(2700);
  t.gate.music(false, null); t.advance(1300);
  const mid = t.last(), n = t.levels.length;
  t.gate.music(true, C);
  assert.strictEqual(t.mounts.length, 1);
  assert.strictEqual(t.c.unmount, 0);
  t.advance(2700);
  assert.ok(t.levels.slice(n).every((v) => v >= mid - 1e-9));
  assert.strictEqual(t.last(), 1);
  assert.strictEqual(t.gate.state(), "on");
  assert.strictEqual(t.c.unmount, 0);
});

test("stop_during_fade_in_reverses", () => {
  const t = setup();
  t.gate.music(true, C); t.advance(500);
  const mid = t.last();
  t.gate.music(false, null);
  t.advance(100);
  assert.ok(t.last() <= mid);
  t.advance(2700);
  assert.strictEqual(t.last(), 0);
  assert.strictEqual(t.c.unmount, 1);
  assert.strictEqual(t.gate.state(), "off");
});

test("paused_unmounts_and_resume_remounts_only_if_live", () => {
  const t = setup();
  t.gate.music(true, C); t.advance(2700);
  t.gate.paused(true);
  assert.strictEqual(t.c.unmount, 1);
  t.gate.paused(false);
  assert.strictEqual(t.mounts.length, 2);
  assert.strictEqual(t.last(), 1);
  assert.strictEqual(t.gate.state(), "on");

  const u = setup();
  u.gate.music(true, C); u.advance(2700);
  u.gate.paused(true);
  u.gate.music(false, null);
  u.gate.paused(false);
  assert.strictEqual(u.mounts.length, 1);
  assert.strictEqual(u.gate.state(), "off");
});

test("calm_is_instant", () => {
  const t = setup({ calm: true });
  t.gate.music(true, C); t.advance(2);
  assert.strictEqual(t.last(), 1);
});

test("repeated_music_calls_do_not_restart_the_fade", () => {
  const t = setup();
  for (let i = 0; i < 4; i++) { t.gate.music(true, C); t.advance(1500); }
  assert.strictEqual(t.last(), 1);
  assert.strictEqual(t.gate.state(), "on");
  const n = t.levels.length;
  t.gate.music(true, C); t.advance(1500); t.gate.music(true, null); t.advance(1500);
  assert.strictEqual(t.levels.length, n);
  assert.strictEqual(t.mounts.length, 1);
});

test("followMusic_reports_live_and_cover", async () => {
  const { followMusic } = await import("../theme.js");
  const saved = globalThis.Image, imgs = [];
  globalThis.Image = class { constructor() { imgs.push(this); } decode() { return Promise.resolve(); } };
  const calls = [], fades = [], scheme = { g: [[1, 1, 1], [2, 2, 2], [3, 3, 3]], acc: [4, 4, 4] };
  try {
    const heard = followMusic("tok", { to: (t) => fades.push(t) }, (live, cover) => calls.push([live, cover]), () => scheme);
    const song = { ok: true, open: true, title: "t", artist: "a", playing: true };
    heard(song);
    assert.deepStrictEqual(calls[0], [true, null]);
    const src = imgs[0].src;
    await imgs[0].onload();   // reads the cover after decode()
    assert.deepStrictEqual(calls.at(-1), [true, scheme]);
    heard(song);
    assert.strictEqual(imgs[0].src, src, "the same song: the same cover");
    heard({ ...song, playing: false });
    assert.ok(fades.every((f) => f.g !== BASE.g), "followMusic never passes BASE.g to fader");
    assert.strictEqual(fades.at(-1).g, null);
    heard(null);
    assert.deepStrictEqual(calls.at(-1), [false, null]);
  } finally { globalThis.Image = saved; }
});

// Opening the dashboard: the music state from before the fold is stale, so one fresh poll runs before unpausing.
test("freshThenUnpause_stopped_music_does_not_remount_the_old_glow", async () => {
  const { freshThenUnpause } = await import("../glow.js");
  const t = setup();
  t.gate.music(true, C); t.advance(2700);
  t.gate.paused(true);   // folded; music then stops, but polling is off while folded
  await freshThenUnpause({ poll: async () => t.gate.music(false, null), notLive: () => t.gate.music(false, null), unpause: () => t.gate.paused(false), open: () => true });
  assert.strictEqual(t.mounts.length, 1, "no remount with the stale cover");
  assert.strictEqual(t.gate.state(), "off");
});

test("freshThenUnpause_new_song_mounts_with_its_cover", async () => {
  const { freshThenUnpause } = await import("../glow.js");
  const t = setup(), C2 = { g: [[9, 9, 9], [8, 8, 8], [7, 7, 7]], acc: [1, 1, 1] };
  t.gate.music(true, C); t.advance(2700); t.gate.paused(true);
  await freshThenUnpause({ poll: async () => t.gate.music(true, C2), notLive: () => t.gate.music(false, null), unpause: () => t.gate.paused(false), open: () => true });
  assert.deepStrictEqual(t.mounts, [C, C2]);
  assert.strictEqual(t.gate.state(), "on");
});

test("freshThenUnpause_failed_or_slow_poll_counts_as_not_live", async () => {
  const { freshThenUnpause } = await import("../glow.js");
  for (const poll of [async () => { throw new Error("down"); }, () => new Promise(() => {})]) {
    const t = setup();
    t.gate.music(true, C); t.advance(2700); t.gate.paused(true);
    await freshThenUnpause({ poll, notLive: () => t.gate.music(false, null), unpause: () => t.gate.paused(false), open: () => true, wait: 5 });
    assert.strictEqual(t.mounts.length, 1);
    assert.strictEqual(t.gate.state(), "off");
  }
});

test("freshThenUnpause_folded_again_meanwhile_stays_paused", async () => {
  const { freshThenUnpause } = await import("../glow.js");
  const t = setup();
  t.gate.music(true, C); t.advance(2700); t.gate.paused(true);
  await freshThenUnpause({ poll: async () => t.gate.music(true, C), notLive: () => {}, unpause: () => t.gate.paused(false), open: () => false });
  assert.strictEqual(t.gate.state(), "off");
  assert.strictEqual(t.mounts.length, 1);
});
