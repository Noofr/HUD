import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const MODULE_DIR = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
  "modules",
  "usage-chart"
);
const html = fs.readFileSync(path.join(MODULE_DIR, "index.html"), "utf8");
const manifest = JSON.parse(fs.readFileSync(path.join(MODULE_DIR, "module.json"), "utf8"));

const match = html.match(/\/\* @helpers-start \*\/([\s\S]*?)\/\* @helpers-end \*\//);
assert.ok(match, "expected @helpers-start / @helpers-end block in usage-chart/index.html");

const {
  fmtTok,
  toSec,
  bucketFromX,
  guideX,
  buildBuckets,
  formatReadout,
  activeIndex,
  nextSelection,
} = new Function(`${match[1]}
return { fmtTok, toSec, bucketFromX, guideX, buildBuckets, formatReadout, activeIndex, nextSelection };`)();

// The core's newest point is the hour that began an hour ago, however far the clock is into this one.
test("the last bar holds what was used in the last hour", () => {
  const script = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]).join("\n");
  for (const now of [1766571600, 1766571600 + 1200, 1766571600 + 3540]) {
    const el = () => ({ innerHTML: "", hidden: false, style: {}, classList: { add() {}, remove() {}, toggle() {} }, addEventListener() {}, setAttribute() {}, querySelector: () => null });
    const parts = {}, out = { ...el(), contains: () => true, querySelector: (q) => (parts[q] ??= el()) }, ears = {};
    new Function("document", "HUD", script)({ getElementById: () => out, addEventListener() {} },
      { esc: String, ready: (f) => f({ opts: { range: "24 hours" } }), on: (t, f) => { ears[t] = f; }, onOpts() {} });
    ears.state({ now });
    ears.usage_series({ bucket_secs: 3600, budgets: {}, points: [{ t: now - 7200, weighted: 111 }, { t: now - 3600, weighted: 420000 }] });
    assert.match(parts[".meta"].innerHTML.replace(/<[^>]+>/g, " ").replace(/\s+/g, " "), /now 420k/);
  }
});

test("bucketFromX maps 24h via floor and clamps out-of-bounds/invalid inputs", () => {
  assert.equal(bucketFromX(0, 240, 24, false), 0);
  assert.equal(bucketFromX(9.9, 240, 24, false), 0);
  assert.equal(bucketFromX(10, 240, 24, false), 1);
  assert.equal(bucketFromX(239.9, 240, 24, false), 23);
  assert.equal(bucketFromX(240, 240, 24, false), 23);
  assert.equal(bucketFromX(-10, 240, 24, false), 0);
  assert.equal(bucketFromX(500, 240, 24, false), 23);
  assert.equal(bucketFromX(Number.NaN, 240, 24, false), 0);
  assert.equal(bucketFromX(50, 0, 24, false), 0);
  assert.equal(bucketFromX(50, 240, 0, false), 0);
});

test("bucketFromX maps 7d via round over hours - 1 and round-trips vertices", () => {
  assert.equal(bucketFromX(0, 240, 168, true), 0);
  assert.equal(bucketFromX(240, 240, 168, true), 167);
  assert.equal(bucketFromX(120, 240, 168, true), 84);
  for (const idx of [0, 1, 42, 166, 167]) {
    const x = (idx / 167) * 240;
    assert.equal(bucketFromX(x, 240, 168, true), idx);
  }
});

test("guideX centers 24h bars and aligns 7d polyline vertices", () => {
  assert.equal(guideX(0, 240, 24, false), 5);
  assert.equal(guideX(23, 240, 24, false), 235);
  assert.equal(guideX(0, 240, 168, true), 0);
  assert.equal(guideX(167, 240, 168, true), 240);
  assert.ok(Math.abs(guideX(42, 240, 168, true) - (42 / 167) * 240) < 1e-9);
});

test("formatReadout formats time, tokens, and 5h pace percentage", () => {
  assert.equal(
    formatReadout({ timeLabel: "2:00 PM", tokens: 420000, pace: 1000000 }),
    "2:00 PM · 420k tok · 42% of 5h pace"
  );
  assert.equal(
    formatReadout({ timeLabel: "2:00 PM", tokens: 0, pace: 1000000 }),
    "2:00 PM · 0 tok · 0% of 5h pace"
  );
  assert.equal(
    formatReadout({ timeLabel: "2:00 PM", tokens: 1500000, pace: 1000000 }),
    "2:00 PM · 1.5M tok · 150% of 5h pace"
  );
  assert.equal(
    formatReadout({ timeLabel: "2:00 PM", tokens: 420000, pace: 0 }),
    "2:00 PM · 420k tok"
  );
  assert.equal(
    formatReadout({ timeLabel: "2:00 PM", tokens: 420000, pace: Number.NaN }),
    "2:00 PM · 420k tok"
  );
});

