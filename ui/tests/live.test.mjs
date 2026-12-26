import test from "node:test";
import assert from "node:assert";
import { createLive } from "../live.js";
import { createSettingsWatch } from "../settings-watch.js";

const flush = async () => { for (let i = 0; i < 20; i++) await new Promise((r) => setImmediate(r)); };

/** A clock whose timers run when it is moved. */
function clock() {
  let t = 0, seq = 0;
  const timers = new Map();
  return {
    now: () => t,
    setTimeout: (fn, ms) => { timers.set(++seq, { fn, at: t + ms }); return seq; },
    clearTimeout: (id) => timers.delete(id),
    async go(ms) {
      const end = t + ms;
      for (;;) {
        const next = [...timers].filter(([, x]) => x.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!next) break;
        t = next[1].at; timers.delete(next[0]); next[1].fn();
        await flush();
      }
      t = end;
      await flush();
    },
  };
}

function rig({ refuse = () => false } = {}) {
  const c = clock(), lines = [];
  const live = createLive({
    now: c.now, setTimeout: c.setTimeout, clearTimeout: c.clearTimeout,
    connect: async function* (topics, signal) {
      const line = { topics, queue: [], wake: null, open: true, at: c.now() };
      lines.push(line);
      signal.addEventListener("abort", () => { line.open = false; line.wake?.(); });
      if (refuse(lines.length)) { line.open = false; throw new Error("refused"); }
      for (;;) {
        while (line.queue.length) { const x = line.queue.shift(); if (x === null) { line.open = false; return; } yield x; }
        if (signal.aborted) throw new Error("aborted");
        await new Promise((r) => { line.wake = r; });
      }
    },
  });
  const say = async (x, line = lines.at(-1)) => { line.queue.push(x); line.wake?.(); await flush(); };
  const tell = (t, v, s) => say(new TextEncoder().encode(JSON.stringify({ t, v, ...(s ? { s } : {}) }) + "\n"));
  const page = (want = []) => {
    const got = [];
    const p = live.join({ value: (t, v) => got.push([t, v]), down: () => got.push("down") });
    p.want(want);
    return Object.assign(p, { got });
  };
  return { c, live, lines, say, tell, page, open: () => lines.filter((l) => l.open) };
}

test("all_pages_share_one_line_and_get_only_what_they_want", async () => {
  const r = rig(), a = r.page(["state"]), b = r.page(["system", "state"]);
  await r.c.go(100);
  assert.deepStrictEqual(r.lines.map((l) => l.topics), [["state", "system"]]);
  await r.tell("state", { n: 1 });
  await r.tell("system", { cpu: 5 });
  assert.deepStrictEqual(a.got, [["state", { n: 1 }]]);
  assert.deepStrictEqual(b.got, [["state", { n: 1 }], ["system", { cpu: 5 }]]);
});

test("the_line_is_opened_again_only_when_the_wanted_set_changes", async () => {
  const r = rig(), a = r.page(["state", "media"]), b = r.page(["state"]);
  await r.c.go(100);
  a.want(["media", "state"]); b.want(["state", "state"]);
  await r.c.go(100);
  assert.equal(r.lines.length, 1);
  b.want(["state", "git?for=module"]);
  await r.c.go(100);
  assert.deepStrictEqual([r.lines.length, r.open().length, r.lines[1].topics], [2, 1, ["git?for=module", "media", "state"]]);
  a.want([]); b.want([]);
  await r.c.go(60000);
  assert.deepStrictEqual([r.lines.length, r.open().length], [2, 0], "nobody wants anything: no line, no retry");
  assert.ok(![...a.got, ...b.got].includes("down"));
  b.want(["state"]);
  await r.c.go(100);
  assert.equal(r.open().length, 1);
});

test("a_page_that_comes_later_gets_the_value_already_known", async () => {
  const r = rig(), a = r.page(["state"]);
  await r.c.go(100);
  await r.tell("state", { now: 50, n: 1 });
  await r.c.go(3000);
  const b = r.page(["state"]);
  await flush();
  assert.deepStrictEqual([r.lines.length, b.got], [1, [["state", { now: 53, n: 1 }]]]);
  assert.equal(a.got.length, 1);
});

test("a_page_that_left_gets_nothing", async () => {
  const r = rig(), a = r.page(["state"]), b = r.page(["state"]);
  await r.c.go(100);
  a.leave(); a.want(["state", "git"]);
  await r.c.go(100);
  await r.tell("state", { n: 1 });
  assert.deepStrictEqual([a.got, b.got.length, r.lines.length], [[], 1, 1]);
});

test("lines_and_letters_cut_in_the_middle_are_put_together", async () => {
  const r = rig(), a = r.page(["state"]);
  await r.c.go(100);
  const bytes = new TextEncoder().encode('{"t":"state","v":{"title":"Überbau 日本"}}\n\n{"t":"state","v":2}\n{"t":"sta');
  for (const x of bytes) r.lines[0].queue.push(Uint8Array.of(x));
  await r.say(new TextEncoder().encode('te","v":3}\nnot json\n'));
  assert.deepStrictEqual(a.got, [["state", { title: "Überbau 日本" }], ["state", 2], ["state", 3]]);
});

test("an_answer_that_failed_comes_as_null", async () => {
  const r = rig(), a = r.page(["media?from=PC"]);
  await r.c.go(100);
  await r.tell("media?from=PC", { error: "peer" }, 502);
  assert.deepStrictEqual(a.got, [["media?from=PC", null]]);
});

