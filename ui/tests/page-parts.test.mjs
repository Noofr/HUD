import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";

const DIR = new URL("../dashboard/", import.meta.url);
const files = readdirSync(DIR).filter((f) => f.endsWith(".js"));
const textOf = (f) => readFileSync(new URL(f, DIR), "utf8").replace(/\/\/.*/g, "");

test("every part of the page loads on its own", async () => {
  for (const f of files.filter((f) => f !== "main.js")) assert.ok(Object.keys(await import(new URL(f, DIR))).length, f);
});

// The parts only meet in `page`, so a name that is asked for and never given fails first on the user's screen.
test("what a part takes from the page is there", () => {
  const main = textOf("main.js"), start = main.indexOf("const page = {"), body = main.slice(start + 14, main.indexOf("\n};", start));
  const given = new Set([...body.matchAll(/(?:^|[\s,{])(?:get |async )?([A-Za-z_]\w*)(?=\s*[:(,}])/g)].map((m) => m[1]));
  const taken = [];
  for (const f of files) {
    const text = textOf(f);
    for (const m of text.matchAll(/\bpage\.(\w+)(?=\s*=[^=]|\s*,[^;]*\]\s*=\s*await|\]\s*=\s*await)/g)) given.add(m[1]);
    for (const m of text.matchAll(/\bpage\??\.(\w+)/g)) taken.push([m[1], f]);
    for (const m of text.matchAll(/const \{([^}]*)\} = page\b/g)) for (const n of m[1].split(",")) taken.push([n.split(":")[0].trim(), f]);
  }
  assert.ok(taken.length > 100);
  assert.deepEqual(taken.filter(([n]) => !given.has(n)), []);
});

const UI = new URL("../", import.meta.url);
const styles = readdirSync(UI, { recursive: true }).filter((f) => /\.(css|html)$/.test(f) && !f.startsWith("vendor")).map((f) => [f, readFileSync(new URL(f.replaceAll("\\", "/"), UI), "utf8")]);

// A browser drops the whole line then, and falls back to a font of its own.
test("no style asks for an inherited family within a font line", () => {
  assert.ok(styles.length > 20);
  for (const [f, text] of styles) assert.doesNotMatch(text, /[\s;{]font:\s*[^;}]*\S\s+inherit/, f);
});

// Windows's font needs lines of 1.25 for the lower part of a g.
test("a low line that hides what overflows has room below for the letters", () => {
  const low = styles.flatMap(([f, text]) => [...text.matchAll(/([^{};\n]*)\{([^{}]*)\}/g)]
    .filter(([, , rule]) => /overflow(-y)?:\s*(hidden|clip)/.test(rule) && Number(rule.match(/line-height:\s*([\d.]+)\s*(;|$)/)?.[1] ?? 2) < 1.25 && !/padding-bottom:/.test(rule))
    .map(([, name]) => `${f}: ${name.trim()}`));
  assert.deepEqual(low, []);
});
