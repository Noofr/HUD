// Runs the widget page's own script with a stand-in page: a permission answer that did not get through must be possible again.
import test from "node:test";
import assert from "node:assert";
import vm from "node:vm";
import { readFileSync } from "node:fs";
import * as PERM from "../perm-answers.js";
import * as CARD from "../perm-card.js";

const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
const script = html.match(/<script>\r?\n(const TOKEN[\s\S]*?)<\/script>/)[1];
const REQUEST = { id: "r1", machine: "mac", session_id: "s", tool: "Bash", detail: "ls", description: "", cwd: "/w", created: 1000 };
let clock = 0;
const LATER = { ...PERM, createSteady: () => PERM.createSteady({ now: () => (clock += 1000) }) };   // the user takes a second for everything
const settle = () => new Promise((done) => setTimeout(done, 20));

function open(answer) {
  const page = { drawn: 0, asked: [], sent: [], fetched: 0, later: 0 }, byId = new Map(), ticks = [];
  const blank = new Proxy(() => {}, { get: (_, k) => (k === Symbol.toPrimitive ? () => 0 : k === Symbol.iterator ? undefined : blank), apply: () => blank, set: () => true });
  const element = (sel) => {
    const heard = {}, own = {
      heard, dataset: {}, scrollTop: 0, clientWidth: 300, clientHeight: 400, offsetWidth: 300, offsetHeight: 400,
      addEventListener: (name, f) => { (heard[name] ??= []).push(f); }, querySelectorAll: () => [], querySelector: () => null,
      getBoundingClientRect: () => ({ left: 0, top: 0, right: 300, bottom: 400, width: 300, height: 400 }), getAnimations: () => [], setAttribute() {},
      classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
      set innerHTML(v) { if (sel === "#main") page.drawn++; }, get innerHTML() { return ""; },
    };
    return new Proxy(own, { get: (o, k) => (k in o ? o[k] : blank), set: (o, k, v) => { o[k] = v; return true; } });
  };
  const $ = (sel) => { if (!byId.has(sel)) byId.set(sel, element(sel)); return byId.get(sel); };
  const none = { input: 0, output: 0, cache_read: 0, cache_write: 0, weighted: 0 };
  const state = { now: 1001, machine: "mac", sessions: [], permissions: [REQUEST], budgets: {}, limits: null, peers: [], usage: { five_hour: none, week: none } };
  const box = {
    console, Map, Set, Math, Date, JSON, Promise, performance: { now: () => performance.now() + page.later }, URLSearchParams, location: { hash: "#t", search: "" }, innerWidth: 300, innerHeight: 400, devicePixelRatio: 1,
    document: { hidden: false, body: element("body"), documentElement: element("html"), querySelector: $, querySelectorAll: () => [], getElementById: (id) => $("#" + id), addEventListener() {}, createElement: () => element("") },
    addEventListener() {}, matchMedia: () => ({ matches: true }), requestAnimationFrame() {}, setTimeout, clearTimeout, setInterval: (f, ms) => { if (ms === 1000) ticks.push(f); }, getComputedStyle: () => blank, Image: function () { return blank; }, Path2D: function () { return blank; },
    fetch: async (path, opts) => {
      if (path === "/api/state") page.fetched++;
      if (!path.startsWith("/api/permission/")) return { ok: true, json: async () => structuredClone(state) };
      page.asked.push(path);
      page.sent.push(JSON.parse(opts.body));
      return answer();
    },
  };
  box.window = box.globalThis = box;
  vm.runInContext(script, vm.createContext(box), { filename: "index.html" });
  page.run = (code, arg) => { box.arg = arg; return vm.runInContext(code, box); };
  page.state = state;
  page.tick = async () => { ticks.forEach((f) => f()); await settle(); };
  page.click = async (data, { rich = false, reason = null } = {}) => {   // on a button of the request's card; reason: what stands in the box
    const card = { dataset: { id: "r1", machine: "mac", key: "mac:r1", card: rich ? "1" : undefined }, style: {}, querySelectorAll: () => [], querySelector: (sel) => (reason !== null && sel === ".pc-reason-in" ? { value: reason } : null) };
    const button = { dataset: data }, target = { closest: (sel) => (sel === (data.act ? "button[data-act]" : "button[data-d]") ? button : /^button/.test(sel) ? null : sel.startsWith(".perm") || sel.includes("data-id") || sel === ".card" ? card : null) };
    for (const f of $("#main").heard.click) await Promise.resolve(f({ target })).catch(() => {});
    await settle();
  };
  return page;
}

