import test from "node:test";
import assert from "node:assert";
import { createBridge } from "../module-bridge.js";

const flush = () => new Promise((r) => setImmediate(r));
const TOPICS = new Map(Object.entries({ state: 2000, history: 15000, system: 3000, projects: 30000, usage_series: 60000, activity: 5000, git: 30000, feed: 10000 })
  .map(([name, every]) => [name, { name, every }]));
const STATE = {
  now: 5, machine: "mac", sessions: [], usage: {}, usage_by_machine: {}, peers: [], budgets: {},
  token: "SECRET",
  permissions: [{ id: "abc123", tool: "Bash", detail: "rm -rf /", description: "d", card: { title: "rm" },
    questions: [{}], suggestions: [1], session_id: "s1", cwd: "/a/b/proj/", machine: "mac", created: 3 }],
};

function rig({ fetch, save, web, closed } = {}) {
  const t = { now: 0, fetched: [], saved: [], asked: [] };
  const b = createBridge({
    topics: TOPICS,
    fetchTopic: async (topic, id, form) => { t.fetched.push(form === "module" ? [topic, id] : [topic, id, form]); return fetch ? fetch(topic, id) : topic === "state" ? STATE : { topic, id }; },
    fetchUrl: async (...ask) => { t.asked.push(ask); return web ? web(...ask) : { ok: true, status: 200, json: { from: ask } }; },
    saveData: (id, data) => { t.saved.push([id, data]); return save?.(); },
    closed, now: () => t.now, theme: () => ({ accent: "#fff" }),
  });
  const add = (id, data = ["state"], ready = true, more = {}) => {
    const out = [];
    b.attach({ id, manifest: { data, ...more }, opts: { o: id }, data: {}, post: (m) => out.push(m) });
    if (ready) { b.onMessage(id, { hud: 1, type: "ready" }); out.length = 0; }
    return out;
  };
  const say = async (id, msg) => { b.onMessage(id, { hud: 1, ...msg }); await flush(); };
  return { t, b, add, say };
}

test("init_carries_only_granted_topics", async () => {
  const { add, say } = rig();
  const out = add("a", ["state", "nope", "__proto__"], false);
  await say("a", { type: "ready" });
  assert.deepStrictEqual(out, [{ hud: 1, type: "init", id: "a", opts: { o: "a" }, data: {}, theme: { accent: "#fff" }, topics: ["state"] }]);
});

test("nothing_is_sent_or_done_before_ready", async () => {
  const { t, b, add, say } = rig();
  const out = add("a", ["state"], false);
  await say("a", { type: "sub", topic: "state" });
  await say("a", { type: "sub", topic: "nope" });
  await say("a", { type: "store", data: {} });
  b.setOpts("a", { x: 1 });
  await b.tick();
  assert.deepStrictEqual([out, t.fetched, t.saved], [[], [], []]);
});

test("refuses_unknown_and_ungranted_topics", async () => {
  const { t, b, add, say } = rig();
  const out = add("a", ["state", "constructor", "__proto__", "toString"]);
  for (const topic of ["nope", "__proto__", "constructor", "toString", "history"]) await say("a", { type: "sub", topic });
  await say("a", { type: "sub", topic: { toString: null } });
  await b.tick();
  assert.deepStrictEqual(out.map((m) => [m.for, m.error]), [["nope", "unknown"], ["__proto__", "unknown"],
    ["constructor", "unknown"], ["toString", "unknown"], ["history", "refused"], ["", "unknown"]]);
  assert.deepStrictEqual(t.fetched, []);
});

test("ignores_everything_else", async () => {
  const { t, b, add } = rig();
  const out = add("a", [...TOPICS.keys()]);
  const bad = [null, undefined, 1, "ready", [], { type: "sub", topic: "state" }, { hud: 2, type: "sub", topic: "state" },
    { hud: "1", type: "store", data: {} },
    ...["decide", "cancel", "resume", "launch", "open", "media", "save_settings", "fetch", "data", "init", "__proto__"]
      .map((type) => ({ hud: 1, type, topic: "state", data: { a: 1 }, id: "abc123", decision: "allow", url: "http://x" })),
    JSON.parse('{"__proto__":{"hud":1,"type":"sub","topic":"state"}}')];
  for (const m of bad) b.onMessage("a", m);
  for (const id of ["ghost", "__proto__", "constructor"]) b.onMessage(id, { hud: 1, type: "sub", topic: "state" });
  await b.tick();
  assert.deepStrictEqual([out, t.fetched, t.saved], [[], [], []]);
});

