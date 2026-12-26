import test from "node:test";
import assert from "node:assert";

/* fromCover reads the cover through a 40x40 canvas: stand in a canvas whose pixels come from `paint(x, y)`. */
let paint = () => [0, 0, 0];
globalThis.document = { createElement: () => ({ getContext: () => ({ drawImage() {}, getImageData: (x0, y0, w, h) => {
  const d = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const c = paint(x, y), i = (y * w + x) * 4; d[i] = c[0]; d[i + 1] = c[1]; d[i + 2] = c[2]; d[i + 3] = c.length > 3 ? c[3] : 255; }
  return { data: d };
} }) }) };
const { fromCover, readCover, fader, BASE, hsl } = await import("../theme.js");
const cover = (fn) => { paint = fn; return fromCover({}); };
const hueGap = (a, b) => Math.abs(((a - b + 540) % 360) - 180);
const chroma = (c) => (Math.max(...c) - Math.min(...c)) / 255;
const MAX_L = 0.42, MAX_S = 0.78;
const checkPalette = (s, n = 8) => {
  assert.strictEqual(s.g.length, n, `expected ${n} colours, got ${s.g.length}`);
  s.g.forEach((c, i) => {
    const [, sat, l] = hsl(c);
    assert.ok(l <= MAX_L, `colour ${i}: lightness ${l.toFixed(3)} exceeds cap ${MAX_L}`);
    assert.ok(sat <= MAX_S, `colour ${i}: saturation ${sat.toFixed(3)} exceeds cap ${MAX_S}`);
  });
};

test("BASE has 6 rich dark colours under the readability caps", () => {
  checkPalette(BASE, 6);
  assert.ok(BASE.g.some((c) => hsl(c)[2] < 0.15), "BASE includes a deep shadow anchor");
});

test("a muted photo cover keeps its real muted range instead of forcing BASE strength", () => {
  // a dim, desaturated portrait: dusky purple, slate blue and near-black
  const s = cover((x) => (x < 14 ? [70, 55, 90] : x < 28 ? [55, 65, 80] : [30, 30, 36]));
  checkPalette(s);
  s.g.forEach((c, i) => {
    const [, sat] = hsl(c);
    assert.ok(sat < 0.35, `colour ${i}: saturation ${sat.toFixed(2)} was forced too high for a muted cover`);
  });
  assert.ok(hsl(s.acc)[1] >= 0.43, "accent stays vivid");
});

test("a bright pastel cover is capped under the lightness and saturation limits", () => {
  // bright pastel pink, sky blue and lemon yellow (L ~ 0.87..0.90)
  const s = cover((x) => (x < 14 ? [250, 200, 220] : x < 28 ? [195, 238, 252] : [252, 240, 185]));
  checkPalette(s);
  const hues = s.g.map((c) => hsl(c)[0]);
  assert.ok(hues.some((h) => hueGap(h, hsl([250, 200, 220])[0]) < 20), "pastel pink hue preserved");
  assert.ok(hues.some((h) => hueGap(h, hsl([195, 238, 252])[0]) < 20), "pastel sky hue preserved");
});

test("the hues come from the cover and fill 8 slots", () => {
  const s = cover((x) => (x < 20 ? [200, 30, 40] : [30, 60, 200]));   // red and blue
  checkPalette(s);
  const hues = s.g.map((c) => hsl(c)[0]);
  assert.ok(hueGap(hues[0], hsl([200, 30, 40])[0]) < 15, `first colour hue ${hues[0]} is not the cover's red`);
  assert.ok(hues.some((h) => hueGap(h, hsl([30, 60, 200])[0]) < 15), "the cover's blue is missing");
});

test("a black-and-white cover gives 8 neutral greys from its tonal range and keeps BASE.acc", () => {
  const s = cover((x, y) => ((x + y) % 2 ? [240, 240, 240] : [20, 20, 20]));
  checkPalette(s);
  s.g.forEach((c, i) => assert.ok(chroma(c) < 0.03, `grey ${i} has chroma ${chroma(c).toFixed(3)}`));
  const ls = s.g.map((c) => hsl(c)[2]);
  assert.ok(Math.max(...ls) - Math.min(...ls) >= 0.25, "spans dark to light greys");
  assert.deepStrictEqual(s.acc, BASE.acc);
});

test("an 80% blue cover with a small red patch gives a majority of blues and at least one red", () => {
  // 80% blue (1280 px), 15% dark grey (240 px), 5% vivid red patch (80 px)
  const s = cover((x, y) => (x < 32 ? [30, 60, 200] : y < 10 ? [220, 30, 40] : [25, 25, 28]));
  checkPalette(s);
  const blueH = hsl([30, 60, 200])[0], redH = hsl([220, 30, 40])[0];
  const blues = s.g.filter((c) => chroma(c) >= 0.05 && hueGap(hsl(c)[0], blueH) < 20);
  const reds = s.g.filter((c) => chroma(c) >= 0.05 && hueGap(hsl(c)[0], redH) < 20);
  assert.ok(blues.length >= 5, `expected majority blue slots, got ${blues.length}`);
  assert.ok(reds.length >= 1, `expected at least one red slot, got ${reds.length}`);
});

test("a grey photo with a small yellow detail gives greys plus a yellow highlight", () => {
  // 96% grey photo (varying shadow-to-light) with a 4% yellow detail (8x8 = 64 px)
  const s = cover((x, y) => (x < 8 && y < 8 ? [245, 210, 30] : [30 + y * 5, 30 + y * 5, 30 + y * 5]));
  checkPalette(s);
  const yellowH = hsl([245, 210, 30])[0];
  const greys = s.g.filter((c) => chroma(c) < 0.03);
  const yellows = s.g.filter((c) => chroma(c) >= 0.1 && hueGap(hsl(c)[0], yellowH) < 20);
  assert.ok(greys.length >= 5, `expected majority grey slots, got ${greys.length}`);
  assert.ok(yellows.length >= 1, `expected a yellow highlight slot, got ${yellows.length}`);
  assert.ok(hueGap(hsl(s.acc)[0], yellowH) < 20, "accent picks the yellow detail");
});