test("the card is not redrawn while nothing changes", async () => {
  const page = open(async () => ({ json: async () => ({ ok: true }) }));
  await settle();
  const drawn = page.drawn;
  assert.ok(drawn > 0);
  await page.tick();
  assert.strictEqual(page.drawn, drawn);
});

for (const [name, answer] of [["the server is unreachable", async () => { throw new Error("offline"); }], ["the server refuses", async () => ({ json: async () => ({ ok: false }) })]]) {
  test(`the buttons come back when ${name}`, async () => {
    const page = open(answer);
    await settle();
    const drawn = page.drawn;
    await page.click({ d: "allow" });
    assert.deepStrictEqual(page.asked, ["/api/permission/r1/decide"]);
    await page.tick();
    assert.ok(page.drawn > drawn, "the card still shows its switched-off buttons");
  });
}

test("on the live line an answer asks for nothing and leaves the shared state as it came", async () => {
  const page = open(async () => ({ ok: true, json: async () => ({ ok: true }) }));
  await settle();
  const before = page.fetched, shared = structuredClone(page.state);
  page.run("window.hudPerm = arg", LATER);
  page.run("line = { want() {} }; fromLine(arg)", shared);
  await page.click({ d: "allow" });
  await page.tick();
  assert.strictEqual(page.fetched, before);
  assert.deepStrictEqual(shared, page.state, "other pages get the same object");
  assert.strictEqual(page.run("latest.permissions.length"), 0, "the answered request is gone at once");
  page.run("fromLine(arg)", { ...structuredClone(page.state), permissions: [] });
  assert.strictEqual(page.run("permGone.size"), 0);
});

test("a first question that comes back late does not undo what the line said", async () => {
  const page = open(async () => ({ ok: true, json: async () => ({ ok: true }) }));
  page.run("line = { want() {} }; fromLine(arg)", { ...structuredClone(page.state), permissions: [] });
  await settle();   // now the first fetch is back, with the request
  assert.strictEqual(page.run("latest.permissions.length"), 0);
});

test("a question the terminal did not get back stays here", async () => {
  for (const [ok, left] of [[false, 1], [true, 0]]) {
    const page = open(async () => ({ ok: true, json: async () => ({ ok }) }));
    await settle();
    page.run("window.hudPerm = arg", LATER);
    page.run("line = { want() {} }; fromLine(arg)", { ...structuredClone(page.state), permissions: [{ ...REQUEST, tool: "AskUserQuestion", questions: [{ question: "Which?", options: [{ label: "A" }] }] }] });
    await page.click({ act: "terminal" });
    assert.deepStrictEqual(page.asked, ["/api/permission/r1/cancel"]);
    assert.strictEqual(page.run("latest.permissions.length"), left);
  }
});

test("a click cannot answer a request that came up under the pointer just now", async () => {
  const page = open(async () => ({ ok: true, json: async () => ({ ok: true }) }));
  await settle();
  let t = 0;
  page.run("window.hudPerm = arg", { ...PERM, createSteady: () => PERM.createSteady({ now: () => t }) });
  const other = { ...REQUEST, id: "r0" }, news = (...permissions) => page.run("line = { want() {} }; fromLine(arg)", { ...structuredClone(page.state), permissions });
  news(other);
  news(other, REQUEST);
  t = 1000;
  news(REQUEST);
  t = 1200;
  await page.click({ d: "allow" });
  assert.deepStrictEqual(page.asked, []);
  t = 1500;
  await page.click({ d: "allow" });
  assert.deepStrictEqual(page.asked, ["/api/permission/r1/decide"]);
});

test("a new request goes below the ones that are there", async () => {
  const page = open(async () => ({ ok: true, json: async () => ({ ok: true }) }));
  await settle();
  page.run("window.hudPerm = arg", LATER);
  const news = (...ids) => page.run("line = { want() {} }; fromLine(arg); latest.permissions.map((p) => p.id).join()", { ...structuredClone(page.state), permissions: ids.map((id) => ({ ...REQUEST, id })) });
  assert.strictEqual(news("r0", "r1"), "r1,r0");
  assert.strictEqual(news("r2", "r0"), "r0,r2");
});

