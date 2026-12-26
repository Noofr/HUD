import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const MODULES_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "modules");
const EXPECTED_MODULES = [
  "usage",
  "usage-chart",
  "agents",
  "activity",
  "git",
  "machines",
  "clock",
  "notes",
  "feed",
];
const VALID_TOPICS = new Set([
  "state",
  "history",
  "system",
  "projects",
  "usage_series",
  "activity",
  "git",
  "feed",
]);
const VALID_OPT_TYPES = new Set(["text", "number", "select", "toggle"]);
const FORBIDDEN_PATTERNS = [
  "fetch(",
  "XMLHttpRequest",
  "http://",
  "https://",
  "allow-same-origin",
  "localStorage",
  "sessionStorage",
  "indexedDB",
];

const dirs = fs
  .readdirSync(MODULES_DIR, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name)
  .sort();

test("all nine expected built-in module folders exist", () => {
  for (const id of EXPECTED_MODULES) {
    assert.ok(dirs.includes(id), `missing built-in module folder: ${id}`);
  }
});

for (const folder of dirs) {
  test(`module ${folder}: valid module.json and entry`, () => {
    const modDir = path.join(MODULES_DIR, folder);
    const manifestPath = path.join(modDir, "module.json");
    assert.ok(fs.existsSync(manifestPath), `${folder}: missing module.json`);

    const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
    assert.equal(manifest.id, folder, `${folder}: id must equal folder`);
    assert.match(manifest.id, /^[a-z0-9_-]{1,40}$/);
    assert.equal(typeof manifest.name, "string");
    assert.ok(manifest.name.trim().length > 0, `${folder}: name must be non-empty`);
    assert.equal(typeof manifest.description, "string");
    assert.ok(manifest.description.trim().length > 0, `${folder}: description must be non-empty`);
    assert.equal(manifest.version, "1", `${folder}: version must be "1"`);
    assert.equal(typeof manifest.entry, "string");
    assert.ok(manifest.entry.length > 0 && !manifest.entry.includes(".."));

    const entryPath = path.resolve(modDir, manifest.entry);
    assert.ok(entryPath.startsWith(modDir + path.sep), `${folder}: entry escapes module dir`);
    for (const file of [manifest.entry, manifest.style].filter(Boolean)) assert.ok(fs.existsSync(path.join(modDir, file)), `${folder}: missing ${file}`);

    assert.ok(Array.isArray(manifest.data), `${folder}: data must be an array`);
    assert.equal(new Set(manifest.data).size, manifest.data.length, `${folder}: duplicate data topics`);
    const page = manifest.kind === "page";   // a part of the dashboard; everything else is a sandboxed frame
    for (const topic of page ? [] : manifest.data) {
      assert.ok(VALID_TOPICS.has(topic), `${folder}: unknown topic "${topic}"`);
    }

    assert.ok(
      Number.isInteger(manifest.min_h) && manifest.min_h > 0,
      `${folder}: min_h must be a positive integer`
    );
    assert.equal(typeof manifest.multiple, "boolean", `${folder}: multiple must be boolean`);

    assert.ok(Array.isArray(manifest.options), `${folder}: options must be an array`);
    const seenKeys = new Set();
    for (const opt of manifest.options) {
      assert.equal(typeof opt.key, "string");
      assert.ok(opt.key.length > 0 && !seenKeys.has(opt.key), `${folder}: invalid/duplicate option key`);
      seenKeys.add(opt.key);
      assert.equal(typeof opt.label, "string");
      assert.ok(opt.label.trim().length > 0, `${folder}: option ${opt.key} missing label`);
      assert.ok(VALID_OPT_TYPES.has(opt.type), `${folder}: option ${opt.key} invalid type ${opt.type}`);

      if (opt.type === "text") {
        assert.equal(typeof opt.default, "string", `${folder}: ${opt.key} default must be string`);
      } else if (opt.type === "number") {
        assert.equal(typeof opt.default, "number", `${folder}: ${opt.key} default must be number`);
      } else if (opt.type === "toggle") {
        assert.equal(typeof opt.default, "boolean", `${folder}: ${opt.key} default must be boolean`);
      } else if (opt.type === "select") {
        assert.ok(
          Array.isArray(opt.choices) && opt.choices.length > 0,
          `${folder}: ${opt.key} select needs non-empty choices`
        );
        assert.ok(
          opt.choices.includes(opt.default),
          `${folder}: ${opt.key} default must be in choices`
        );
      }
    }

    if (page) {
      const js = fs.readFileSync(entryPath, "utf8");
      assert.match(js, /^export function mount\(el, hud\) \{$/m, `${folder}: must export mount(el, hud)`);
      for (const bad of ["fetch(", "document.getElementById", "XMLHttpRequest"]) assert.ok(!js.includes(bad), `${folder}: "${bad}": a page module goes through its hud and its own box`);
      return;
    }

    const html = fs.readFileSync(entryPath, "utf8");
    assert.ok(
      html.trimStart().toLowerCase().startsWith("<!doctype html>"),
      `${folder}: must start with <!doctype html>`
    );
    assert.ok(html.includes('/modules/base.css'), `${folder}: must link /modules/base.css`);
    assert.ok(html.includes('/modules/sdk.js'), `${folder}: must load /modules/sdk.js`);

    for (const bad of FORBIDDEN_PATTERNS) {
      assert.ok(!html.includes(bad), `${folder}: forbidden token "${bad}" in ${manifest.entry}`);
    }

    const scripts = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/gi)];
    const inlineScripts = scripts.filter((m) => !/\bsrc\s*=/i.test(m[1]));
    assert.equal(inlineScripts.length, 1, `${folder}: expected exactly 1 inline <script>`);
    assert.doesNotThrow(() => new Function(inlineScripts[0][2]), `${folder}: inline script syntax error`);
  });
}
