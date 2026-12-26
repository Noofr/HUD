import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (file) => readFileSync(new URL(file, import.meta.url), "utf8"), css = read("../dashboard/page.css"), modules = read("../modules/base.css");
const GLASS = [7, 7, 10];
const mix = (top, under, a) => top.map((v, i) => v * a + under[i] * (1 - a));
const light = (c) => c.map((v) => (v / 255 <= 0.03928 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4))
  .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
const contrast = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

test("secondary text is readable on the glass over every wallpaper, black to white", () => {
  const dash = Number(css.match(/--dash: ([\d.]+)/)[1]);
  for (const from of [css, modules]) for (const name of ["t2", "t3"]) {
    const [r, g, b, a] = from.match(new RegExp(`--${name}: rgba\\(([^)]+)\\)`))[1].split(",").map(Number);
    for (const wall of [0, 40, 90, 128, 192, 255]) {
      const under = mix(GLASS, [wall, wall, wall], dash);
      const c = contrast(mix([r, g, b], under, a), under);
      assert.ok(c >= 4.5, `--${name} on wallpaper ${wall}: ${c.toFixed(2)}`);
    }
  }
});

test("the widget's text is readable over every wallpaper, black to white", () => {
  const html = read("../index.html"), bg = Number(html.match(/--bg: ([\d.]+)/)[1]);
  for (const name of ["text", "muted", "faint"]) {
    const text = html.match(new RegExp(`--${name}: #(..)(..)(..)`)).slice(1).map((h) => parseInt(h, 16));
    for (const wall of [0, 128, 255]) {
      const c = contrast(text, mix([11, 11, 14], [wall, wall, wall], bg));
      assert.ok(c >= 4.5, `--${name} on wallpaper ${wall}: ${c.toFixed(2)}`);
    }
  }
});
