import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { read } from "../dashboard/host.js";
import { createSettingsWatch } from "../settings-watch.js";

const main = readFileSync(new URL("../dashboard/main.js", import.meta.url), "utf8");

test("a dashboard read gives up after ten seconds", async (t) => {
  const controller = new AbortController();
  const timeout = t.mock.method(AbortSignal, "timeout", () => controller.signal);
  const fetch = t.mock.method(globalThis, "fetch", async () => ({
    ok: true, json: () => new Promise((_, reject) => controller.signal.addEventListener("abort", () => reject(controller.signal.reason))),
  }));
  const reading = read("/api/layout");
  await Promise.resolve();
  controller.abort();
  assert.equal(await reading, null);
  assert.deepEqual(timeout.mock.calls[0].arguments, [10000]);
  const [path, opts] = fetch.mock.calls[0].arguments;
  assert.equal(path, "/api/layout");
  assert.equal(opts.signal, controller.signal);
});

test("a failed synced layout read retries the same revision and applies settings once", async () => {
  const wire = main.match(/page\.settingsWatch = createSettingsWatch\(\{[\s\S]*?\n\}\);/)[0];
  const calls = [], timers = [], settings = { background: "solid" }, layout = { cols: [] };
  let available = false, reads = 0;
  const page = { store: { take: (l) => calls.push(l) } };
  const makeWatch = (opts) => createSettingsWatch({ ...opts, now: () => 0, setTimeout: (f) => timers.push(f) });
  new Function("page", "createSettingsWatch", "py", "read", "useSettings", wire)(
    page, makeWatch, () => ({ get_settings: async () => settings }),
    async () => { reads++; return available ? layout : null; }, (s) => calls.push(s),
  );
  await page.settingsWatch.seen(2);
  assert.deepEqual(calls, []);
  assert.equal(timers.length, 1);
  available = true;
  timers.shift()();
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(calls, [layout, settings]);
  await page.settingsWatch.seen(2);
  assert.equal(reads, 2);
  assert.deepEqual(timers, []);
});

test("the widget can be opened while the dashboard is still waiting for its layout", async () => {
  const boot = main.slice(main.indexOf("let earlyMode"), main.indexOf("page.topbar ="));
  const window = { hudEarlyFold: true }, notice = [], page = { mode: "dash" };
  let folds = 0;
  const setup = new Function("window", "page", "py", "toast", "hudLog", `return (async () => { ${boot} })();`);
  page.store = { load: async (waiting) => { waiting(); } };
  await setup(window, page, () => ({ async dashboard_folded() { folds++; } }), (...args) => notice.push(args), () => {});
  assert.equal(folds, 1, "an early press is handled before layout initialization");
  assert.equal(window.hudMode(), "widget");
  await window.hudMorph("dash");
  assert.equal(window.hudMode(), "dash");
  assert.equal(notice[0][2].action, "Back to widget");
  notice[0][2].onAction();
  assert.equal(folds, 2);
  assert.equal(window.hudMode(), "widget");
});
