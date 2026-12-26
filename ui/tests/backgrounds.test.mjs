import test from "node:test";
import assert from "node:assert";
import {
  BACKGROUNDS, DEFAULT_BACKGROUND, MAX_PIXEL_COUNT, MIN_PIXEL_RATIO, COVER_FADE_MS,
  normalizeBackground, resolveBackground, coverCrossfade, nextCoverFade, glowCopySize, copyGlow, level,
} from "../backgrounds.js";

const PS = {
  GrainGradient: function GrainGradient() {},
  MeshGradient: function MeshGradient() {},
};

const rgbOf = (h) => [parseInt(h.slice(1, 3), 16), parseInt(h.slice(3, 5), 16), parseInt(h.slice(5, 7), 16)];
const hexOf = (c) => "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");

// 8 realistic cover colours (slot 0 is the dominant dark base, darkest overall is #120d1c at index 4)
const PALETTE = ["#241828", "#2d4c68", "#c87a52", "#3b6b5c", "#120d1c", "#784460", "#8e5c3a", "#263248"];
const LEV = level(PALETTE);   // what every style draws: the palette in one quiet brightness band

test("background list matches core order and defaults to mesh", () => {
  assert.strictEqual(DEFAULT_BACKGROUND, "mesh");
  assert.deepStrictEqual(BACKGROUNDS, [
    { id: "mesh", label: "Mesh gradient" },
    { id: "blob", label: "Soft blob" },
    { id: "cover", label: "Blurred cover" },
  ]);
});

test("every id in the list maps to a component plus props with the colours applied", () => {
  const expected = { mesh: PS.MeshGradient, blob: PS.GrainGradient };
  for (const { id } of BACKGROUNDS) {
    const res = resolveBackground(id, PS, PALETTE, false);
    assert.strictEqual(res.id, id);
    assert.strictEqual(typeof res.component, "function", `${id} returns a component`);
    if (expected[id]) assert.strictEqual(res.component, expected[id], `${id} maps to expected shader`);
    assert.ok(Array.isArray(res.props.colors) && res.props.colors.length > 0, `${id} has non-empty colors`);
    assert.ok(res.props.speed > 0, `${id} moves when calm is false`);
  }

  const mesh = resolveBackground("mesh", PS, PALETTE, false);
  assert.deepStrictEqual(mesh.props.colors, LEV);
  assert.strictEqual(mesh.props.distortion, 0.85);
  assert.strictEqual(mesh.props.swirl, 0.65);
  assert.strictEqual(mesh.props.frame, 6000);
  assert.strictEqual(mesh.props.scale, 1);
  assert.strictEqual(mesh.props.speed, 0.22);

  const blob = resolveBackground("blob", PS, PALETTE, false);
  assert.strictEqual(blob.props.colorBack, LEV[0], "blob anchors colorBack to fixed slot 0");
  assert.strictEqual(blob.props.colors.length, 7, "GrainGradient maxColorCount 7");
  assert.strictEqual(blob.props.shape, "blob");
  assert.ok(blob.props.scale >= 1.5, "blob zoomed in to fill the frame");
  assert.strictEqual(blob.props.softness, 1, "blob maximally soft");
  assert.ok(blob.props.intensity <= 0.2, "blob intensity lowered");
  assert.ok(blob.props.speed > 0 && blob.props.speed < 0.15, "blob drifts slowly");
  // Blob colours stay between colorBack and the cover's slots (softer contrast, same cover hues)
  const backRgb = rgbOf(LEV[0]);
  for (let i = 0; i < blob.props.colors.length; i++) {
    const c = rgbOf(blob.props.colors[i]), src = rgbOf(LEV[i + 1]);
    for (let ch = 0; ch < 3; ch++) {
      const lo = Math.min(backRgb[ch], src[ch]), hi = Math.max(backRgb[ch], src[ch]);
      assert.ok(c[ch] >= lo && c[ch] <= hi, `blob slot ${i} channel ${ch} lies between colorBack and cover slot`);
    }
  }

  const cover = resolveBackground("cover", PS, PALETTE, false);
  assert.strictEqual(cover.props.colorBack, LEV[0]);
  assert.deepStrictEqual(cover.props.colors, LEV);
  assert.strictEqual(cover.props.calm, false);
});