test("shared_topic_is_fetched_once_and_polled_by_interval", async () => {
  const { t, b, add, say } = rig();
  const x = add("a"), y = add("b"), z = add("c", ["history"]);
  await say("a", { type: "sub", topic: "state" });
  await say("b", { type: "sub", topic: "state" });
  assert.deepStrictEqual(t.fetched, [["state", null]]);
  assert.deepStrictEqual([x.length, y.length, z.length], [1, 1, 0]);
  t.now = 1999; await b.tick(); assert.strictEqual(t.fetched.length, 1);
  t.now = 2000; await b.tick(); assert.strictEqual(t.fetched.length, 2);
  await say("a", { type: "unsub", topic: "state" });
  await say("b", { type: "unsub", topic: "state" });
  t.now = 9000; await b.tick(); assert.strictEqual(t.fetched.length, 2);
});

test("feed_never_crosses_frames", async () => {
  const { t, b, add, say } = rig();
  const x = add("a", ["feed"]), y = add("b", ["feed"]);
  await say("a", { type: "sub", topic: "feed", id: "b" });
  assert.deepStrictEqual(y, []);
  await say("b", { type: "sub", topic: "feed" });
  t.now = 10000; await b.tick();
  assert.deepStrictEqual(t.fetched.map((f) => f[1]), ["a", "b", "a", "b"]);
  assert.ok(x.length === 2 && x.every((m) => m.value.id === "a"));
  assert.ok(y.length === 2 && y.every((m) => m.value.id === "b"));
});

test("late_feed_reply_is_dropped_after_new_opts_or_reattach", async () => {
  let release;
  const { b, add, say } = rig({ fetch: () => new Promise((r) => { release = r; }) });
  const x = add("a", ["feed"]);
  await say("a", { type: "sub", topic: "feed" });
  b.setOpts("a", { url: "new" });
  release({ old: 1 }); await flush();
  assert.deepStrictEqual(x, [{ hud: 1, type: "opts", opts: { url: "new" } }]);
  const tick = b.tick();
  const y = add("a", ["feed"]);
  release({ old: 2 }); await tick;
  assert.deepStrictEqual(y, []);
});

test("paused_bridge_does_not_fetch", async () => {
  const { t, b, add, say } = rig();
  add("a");
  b.setPaused(true);
  await say("a", { type: "sub", topic: "state" });
  await b.tick();
  assert.deepStrictEqual(t.fetched, []);
  b.setPaused(false); await b.tick();
  assert.strictEqual(t.fetched.length, 1);
});

test("failed_or_empty_fetch_posts_nothing_and_retries", async () => {
  let n = 0;
  const { t, b, add, say } = rig({ fetch: () => { if (++n === 1) throw new Error("http://x?token=SECRET"); return n === 2 ? undefined : { f: () => 1, ok: 1 }; } });
  const out = add("a", ["system"]);
  await say("a", { type: "sub", topic: "system" });
  await b.tick();
  t.now = 3000; await b.tick();
  assert.deepStrictEqual(out, []);
  t.now = 6000; await b.tick();
  assert.deepStrictEqual(out, [{ hud: 1, type: "data", topic: "system", value: { ok: 1 } }]);
});

test("store_refuses_non_objects_and_oversize", async () => {
  const { t, add, say } = rig();
  const out = add("a");
  const loop = {}; loop.self = loop;
  for (const data of [null, undefined, 1, "x", [1], new Map(), loop, { n: 1n }, { toJSON: () => undefined }]) await say("a", { type: "store", data });
  assert.ok(out.length === 9 && out.every((m) => m.for === "store" && m.error === "refused"));
  await say("a", { type: "store", data: { s: "x".repeat(16384 - 8 + 1) } });
  assert.strictEqual(out.at(-1).error, "too_big");
  assert.deepStrictEqual(t.saved, []);
  await say("a", { type: "store", data: { s: "x".repeat(16384 - 8) } });
  assert.strictEqual(t.saved.length, 1);
});

test("store_only_touches_its_own_entry", async () => {
  const { t, add, say } = rig();
  add("a"); add("b");
  await say("a", { type: "store", id: "b", data: JSON.parse('{"id":"b","type":"need","__proto__":{"polluted":1}}') });
  assert.deepStrictEqual(t.saved.map((s) => s[0]), ["a"]);
  assert.strictEqual({}.polluted, undefined);
});