test("a_lost_line_is_reported_once_and_retried_with_growing_waits", async () => {
  const r = rig({ refuse: (n) => n > 1 && n < 8 }), a = r.page(["state"]), rest = r.page([]);
  await r.c.go(100);
  await r.tell("state", { n: 1 });
  const from = r.c.now();
  await r.say(null);
  assert.deepStrictEqual(a.got, [["state", { n: 1 }], "down"]);
  await r.c.go(60000);
  assert.deepStrictEqual(r.lines.slice(1).map((l) => l.at - from), [1000, 3000, 7000, 15000, 25000, 35000, 45000]);
  assert.deepStrictEqual(rest.got, [], "a resting page is not told");
  const late = r.page(["state"]);
  await flush();
  assert.deepStrictEqual(late.got, [], "nothing old after a loss");
  await r.tell("state", { n: 2 });
  await r.say(null);
  await r.c.go(1000);
  assert.equal(r.lines.length, 9, "a line that worked starts the waits again at one second");
});

test("a_line_that_says_nothing_for_25_seconds_is_lost", async () => {
  const r = rig(), a = r.page(["state"]);
  await r.c.go(100);
  for (let i = 0; i < 5; i++) { await r.c.go(10000); await r.say(new TextEncoder().encode("\n")); }
  assert.deepStrictEqual([r.lines.length, a.got], [1, []]);
  await r.c.go(24999);
  assert.equal(r.open().length, 1);
  await r.c.go(1);
  assert.deepStrictEqual([r.open().length, a.got.includes("down")], [0, true]);
  await r.c.go(1000);
  assert.equal(r.open().length, 1);
});

test("a_page_that_fails_does_not_starve_the_others", async () => {
  const r = rig();
  r.live.join({ value() { throw new Error("gone"); }, down() { throw new Error("gone"); } }).want(["state"]);
  const b = r.page(["state"]);
  await r.c.go(100);
  await r.tell("state", 1);
  await r.say(null);
  assert.deepStrictEqual(b.got, [["state", 1], "down"]);
});

test("latest_waits_for_the_first_value_and_keeps_its_clock_right", async () => {
  const r = rig(), a = r.page(["state", "git"]);
  await r.c.go(100);
  const first = a.latest("state");
  await r.tell("state", { now: 100.5, n: 1 });
  assert.deepStrictEqual(await first, { now: 100.5, n: 1 });
  await r.c.go(4000);
  assert.deepStrictEqual(await a.latest("state"), { now: 104.5, n: 1 });
  await r.tell("git", { repos: [] });
  assert.deepStrictEqual(await a.latest("git"), { repos: [] });
});

/* ---- the settings watcher no longer gets a call every second ---- */
test("latest_gives_up_when_the_value_can_no_longer_come", async () => {
  const r = rig(), a = r.page(["git"]), b = r.page(["git", "media"]);
  await r.c.go(100);
  const how = (p) => { const x = {}; p.then((v) => { x.v = v; }, () => { x.failed = true; }); return x; };
  const dropped = how(a.latest("git")), other = how(b.latest("git"));
  a.want([]);
  await flush();
  assert.deepStrictEqual([dropped, other], [{ failed: true }, {}], "only the page that dropped it stops waiting");
  await r.c.go(100);
  await r.tell("git", null, 503);
  assert.deepStrictEqual(other, { failed: true }, "the server could not answer");
  const again = how(b.latest("git"));
  await flush();
  assert.deepStrictEqual(again, { failed: true }, "and says so only once, so there is nothing to wait for");
  const lost = how(b.latest("media"));
  await r.say(null);
  assert.deepStrictEqual(lost, { failed: true });
  const left = how(b.latest("media"));
  b.leave();
  await flush();
  assert.deepStrictEqual(left, { failed: true });
  const never = how(r.page(["state"]).latest("git"));
  await flush();
  assert.deepStrictEqual(never, { failed: true }, "a page waits only for what it wants");
});

test("what_an_old_line_still_had_in_hand_is_dropped", async () => {
  const r = rig(), got = [];
  const p = r.live.join({ value: (t, v) => { got.push([t, v]); if (t === "state") p.want(["state"]); }, down() {} });
  p.want(["state", "media?from=PC"]);
  await r.c.go(100);
  await r.say(new TextEncoder().encode('{"t":"state","v":1}\n{"t":"media?from=PC","v":2}\n'));
  assert.deepStrictEqual(got, [["state", 1]]);
  p.want(["state", "media?from=PC"]);
  await r.c.go(100);
  assert.deepStrictEqual(got.filter(([t]) => t !== "state"), [], "the machine that went away is not remembered");
});

test("a_settings_change_that_came_while_editing_is_applied_by_itself", async () => {
  const c = clock(), applied = [];
  const w = createSettingsWatch({ read: async () => "new", apply: (s) => { applied.push(s); }, now: c.now, setTimeout: c.setTimeout });
  w.editing();
  await w.seen(2);
  assert.deepStrictEqual(applied, []);
  await c.go(1600);
  assert.deepStrictEqual(applied, ["new"]);
  await c.go(60000);
  assert.equal(applied.length, 1);
});

test("a_settings_change_that_could_not_be_applied_is_tried_again", async () => {
  const c = clock();
  let busy = true, tries = 0;
  const w = createSettingsWatch({ read: async () => { if (tries === 0) { tries++; throw new Error("no answer"); } return 1; }, apply: () => { tries++; return busy ? false : undefined; }, now: c.now, setTimeout: c.setTimeout });
  await w.seen(1);
  await w.seen(2);
  await c.go(3200);
  assert.ok(tries >= 2);
  busy = false;
  await c.go(1600);
  const done = tries;
  await c.go(60000);
  assert.equal(tries, done);
});
