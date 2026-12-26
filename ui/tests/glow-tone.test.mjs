import test from "node:test";
import assert from "node:assert";
import { glowTone, toneLine } from "../glow-tone.js";

const near = (a, b, eps = 1e-9) => assert.ok(Math.abs(a - b) <= eps, `${a} != ${b}`);

test("a black wallpaper makes the lava lamp glow", () => {
  const t = glowTone({ luma: 0, dash: 0.64 });
  near(t.backdrop, 0);
  assert.strictEqual(t.blend, "screen");
  near(t.opacity, 0.7);
  near(t.brightness, 1.1);
});

test("a white wallpaper gets rich colour, not a glow", () => {
  const t = glowTone({ luma: 1, dash: 0.64 });
  near(t.backdrop, 0.36);
  assert.strictEqual(t.blend, "normal");
  near(t.opacity, 0.6);
  near(t.brightness, 0.7);
});

test("unknown wallpaper is treated as dark: a full glow", () => {
  for (const t of [glowTone({ luma: null, dash: 0.64 }), glowTone({ luma: undefined, dash: 0.2 }), glowTone({ luma: null, dash: 0.64, prev: "normal" })]) {
    assert.strictEqual(t.blend, "screen");
    near(t.opacity, 0.7);
    near(t.brightness, 1.1);
  }
});

test("a medium-bright wallpaper (luma 0.398) is clearly bright at the default fill", () => {
  const t = glowTone({ luma: 0.398, dash: 0.64 });
  assert.strictEqual(t.blend, "normal");
  near(t.opacity, 0.6);
  near(t.brightness, 0.7);
  // nudging the slider a little either way changes nothing visible
  for (const dash of [0.55, 0.6, 0.7]) assert.strictEqual(glowTone({ luma: 0.398, dash, prev: "normal" }).blend, "normal", `dash ${dash}`);
});

test("the blend has hysteresis around the middle of the ramp", () => {
  // backdrop 0.075 is the exact middle (e = 0.5): it keeps whatever blend was showing
  const mid = { luma: 0.075, dash: 0 };
  assert.strictEqual(glowTone({ ...mid, prev: "screen" }).blend, "screen");
  assert.strictEqual(glowTone({ ...mid, prev: "normal" }).blend, "normal");
  // well past either edge it switches regardless
  assert.strictEqual(glowTone({ luma: 0.11, dash: 0, prev: "screen" }).blend, "normal");
  assert.strictEqual(glowTone({ luma: 0.04, dash: 0, prev: "normal" }).blend, "screen");
  // a slow sweep up and back switches once each way, at different points
  const sweep = (from, to, prev) => { const flips = []; for (let i = 0; i <= 200; i++) { const luma = from + (to - from) * i / 200, b = glowTone({ luma, dash: 0, prev }).blend; if (b !== prev) flips.push(luma); prev = b; } return { flips, prev }; };
  const up = sweep(0, 0.2, "screen"), down = sweep(0.2, 0, up.prev);
  assert.strictEqual(up.flips.length, 1); assert.strictEqual(down.flips.length, 1);
  assert.ok(up.flips[0] - down.flips[0] > 0.01, `up ${up.flips[0]} down ${down.flips[0]}`);
});

test("the glass fill dims the backdrop", () => {
  near(glowTone({ luma: 0.8, dash: 0.5 }).backdrop, 0.4);
  near(glowTone({ luma: 0.8, dash: 1 }).backdrop, 0);   // solid fill: nothing of the wallpaper shows
  assert.strictEqual(glowTone({ luma: 1, dash: 1 }).blend, "screen");
});

test("brighter backdrops never glow more (monotonic)", () => {
  let last = glowTone({ luma: 0, dash: 0 });
  for (let i = 1; i <= 100; i++) {
    const t = glowTone({ luma: i / 100, dash: 0, prev: last.blend });
    assert.ok(t.opacity <= last.opacity + 1e-12 && t.brightness <= last.brightness + 1e-12, `at ${i}`);
    assert.ok(!(last.blend === "normal" && t.blend === "screen"), `blend flips back at ${i}`);
    last = t;
  }
});

test("bad input is clamped, never NaN", () => {
  for (const [luma, dash] of [[2, 0.5], [-1, 0.5], [0.5, 7], [0.5, -2], [NaN, 0.5], [0.5, NaN], ["x", null]]) {
    const t = glowTone({ luma, dash });
    for (const k of ["opacity", "brightness", "backdrop"]) assert.ok(Number.isFinite(t[k]), `${k} for ${luma},${dash}`);
    assert.ok(t.backdrop >= 0 && t.backdrop <= 1);
  }
});

test("the log line names every part", () => {
  assert.strictEqual(toneLine(0.5, glowTone({ luma: 0.5, dash: 0.64 })), "glow tone: luma 0.50, backdrop 0.18, blend normal, opacity 0.60");
  assert.strictEqual(toneLine(null, glowTone({ luma: null, dash: 0.64 })).split(",")[0], "glow tone: luma unknown");
});
