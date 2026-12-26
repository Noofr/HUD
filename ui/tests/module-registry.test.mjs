import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";
import { registryOf, defaultOpts } from "../module-registry.js";

test("the_first_module_with_an_id_counts_and_only_the_huds_own_run_in_the_page", () => {
  const reg = registryOf([
    { id: "need", name: "Live", source: "builtin", kind: "page", multiple: true, url: "/modules/need/module.js" },
    { id: "need", name: "Evil Live", source: "custom", url: "/modules/custom/need/index.html" },
    { id: "clock", name: "Clock", source: "builtin", kind: "frame", multiple: true, url: "/modules/clock/index.html" },
    { id: "notes", name: "Notes", source: "custom", kind: "page", url: "/modules/custom/notes/index.html" },
    { id: "Bad Id!", name: "Invalid" }, null, 7,
  ]);
  assert.deepStrictEqual([...reg.values()].map((m) => [m.name, m.kind, !!m.multiple]), [["Live", "page", false], ["Clock", "frame", true], ["Notes", "frame", false]]);
  assert.strictEqual(registryOf(undefined).size, 0);
});

test("defaultOpts_reads_manifest_defaults", () => {
  const todo = JSON.parse(readFileSync(new URL("../modules/todo/module.json", import.meta.url)));
  assert.deepStrictEqual(defaultOpts(todo), { range: "week" });
  assert.deepStrictEqual(defaultOpts({}), {});
});