test("unknown and removed ids fall back to mesh", () => {
  for (const bad of ["topography", "silk", "swirl", "aurora", "panels", "unknown", "", null, undefined, 42]) {
    assert.strictEqual(normalizeBackground(bad), "mesh");
    const res = resolveBackground(bad, PS, PALETTE, false);
    assert.strictEqual(res.id, "mesh");
    assert.strictEqual(res.component, PS.MeshGradient);
    assert.deepStrictEqual(res.props.colors, LEV);
  }
});

test("calm gives speed 0 for every style", () => {
  for (const { id } of BACKGROUNDS) {
    const res = resolveBackground(id, PS, PALETTE, true);
    assert.strictEqual(res.props.speed, 0, `${id} must have speed 0 when calm`);
  }
  assert.strictEqual(resolveBackground("cover", PS, PALETTE, true).props.calm, true);
});

test("no style has non-zero grain props", () => {
  for (const { id } of BACKGROUNDS) {
    const { props } = resolveBackground(id, PS, PALETTE, false);
    assert.ok(!props.grainMixer, `${id} has non-zero grainMixer`);
    assert.ok(!props.grainOverlay, `${id} has non-zero grainOverlay`);
    if (id === "blob") assert.strictEqual(props.noise, 0, "GrainGradient noise must be 0");
  }
});

test("blob colour-to-slot mapping stays stable across a fade when the darkest slot changes mid-fade", () => {
  // Scheme A: darkest at index 4 (#08060c); Scheme B: darkest at index 1 (#060a08), drastically different hues.
  const A = ["#301824", "#d08040", "#b84830", "#703850", "#08060c", "#985040", "#c46c38", "#502838"].map(rgbOf);
  const B = ["#162c34", "#060a08", "#309890", "#4870b8", "#b0c050", "#286088", "#58a878", "#204060"].map(rgbOf);
  const steps = 40;
  let prev = null;
  for (let s = 0; s <= steps; s++) {
    const k = s / steps, e = k * k * (3 - 2 * k);
    const frame = A.map((a, i) => hexOf(a.map((v, ch) => v + (B[i][ch] - v) * e)));
    const { props } = resolveBackground("blob", PS, frame, false);
    assert.strictEqual(props.colorBack, level(frame)[0], `step ${s}: colorBack stays on slot 0`);
    assert.strictEqual(props.colors.length, 7, `step ${s}: colors length stays 7`);
    if (prev) {
      const checkSmooth = (aHex, bHex, label) => {
        const a = rgbOf(aHex), b = rgbOf(bHex);
        const maxJump = Math.max(Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1]), Math.abs(a[2] - b[2]));
        // Smoothstep max derivative is 1.5 / steps; even a 255-wide channel swing moves <= 10 per step.
        assert.ok(maxJump <= 12, `step ${s} ${label} jumped by ${maxJump} (${aHex} -> ${bHex})`);
      };
      checkSmooth(prev.colorBack, props.colorBack, "colorBack");
      for (let i = 0; i < 7; i++) checkSmooth(prev.colors[i], props.colors[i], `colors[${i}]`);
    }
    prev = props;
  }
});