test("an answer that came too late does not look like one that counted: the header says so for some seconds", async () => {
  const ask = { ...REQUEST, tool: "AskUserQuestion", questions: [{ question: "Which?", options: [{ label: "A" }] }] };
  for (const [request, data, rich] of [[REQUEST, { d: "allow" }], [REQUEST, { act: "allow" }, true], [ask, { act: "send" }]]) {
    let ok = false;
    const page = open(async () => ({ json: async () => ({ ok }) })), header = () => page.run(`$("#status").textContent`);
    await settle();
    page.run("window.hudPerm = arg", LATER);
    page.run("window.hudPermCard = arg", CARD);
    const news = (...permissions) => page.run("line = { want() {} }; fromLine(arg)", { ...structuredClone(page.state), permissions });
    news(request);
    page.run(`permSel.set("mac:r1", [[0]])`);
    await page.click(data, { rich });
    assert.strictEqual(page.sent.length, 1);
    news();
    assert.strictEqual(header(), "Answer did not count", JSON.stringify(data));
    page.later += 10_000;
    news();
    assert.strictEqual(header(), "No active sessions");
    for (ok of [false, true]) {   // the second one counts, right after one that did not
      news(request);
      page.run(`permSel.set("mac:r1", [[0]])`);
      await page.click(data, { rich });
    }
    news();
    assert.strictEqual(header(), "No active sessions");
  }
});

test("the header's line is short enough to be read whole, and shows all of a longer one under the pointer", async () => {
  const page = open(async () => ({ json: async () => ({ ok: true }) }));
  await settle();
  const says = (more) => { page.run("line = { want() {} }; fromLine(arg)", { ...structuredClone(page.state), permissions: [], ...more }); return page.run(`[$("#status").textContent, $("#status").title]`); };
  const session = { id: "a", project: "garden", title: "", machine: "mac", phase: "working", agents: [{}, {}], tasks: [], last_ts: 1000 };
  assert.deepStrictEqual([...says({ sessions: [session] })], ["1 working · 2 agents", "1 working · 2 agents"]);
  assert.deepStrictEqual([...says({ sessions: [], peers: [{ name: "Desk", online: false }] })], ["No active sessions · Desk offline", "No active sessions · Desk offline"]);
});

test("Deny takes the reason in the open box along", async () => {
  const page = open(async () => ({ json: async () => ({ ok: false }) }));
  await settle();
  page.run("window.hudPerm = arg", LATER);
  page.run("window.hudPermCard = arg", CARD);
  await page.click({ act: "toggle-reason" }, { rich: true });
  await page.click({ act: "deny" }, { rich: true, reason: "use the trash" });
  await page.click({ act: "toggle-reason" }, { rich: true });   // put away again
  await page.click({ act: "deny" }, { rich: true, reason: "use the trash" });
  assert.deepStrictEqual(page.sent, [{ decision: "deny", machine: "mac", reason: "use the trash" }, { decision: "deny", machine: "mac" }]);
});

test("widget renders multi-agent plans and sessions without project cleanly", async () => {
  const page = open(async () => ({ json: async () => ({ ok: true }) }));
  await settle();
  let rendered = "";
  const realMain = page.run(`$("#main")`);
  Object.defineProperty(realMain, "innerHTML", { set(v) { rendered = v; }, get() { return rendered; } });
  const AGENTS = await import("../agents.js");
  page.run("window.hudAgents = arg", AGENTS);
  page.run("line = { want() {} }; fromLine(arg)", {
    ...structuredClone(page.state),
    permissions: [],
    sessions: [
      { id: "s1", project: "", title: "Codex task", machine: "mac", phase: "working", agents: [], tasks: [], last_ts: 1000, agent: "codex", agent_name: "Codex" },
      { id: "s2", project: "hud", title: "Claude task", machine: "mac", phase: "waiting", agents: [], tasks: [], last_ts: 999, agent: "claude", agent_name: "Claude" },
    ],
    plans: [
      { agent: "antigravity", name: "Antigravity", of: "Gemini Models", windows: [{ minutes: 300, pct: 21, resets_at: null }] },
    ],
  });
  assert.match(rendered, /<b>Codex task<\/b>/);
  assert.doesNotMatch(rendered, /<b><\/b>/);
  assert.match(rendered, />Codex<\/span>/);
  assert.match(rendered, />Antigravity · Gemini Models · 5 hours<\/span>/);
});

