// The clock tile's own script, on a stand-in page.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const script = readFileSync(new URL("../modules/clock/index.html", import.meta.url), "utf8").match(/<script>\r?\n([\s\S]*?)<\/script>/)[1];

test("the clock follows the computer's time zone when that changes", () => {
  const els = {}, el = (id) => (els[id] ??= { textContent: "", innerHTML: "", hidden: false, classList: { toggle() {} }, querySelectorAll: () => [] });
  const zone = process.env.TZ;
  let tick, ready;
  try {
    process.env.TZ = "Europe/Paris";
    new Function("document", "HUD", script)({ getElementById: el }, { ready: (f) => { ready = f; }, onOpts() {}, every: (_, f) => { tick = f; }, esc: String });
    ready({ opts: { hour12: "24" } });
    process.env.TZ = "Asia/Singapore";
    tick();
    assert.equal(els.time.textContent, new Date().toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit", hour12: false }));
  } finally { if (zone === undefined) delete process.env.TZ; else process.env.TZ = zone; }
});