test("two niche highlights are interleaved so they do not sit next to each other", () => {
  // 90% blue with two small vivid details: red (5%) and yellow (5%)
  const s = cover((x, y) => (x < 36 ? [30, 60, 200] : y < 20 ? [230, 30, 40] : [245, 220, 30]));
  checkPalette(s);
  const redH = hsl([230, 30, 40])[0], yelH = hsl([245, 220, 30])[0];
  const ri = s.g.findIndex((c) => chroma(c) >= 0.1 && hueGap(hsl(c)[0], redH) < 20);
  const yi = s.g.findIndex((c) => chroma(c) >= 0.1 && hueGap(hsl(c)[0], yelH) < 20);
  assert.ok(ri >= 0 && yi >= 0, `both highlights present (red=${ri}, yellow=${yi})`);
  const dist = Math.min(Math.abs(ri - yi), 8 - Math.abs(ri - yi));
  assert.ok(dist >= 2, `highlights sat adjacent at ${ri} and ${yi}`);
});

test("a small vivid feature on a big dull background still colours the gradient", () => {
  // smoky blue-grey cover with a narrow orange fire, like J. Cole's "The Off-Season"
  const s = cover((x, y) => (x >= 10 && x < 13 && y < 30 ? [240, 130, 30] : [20 + y * 3, 28 + y * 3, 40 + y * 3.5]));   // smoke from near-black to pale grey-blue
  checkPalette(s);
  const hues = s.g.map((c) => hsl(c)[0]), ls = s.g.map((c) => hsl(c)[2]);
  const fire = hsl([240, 130, 30])[0], smoke = hsl([80, 88, 110])[0];
  assert.ok(hues.some((h) => hueGap(h, fire) < 15), `no fire orange in ${hues.map(Math.round)}`);
  assert.ok(hues.some((h) => hueGap(h, smoke) < 20), `no smoke blue in ${hues.map(Math.round)}`);
  assert.ok(Math.max(...ls) - Math.min(...ls) >= 0.1, "keeps the cover's shadow-to-highlight lightness range");
  assert.ok(hueGap(hsl(s.acc)[0], fire) < 15, "accent is not the fire");
});

test("a neon cover stays under lightness and saturation caps", () => {
  const s = cover((x) => (x < 20 ? [255, 255, 0] : [0, 255, 255]));
  checkPalette(s);
});

test("fader starts at the first cover (not BASE), blends 8-colour covers, and holds last cover on stop", () => {
  const saved = { raf: globalThis.requestAnimationFrame, perf: globalThis.performance };
  const frames = [];
  let nowMs = 0;
  globalThis.performance = { now: () => nowMs };
  globalThis.requestAnimationFrame = (fn) => { nowMs += 100; fn(nowMs); };
  try {
    const first = cover((x) => (x < 20 ? [200, 30, 40] : [30, 60, 200]));
    const second = cover((x) => (x < 20 ? [30, 180, 70] : [220, 180, 30]));
    const f = fader((s) => frames.push(s), false);
    assert.strictEqual(f.now(), null);
    f.to(first);
    assert.strictEqual(frames.length, 1, "first cover snaps immediately with no fade from BASE");
    assert.strictEqual(frames[0].g.length, 8);
    assert.deepStrictEqual(frames[0].g, first.g);
    assert.deepStrictEqual(frames[0].acc, first.acc);
    // Cover-to-cover fade interpolates cleanly over 8 colours
    const beforeSecond = frames.length;
    f.to(second);
    assert.ok(frames.length > beforeSecond + 1, "fades between songs");
    const last = frames[frames.length - 1];
    assert.strictEqual(last.g.length, 8);
    assert.deepStrictEqual(last.g, second.g);
    assert.deepStrictEqual(last.acc, second.acc);
    // Stopping keeps the last cover's gradient colours while fading accent back to BASE.acc
    const beforeStop = frames.length;
    f.to({ g: null, acc: BASE.acc });
    for (const fr of frames.slice(beforeStop)) assert.deepStrictEqual(fr.g, second.g);
    assert.deepStrictEqual(frames[frames.length - 1].acc, BASE.acc);
    // After unmount drop(), the next song starts immediately at the new cover's gradient (no fade from old cover)
    f.drop();
    const afterDrop = frames.length;
    nowMs = 0;
    f.to(first);
    assert.deepStrictEqual(frames[afterDrop].g, first.g);
  } finally { globalThis.requestAnimationFrame = saved.raf; globalThis.performance = saved.perf; }
});

test("a cover that draws as nothing (WebKit before decode) is an error, not a scheme", () => {
  paint = () => [0, 0, 0, 0];
  assert.throws(() => fromCover({}), /not drawable/);
});

test("readCover waits for decode and retries until the cover can be read", async () => {
  let decoded = false, reads = 0;
  const img = { decode: async () => { decoded = true; } };
  const s = await readCover(img, () => { reads++; if (reads < 3) throw new Error("cover not drawable yet"); return "scheme"; }, [0, 1, 1, 1]);
  assert.ok(decoded);
  assert.strictEqual(s, "scheme");
  assert.strictEqual(reads, 3);
});

test("readCover gives up after its waits", async () => {
  await assert.rejects(readCover({ decode: async () => { throw new Error("bad image"); } }, () => { throw new Error("cover not drawable yet"); }, [0, 1]), /not drawable/);
});