test("store counts UTF-8 bytes at the server limit", async () => {
  const { t, add, say } = rig();
  const out = add("a");
  await say("a", { type: "store", data: { s: "😀".repeat(4095) } });
  assert.strictEqual(out.at(-1).error, "too_big");
  assert.strictEqual(t.saved.length, 0);
  await say("a", { type: "store", data: { s: "😀".repeat(4094) } });
  assert.strictEqual(t.saved.length, 1);
});

test("a refused save reports the error and leaves the last accepted data in the bridge", async () => {
  const { add, say } = rig({ save: () => Promise.reject(new Error("refused")) });
  const out = add("notes");
  await say("notes", { type: "store", data: { text: "refused" } });
  assert.deepStrictEqual(out.at(-1), { hud: 1, type: "error", for: "store", error: "refused" });
  await say("notes", { type: "ready" });
  assert.deepStrictEqual(out.at(-1).data, {});
});

test("flush hands over the pending note before the bridge would save it", async () => {
  let accept;
  const { t, b, add, say } = rig({ save: () => new Promise((done) => { accept = done; }) });
  add("notes");
  await say("notes", { type: "store", data: { text: "Some words" } });
  accept();
  await say("notes", { type: "store", data: { text: "Some words and more" } });
  assert.strictEqual(t.saved.length, 1);
  const saving = b.flush("notes");
  assert.deepStrictEqual(t.saved.at(-1), ["notes", { text: "Some words and more" }]);
  accept();
  assert.strictEqual(await saving, true);
});

test("flush ends for a tile that stores something new during every save", async () => {
  let rounds = 0, ask;
  const { b, add, say } = rig({ save: async () => { if (++rounds < 50) ask(); } });
  add("a");
  ask = () => b.onMessage("a", { hud: 1, type: "store", data: { rounds } });
  await say("a", { type: "store", data: { rounds } });
  await b.flush("a");
  assert.ok(rounds < 10, `${rounds} saves before the end`);
});

test("store_saves_once_a_second_latest_wins", async () => {
  const { t, b, add, say } = rig();
  add("a");
  for (const n of [1, 2, 3]) await say("a", { type: "store", data: { n } });
  assert.deepStrictEqual(t.saved, [["a", { n: 1 }]]);
  t.now = 999; await b.tick(); assert.strictEqual(t.saved.length, 1);
  t.now = 1000; await b.tick(); await b.tick();
  assert.deepStrictEqual(t.saved, [["a", { n: 1 }], ["a", { n: 3 }]]);
  await say("a", { type: "store", data: { n: 4 } });
  b.detach("a");
  assert.deepStrictEqual(t.saved.at(-1), ["a", { n: 4 }]);
});

test("failed_save_is_reported_not_thrown", async () => {
  const { add, say } = rig({ save: () => Promise.reject(new Error("disk")) });
  const out = add("a");
  await say("a", { type: "store", data: {} });
  assert.deepStrictEqual(out, [{ hud: 1, type: "error", for: "store", error: "refused" }]);
});

test("paused_posts_pause_to_ready_and_late_ready_frames", async () => {
  const { b, add, say } = rig();
  const a = add("a");
  const late = add("b", ["state"], false);
  b.setPaused(true);
  assert.deepStrictEqual(a, [{ hud: 1, type: "pause", on: true }]);
  assert.deepStrictEqual(late, []);
  await say("b", { type: "ready" });
  assert.deepStrictEqual(late.slice(1), [{ hud: 1, type: "pause", on: true }]);
  b.setPaused(false);
  assert.deepStrictEqual(a.at(-1), { hud: 1, type: "pause", on: false });
  assert.deepStrictEqual(late.at(-1), { hud: 1, type: "pause", on: false });
});

const WEB = { id: "weather", form: "web", hosts: ["api.example.com"] };

test("a_tile_asks_only_for_its_own_addon", async () => {
  const { t, add, say } = rig();
  const x = add("a", [], true, WEB), y = add("b", [], true, { ...WEB, id: "rain" }), z = add("c");
  await say("a", { type: "fetch", n: 1, url: "https://api.example.com/x", addon: "rain", tile: "b", id: "b" });
  assert.deepStrictEqual(t.asked, [["weather", "a", "https://api.example.com/x"]]);
  assert.deepStrictEqual(x, [{ hud: 1, type: "fetched", n: 1, value: { ok: true, status: 200, json: { from: t.asked[0] } } }]);
  assert.deepStrictEqual(y, []);
  await say("c", { type: "fetch", n: 1, url: "https://api.example.com/x" });
  assert.deepStrictEqual([z, t.asked.length], [[{ hud: 1, type: "fetched", n: 1, value: { ok: false, error: "not allowed" } }], 1], "it named no website");
  for (const bad of [{ url: 5 }, { url: "x".repeat(2001) }, {}]) await say("a", { type: "fetch", n: 2, ...bad });
  for (const n of [undefined, "1", 1.5, {}]) await say("a", { type: "fetch", n, url: "https://api.example.com/x" });
  assert.strictEqual(t.asked.length, 1);
  assert.deepStrictEqual(x.slice(1).map((m) => m.value.error), Array(3).fill("not allowed"));
});