test("crew canvas does nothing until window has a size and never scales by non-positive perimeter", () => {
  const crewScript = html.match(/<script>\r?\n(const TOKEN[\s\S]*?)<\/script>/)[1];
  let frames = [];
  const byId = new Map();
  const blank = new Proxy(() => {}, { get: (_, k) => (k === Symbol.toPrimitive ? () => 0 : k === Symbol.iterator ? undefined : blank), apply: () => blank, set: () => true });
  const element = () => new Proxy({ addEventListener() {}, querySelectorAll: () => [], querySelector: () => null, getContext: () => blank, classList: { add() {}, remove() {}, toggle() {}, contains: () => false }, style: { setProperty() {} } }, { get: (o, k) => (k in o ? o[k] : blank), set: (o, k, v) => { o[k] = v; return true; } });
  const $ = (sel) => { if (!byId.has(sel)) byId.set(sel, element()); return byId.get(sel); };
  let clock = 0;
  const box = {
    console, Map, Set, Math, Date, JSON, Promise, performance: { now: () => clock }, URLSearchParams, location: { hash: "#t", search: "" },
    innerWidth: 0, innerHeight: 0, devicePixelRatio: 1,
    document: { hidden: false, body: element(), documentElement: element(), querySelector: $, querySelectorAll: () => [], getElementById: (id) => $("#" + id), addEventListener() {}, createElement: () => element() },
    addEventListener() {}, matchMedia: () => ({ matches: false }),
    requestAnimationFrame: (f) => { frames.push(f); return frames.length; },
    setTimeout() { return 1; }, clearTimeout() {}, setInterval() { return 1; },
    getComputedStyle: () => blank, Image: function () { return blank; }, Path2D: function () { return blank; },
    fetch: async () => ({ ok: true, json: async () => ({ now: 1, machine: "mac", sessions: [], permissions: [], budgets: {}, limits: null, peers: [], usage: { five_hour: { input: 0, output: 0, cache_read: 0, cache_write: 0, weighted: 0 }, week: { input: 0, output: 0, cache_read: 0, cache_write: 0, weighted: 0 } } }) }),
  };
  box.window = box.globalThis = box;
  vm.runInContext(crewScript, vm.createContext(box), { filename: "index.html" });
  vm.runInContext("mates.push({ s: 10, fly: null, leaving: false, hop: 0, guard: false, job: 'rest', update() {}, draw() {} });", box);
  clock = 100;
  for (const f of frames.splice(0)) f(clock);
  assert.strictEqual(vm.runInContext("lastBox", box), null);
  vm.runInContext("W = 300; Hh = 400;", box);
  clock = 200;
  vm.runInContext("frame(200)", box);
  assert.strictEqual(vm.runInContext("Number.isNaN(mates[0].s)", box), false);
});

test("widget handles non-string cwd and encodes request id in all permission calls", async () => {
  for (const [data, expectedPath, rich] of [
    [{ d: "allow" }, "/api/permission/a%2Fb%3Fc/decide", false],
    [{ act: "allow" }, "/api/permission/a%2Fb%3Fc/decide", true],
    [{ act: "send" }, "/api/permission/a%2Fb%3Fc/decide", true],
    [{ act: "terminal" }, "/api/permission/a%2Fb%3Fc/cancel", true],
  ]) {
    const page = open(async () => ({ json: async () => ({ ok: false }) }));
    await settle();
    page.run("window.hudPerm = arg", LATER);
    page.run("window.hudPermCard = arg", CARD);
    const req = { ...REQUEST, id: "a/b?c", cwd: 42, tool: data.act === "send" || data.act === "terminal" ? "AskUserQuestion" : "Bash", questions: [{ question: "Which?", options: [{ label: "A" }] }] };
    page.run("line = { want() {} }; fromLine(arg)", { ...structuredClone(page.state), permissions: [req] });
    page.run(`permSel.set("mac:a/b?c", [[0]])`);
    const card = { dataset: { id: "a/b?c", machine: "mac", key: "mac:a/b?c", card: rich && data.act === "allow" ? "1" : undefined }, style: {}, querySelectorAll: () => [], querySelector: () => null };
    const button = { dataset: data }, target = { closest: (sel) => (sel === (data.act ? "button[data-act]" : "button[data-d]") ? button : /^button/.test(sel) ? null : sel.startsWith(".perm") || sel.includes("data-id") || sel === ".card" ? card : null) };
    for (const f of page.run("$('#main').heard.click")) await Promise.resolve(f({ target })).catch(() => {});
    await settle();
    assert.deepStrictEqual(page.asked, [expectedPath]);
    if (data.act === "terminal") {
      assert.strictEqual(page.run("permNote.get('mac:a/b?c')"), PERM.NO_LONGER_WAITING);
      assert.strictEqual(page.run("$('#status').textContent"), "Answer did not count");
    }
  }
});