test("cover crossfade dissolves smoothly from old to new image, fades in on first appearance, and cuts when calm", () => {
  const oldImg = { id: "old" }, newImg = { id: "new" };

  // First appearance fades in from 0 to 1 over COVER_FADE_MS (no pop)
  const first = nextCoverFade(null, oldImg, 1000, false);
  assert.deepStrictEqual(coverCrossfade(first, 1000), { prev: null, cur: oldImg, prevAlpha: 0, curAlpha: 0, done: false });
  assert.deepStrictEqual(coverCrossfade(first, 1000 + COVER_FADE_MS / 2), { prev: null, cur: oldImg, prevAlpha: 0, curAlpha: 0.5, done: false });
  assert.deepStrictEqual(coverCrossfade(first, 1000 + COVER_FADE_MS), { prev: null, cur: oldImg, prevAlpha: 0, curAlpha: 1, done: true });

  // Cover change holds old at 1 while fading new from 0 to 1, then drops old
  const swap = nextCoverFade(first, newImg, 5000, false);
  assert.deepStrictEqual(coverCrossfade(swap, 5000), { prev: oldImg, cur: newImg, prevAlpha: 1, curAlpha: 0, done: false });
  const mid = coverCrossfade(swap, 5000 + COVER_FADE_MS / 2);
  assert.strictEqual(mid.prev, oldImg);
  assert.strictEqual(mid.cur, newImg);
  assert.strictEqual(mid.prevAlpha, 1);
  assert.strictEqual(mid.curAlpha, 0.5);
  assert.strictEqual(mid.done, false);
  assert.deepStrictEqual(coverCrossfade(swap, 5000 + COVER_FADE_MS), { prev: null, cur: newImg, prevAlpha: 0, curAlpha: 1, done: true });

  // Calm cuts straight to the new cover
  const cut = nextCoverFade(first, newImg, 5000, true);
  assert.deepStrictEqual(coverCrossfade(cut, 5000), { prev: null, cur: newImg, prevAlpha: 0, curAlpha: 1, done: true });
});

test("shader styles preserve drawing buffer and render at smooth resolution", () => {
  assert.ok(MAX_PIXEL_COUNT >= 1920 * 1080);
  assert.ok(MIN_PIXEL_RATIO >= 1);
  for (const { id } of BACKGROUNDS) {
    if (id === "cover") continue;
    const { props } = resolveBackground(id, PS, PALETTE, false);
    assert.deepStrictEqual(props.webGlContextAttributes, { preserveDrawingBuffer: true }, `${id} preserves drawing buffer`);
    assert.strictEqual(props.maxPixelCount, MAX_PIXEL_COUNT);
    assert.strictEqual(props.minPixelRatio, MIN_PIXEL_RATIO);
  }
});

test("glowCopySize keeps half CSS resolution capped at source resolution", () => {
  // 1080p @ 1x (src 1920x1080, kx=1): 600x400 module -> 300x200 copy (vs old 100x67)
  assert.deepStrictEqual(glowCopySize(600, 400, 1, 1), { w: 300, h: 200 });
  // 4K @ 150% (inner 2560x1440, src 1920x1080, kx=0.75): 800x500 module -> 400x250 copy
  assert.deepStrictEqual(glowCopySize(800, 500, 0.75, 0.75), { w: 400, h: 250 });
  // 4K @ 100% (inner 3840x2160, src 1920x1080, kx=0.5): 1000x600 module -> 500x300 copy
  assert.deepStrictEqual(glowCopySize(1000, 600, 0.5, 0.5), { w: 500, h: 300 });
  // Very wide screen where source is smaller than half CSS: never upscale inside copy
  assert.deepStrictEqual(glowCopySize(1000, 600, 0.3, 0.3), { w: 300, h: 180 });
  // Tiny module stays at least 2x2
  assert.deepStrictEqual(glowCopySize(1, 1, 1, 1), { w: 2, h: 2 });
});

