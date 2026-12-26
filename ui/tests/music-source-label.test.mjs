// In a low music tile there is no room above the title for the machine's name. It may go only for this machine: the buttons
// of another one's player must never be shown without saying whose they are.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (name) => readFileSync(new URL(`../modules/music/${name}`, import.meta.url), "utf8");

test("a low tile hides the machine's name only when it is this machine", () => {
  const hidden = [...read("module.css").matchAll(/(\.msrc[^{}]*)\{ display: none; \}/g)].map((m) => m[1].trim());
  assert.deepEqual(hidden, [".msrc.here:disabled"]);
  assert.match(read("module.js"), /srcBtn\.classList\.toggle\("here", pick\.machine === here\)/);
});