test("buildBuckets aggregates same-hour points, handles ms/sec, and drops out-of-window", () => {
  const startHour = 1700000000 - (1700000000 % 3600);
  const buckets = buildBuckets(
    [
      { t: startHour + 120, weighted: 100 },
      { t: (startHour + 1800) * 1000, weighted: 250 },
      { t: startHour + 3600 * 5 + 10, weighted: 500 },
      { t: startHour - 1, weighted: 999 },
      { t: startHour + 3600 * 24, weighted: 999 },
      null,
    ],
    startHour,
    24
  );
  assert.equal(buckets.length, 24);
  assert.equal(buckets[0], 350);
  assert.equal(buckets[5], 500);
  assert.equal(buckets[23], 0);
});

test("nextSelection and activeIndex handle hover, click pin/unpin, Escape, arrows, and data ticks", () => {
  let s = { hoverIdx: null, pinnedIdx: null };
  assert.equal(activeIndex(s, 24), null);

  s = nextSelection(s, { type: "hover", idx: 5 });
  assert.equal(activeIndex(s, 24), 5);
  s = nextSelection(s, { type: "leave" });
  assert.equal(activeIndex(s, 24), null);

  // Click pins; leave and hover do not override pinned index; click again unpins cleanly
  s = nextSelection(s, { type: "click", idx: 7 });
  assert.deepEqual(s, { hoverIdx: null, pinnedIdx: 7 });
  assert.equal(activeIndex(s, 24), 7);
  s = nextSelection(s, { type: "leave" });
  assert.equal(activeIndex(s, 24), 7);
  s = nextSelection(s, { type: "hover", idx: 12 });
  assert.equal(activeIndex(s, 24), 7);
  s = nextSelection(s, { type: "click", idx: 12 });
  assert.deepEqual(s, { hoverIdx: null, pinnedIdx: null });
  assert.equal(activeIndex(s, 24), null);

  // Escape unpins and clears hover
  s = nextSelection({ hoverIdx: 4, pinnedIdx: 9 }, { type: "escape" });
  assert.deepEqual(s, { hoverIdx: null, pinnedIdx: null });

  // Arrow navigation
  s = nextSelection({ hoverIdx: null, pinnedIdx: null }, { type: "key", key: "ArrowLeft", hours: 24 });
  assert.equal(activeIndex(s, 24), 23);
  s = nextSelection(s, { type: "key", key: "ArrowLeft", hours: 24 });
  assert.equal(activeIndex(s, 24), 22);
  s = nextSelection(s, { type: "key", key: "Home", hours: 24 });
  assert.equal(activeIndex(s, 24), 0);
  s = nextSelection(s, { type: "key", key: "ArrowLeft", hours: 24 });
  assert.equal(activeIndex(s, 24), 0);
  s = nextSelection({ hoverIdx: null, pinnedIdx: null }, { type: "key", key: "ArrowRight", hours: 24 });
  assert.equal(activeIndex(s, 24), 0);
  s = nextSelection(s, { type: "key", key: "End", hours: 24 });
  assert.equal(activeIndex(s, 24), 23);
  s = nextSelection(s, { type: "key", key: "ArrowRight", hours: 24 });
  assert.equal(activeIndex(s, 24), 23);

  // Clamp on data tick preserves in-range and nulls out-of-range; range clears both
  assert.deepEqual(nextSelection({ hoverIdx: 5, pinnedIdx: 10 }, { type: "clamp", hours: 24 }), {
    hoverIdx: 5,
    pinnedIdx: 10,
  });
  assert.deepEqual(nextSelection({ hoverIdx: 5, pinnedIdx: 30 }, { type: "clamp", hours: 24 }), {
    hoverIdx: 5,
    pinnedIdx: null,
  });
  assert.deepEqual(nextSelection({ hoverIdx: 5, pinnedIdx: 10 }, { type: "range" }), {
    hoverIdx: null,
    pinnedIdx: null,
  });
});

test("usage-chart manifest and markup meet size, accessibility, contrast, and motion constraints", () => {
  assert.ok(manifest.min_h >= 150, `expected min_h >= 150, got ${manifest.min_h}`);

  assert.match(html, /class="plot"[^>]*tabindex="0"/);
  assert.match(html, /class="plot"[^>]*aria-label=/);
  assert.match(html, /aria-live="polite"/);
  assert.match(html, /prefers-reduced-motion/);
  assert.doesNotMatch(html, /<svg[^>]*aria-hidden/);

  const styleBlock = html.match(/<style>([\s\S]*?)<\/style>/i)?.[1] ?? "";
  assert.doesNotMatch(styleBlock, /var\(--t3\)/, "must not use low-contrast --t3 for text");

  const fontSizes = [...styleBlock.matchAll(/font-size:\s*(\d+(?:\.\d+)?)px/gi)].map((m) => Number(m[1]));
  assert.ok(fontSizes.length > 0, "expected explicit font-size rules");
  for (const px of fontSizes) {
    assert.ok(px >= 11, `found font-size ${px}px < 11px`);
  }
  const metaSize = styleBlock.match(/\.meta\s*\{[^}]*font-size:\s*(\d+(?:\.\d+)?)px/i);
  assert.ok(metaSize && Number(metaSize[1]) >= 12, ".meta font-size must be >= 12px");
});