test("copyGlow batches rect reads, caches context, and keeps high-quality smoothing across resizes", () => {
  const order = [];
  const makeMod = (rect) => {
    let w = 2, h = 2, ctxCalls = 0, draws = [];
    const cx = { imageSmoothingEnabled: false, imageSmoothingQuality: "low", clearRect() {}, drawImage(...a) { draws.push(a); } };
    const canvas = {
      get width() { return w; },
      set width(v) { order.push("resize"); w = v; cx.imageSmoothingQuality = "low"; },
      get height() { return h; },
      set height(v) { h = v; cx.imageSmoothingQuality = "low"; },
      getContext() { ctxCalls++; return cx; },
      cx,
      draws,
      get ctxCalls() { return ctxCalls; },
    };
    return {
      rect,
      canvas,
      getBoundingClientRect() { order.push("rect"); return this.rect; },
      querySelector() { return canvas; },
    };
  };
  const mods = [
    makeMod({ left: 22, top: 22, width: 1876, height: 60 }),
    makeMod({ left: 22, top: 104, width: 600, height: 400 }),
  ];
  const src = { width: 1920, height: 1080 };
  copyGlow(src, mods, 1920, 1080);
  // All rect reads happen before any canvas resize write
  assert.deepStrictEqual(order.slice(0, 2), ["rect", "rect"]);
  assert.deepStrictEqual(order.slice(2), ["resize", "resize"]);
  assert.strictEqual(mods[0].canvas.width, 938);
  assert.strictEqual(mods[0].canvas.height, 30);
  assert.strictEqual(mods[1].canvas.width, 300);
  assert.strictEqual(mods[1].canvas.height, 200);
  assert.strictEqual(mods[1].canvas.cx.imageSmoothingEnabled, true);
  assert.strictEqual(mods[1].canvas.cx.imageSmoothingQuality, "high");

  // Second tick reuses cached context without re-fetching it
  copyGlow(src, mods, 1920, 1080);
  assert.strictEqual(mods[0].canvas.ctxCalls, 1);
  assert.strictEqual(mods[1].canvas.ctxCalls, 1);

  // Resize resets smoothing inside browser; copyGlow re-applies "high"
  mods[1].rect = { left: 22, top: 104, width: 800, height: 500 };
  copyGlow(src, mods, 1920, 1080);
  assert.strictEqual(mods[1].canvas.width, 400);
  assert.strictEqual(mods[1].canvas.height, 250);
  assert.strictEqual(mods[1].canvas.cx.imageSmoothingQuality, "high");
});

test("level_squeezes_colours_into_one_quiet_band_keeping_their_order", async () => {
  const { level, BAND, MAX_SAT } = await import("../backgrounds.js");
  const { hsl } = await import("../theme.js");
  const toRgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  const inp = ["#050505", "#3a2a80", "#ffe0a0", "#ff0000"], out = level(inp).map((h) => hsl(toRgb(h)));
  const ls = out.map((x) => x[2]);
  for (const l of ls) assert.ok(l >= BAND[0] - 0.01 && l <= BAND[1] + 0.01, `lightness ${l} outside band`);
  assert.ok(ls[0] > hsl(toRgb(inp[0]))[2], "dark colour lifted");
  assert.ok(ls[2] < hsl(toRgb(inp[2]))[2], "bright colour dimmed");
  const order = (a) => a.map((_, i) => i).sort((x, y) => a[x] - a[y]).join();
  assert.strictEqual(order(ls), order(inp.map((h) => hsl(toRgb(h))[2])), "brightness order kept");
  for (const [, s] of out) assert.ok(s <= MAX_SAT + 0.02);
  assert.ok(level(inp, 0.5).every((h) => hsl(toRgb(h))[2] <= BAND[1] * 0.5 + 0.01), "wallpaper brightness still scales it");
});

test("createBackdropDriver advances shader frame at 18 fps and preserves speed", async () => {
  const { BG_FPS, BG_INTERVAL_MS, createBackdropDriver } = await import("../backgrounds.js");
  assert.strictEqual(BG_FPS, 18);
  assert.strictEqual(BG_INTERVAL_MS, 56);
  let t = 1000, frames = [], drawn = 0, cb = null, cleared = 0;
  const driver = createBackdropDriver({
    getMount: () => ({ setFrame: (f) => frames.push(f) }),
    onFrame: () => drawn++,
    now: () => t,
    setInterval: (fn, ms) => { cb = { fn, ms }; return 77; },
    clearInterval: (id) => { if (id === 77) { cleared++; cb = null; } },
  });
  assert.strictEqual(driver.sync({ id: "mesh", speed: 0.22, baseFrame: 6000, active: true }), 6000);
  assert.strictEqual(cb.ms, 56);
  t += 56;
  cb.fn();
  assert.ok(Math.abs(frames[0] - (6000 + 56 * 0.22)) < 1e-6);
  assert.strictEqual(drawn, 1);
  driver.sync({ id: "mesh", speed: 0.22, baseFrame: 6000, active: false });
  assert.strictEqual(cleared, 1);
  assert.strictEqual(cb, null);
});