test("an_answer_for_a_tile_that_started_again_is_dropped", async () => {
  let release;
  const { add, say } = rig({ web: () => new Promise((r) => { release = r; }) });
  const x = add("a", [], true, WEB);
  await say("a", { type: "fetch", n: 1, url: "https://api.example.com/x" });
  const y = add("a", [], true, WEB);
  release({ ok: true, status: 200, text: "old" });
  await flush();
  assert.deepStrictEqual([x, y], [[], []]);
});

test("nothing_is_fetched_while_the_page_rests", async () => {
  const { t, b, add, say } = rig();
  const x = add("a", [], true, WEB);
  b.setPaused(true);
  await say("a", { type: "fetch", n: 7, url: "https://api.example.com/x" });
  assert.deepStrictEqual([t.asked, x.at(-1)], [[], { hud: 1, type: "fetched", n: 7, value: { ok: false, error: "paused" } }]);
});

test("a_failed_or_flooding_request_is_answered", async () => {
  const waiting = [];
  const { t, add, say } = rig({ web: () => new Promise((_, no) => waiting.push(no)) });
  const x = add("a", [], true, WEB);
  for (let n = 1; n <= 12; n++) await say("a", { type: "fetch", n, url: "https://api.example.com/x" });
  assert.deepStrictEqual([t.asked.length, x.map((m) => [m.n, m.value.error])], [10, [[11, "too many requests"], [12, "too many requests"]]]);
  waiting.forEach((no) => no(new Error("http://127.0.0.1/?token=SECRET")));
  await flush();
  assert.deepStrictEqual(x.at(-1), { hud: 1, type: "fetched", n: 10, value: { ok: false, error: "request failed" } });
});

test("web_and_module_forms_do_not_mix", async () => {
  const { t, b, add, say } = rig({ fetch: (topic, id) => ({ form: t.fetched.at(-1)[2] || "module" }) });
  const x = add("a", ["state"], true, WEB), y = add("b");
  await say("a", { type: "sub", topic: "state" });
  await say("b", { type: "sub", topic: "state" });
  assert.deepStrictEqual(t.fetched, [["state", null, "web"], ["state", null]]);
  assert.deepStrictEqual([x, y].map((o) => o.map((m) => m.value.form)), [["web"], ["module"]]);
  const z = add("c", ["state"], true, { ...WEB, hosts: [] });
  await say("c", { type: "sub", topic: "state" });
  assert.deepStrictEqual(z.map((m) => m.value.form), ["web"], "also before its websites are allowed");
  assert.deepStrictEqual(b.topics(), [{ topic: "state", form: "web" }, { topic: "state", form: "module" }]);
});

test("where_something_could_get_out_an_installed_addon_sees_less", async () => {
  for (const [closed, rev, form] of [[true, "1a2b", "module"], [false, "1a2b", "web"], [undefined, "1a2b", "web"], [false, undefined, "module"]]) {
    const { b, add, say } = rig({ closed });
    add("a", ["state"], true, { id: "weather", form: "module", hosts: [], rev });
    await say("a", { type: "sub", topic: "state" });
    assert.deepStrictEqual(b.topics(), [{ topic: "state", form }], `closed ${closed}, rev ${rev}`);
  }
});

test("fetch_that_failed_because_of_pause_retries_on_first_tick_after_wake", async () => {
  let rejectFetch;
  const { t, b, add, say } = rig({ fetch: () => new Promise((_, rej) => { rejectFetch = rej; }) });
  add("a", ["system"]);
  await say("a", { type: "sub", topic: "system" });
  assert.strictEqual(t.fetched.length, 1);
  b.setPaused(true);
  rejectFetch(new Error("paused"));
  await flush();
  b.setPaused(false);
  t.now = 100;
  b.tick();   // the second answer never comes
  await flush();
  assert.strictEqual(t.fetched.length, 2);
});
