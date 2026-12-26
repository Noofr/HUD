// Runs the dashboard's Live tile with a stand-in page: which request it shows, and what a click on it answers.
import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";

let clock = 0;
globalThis.performance = { now: () => clock };
globalThis.ResizeObserver = class { observe() {} disconnect() {} };
const { mount } = await import("../modules/need/module.js");

function element() {
  const heard = {}, classes = new Set(), me = {
    heard, vars: {}, style: { setProperty: (k, v) => { me.vars[k] = v; } }, children: [], hidden: true, textContent: "", value: "", focus() {}, addEventListener: (name, f) => { (heard[name] ??= []).push(f); },
    classList: { toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)), contains: (c) => classes.has(c) },
    get innerHTML() { return me.html ?? ""; }, set innerHTML(v) { me.html = v; me.parts = new Map(); }, parts: new Map(),   // drawn anew: what was in it is gone
    querySelector: (sel) => { if (!me.parts.has(sel)) me.parts.set(sel, element()); return me.parts.get(sel); }, querySelectorAll: () => [], contains: (x) => x.inside === me,
  };
  return me;
}

function open() {
  const el = element(), page = { sent: [], card: null };
  let ear;
  mount(el, { tile: element(), on: (_, f) => { ear = f; }, fit() {}, toast() {}, answer: async (p, body) => { page.sent.push([`${p.machine} ${p.id}`, JSON.parse(JSON.stringify(body))]); return true; } });
  page.card = el.querySelector(".pcard");
  page.news = (...permissions) => { ear({ sessions: [], permissions, peers: [] }); clock += 500; };   // half a second later the user clicks
  page.click = async (dataset) => {
    const button = { dataset, inside: page.card };
    for (const f of el.heard.pointerdown) f({});
    for (const f of el.heard.click) f({ target: { closest: () => button }, detail: 1 });
    await new Promise((done) => setImmediate(done));
  };
  return page;
}
const shell = (machine, id, command) => ({ machine, id, tool: "Bash", detail: command, cwd: "/w/app", session_id: "s" + id, card: { kind: "shell", title: "Run a command", fields: [{ label: "Command", value: command, mono: true }], risks: [], diff: null, always: [] } });
const A = shell("Desk", "a", "ls"), B = shell("Desk", "b", "git push --force"), OTHER = shell("Lap", "o", "npm test");

test("a new request does not take the place of the one that is being read", async () => {
  const page = open();
  page.news(OTHER);
  await page.click({ act: "toggle-reason" });
  const box = page.card.querySelector(".pc-reason-in");
  page.news(A, OTHER);   // this computer's own come first in the news
  assert.strictEqual(page.card.querySelector(".pc-reason-in"), box, "the box the user types in was drawn anew");
  await page.click({ act: "allow" });
  assert.deepStrictEqual(page.sent, [["Lap o", { decision: "allow" }]]);
});

test("the request fades out where it runs below the buttons", () => {
  const page = open(), box = (offsetTop, offsetHeight) => ({ offsetTop, offsetHeight });
  page.news(A);
  const place = (textHeight, top) => Object.assign(page.card.querySelector(".pc-btns"), box(top, 36), { previousElementSibling: box(20, textHeight) });
  const scrolled = (textHeight, top) => { place(textHeight, top); for (const f of page.card.heard.scroll) f(); return page.card.vars["--under"]; };
  assert.deepStrictEqual([scrolled(100, 132), scrolled(300, 164), scrolled(300, 332)], ["0px", "156px", "0px"], "all in sight, too long, and scrolled to its end");
  place(300, 164);
  page.click({ act: "toggle-reason" });
  assert.strictEqual(page.card.vars["--under"], "156px", "the open box took room from the same tile");
});

test("the next request comes up when the shown one is over, and another one can be pulled up", async () => {
  const page = open(), shown = () => page.card.innerHTML.match(/ls|git push --force|npm test/)?.[0];
  page.news(A, OTHER);
  assert.strictEqual(shown(), "ls");
  page.news(OTHER);
  assert.strictEqual(shown(), "npm test");
  page.news(A, B, OTHER);
  await page.click({ pick: "Desk:b" });
  assert.strictEqual(shown(), "git push --force");
  page.news(A, B, OTHER);
  assert.strictEqual(shown(), "git push --force", "it stays");
  page.news(A, OTHER);
  assert.strictEqual(shown(), "npm test", "back to the one it was pulled over");
});

test("Deny takes the reason in the open box along", async () => {
  const page = open();
  page.news(A);
  await page.click({ act: "toggle-reason" });
  page.card.querySelector(".pc-reason-in").value = "use the trash";
  await page.click({ act: "deny" });
  await page.click({ act: "toggle-reason" });   // put away again
  await page.click({ act: "deny" });
  assert.deepStrictEqual(page.sent, [["Desk a", { decision: "deny", reason: "use the trash" }], ["Desk a", { decision: "deny" }]]);
});

test("what goes on below its box always shows a scroll bar, on a Mac too", () => {
  const css = readFileSync(new URL("../modules/need/module.css", import.meta.url), "utf8");
  assert.match(css, /^\.need ::-webkit-scrollbar \{ width: [1-9]/m);
  assert.match(css, /^\.need ::-webkit-scrollbar-thumb \{ background: /m);
  assert.doesNotMatch(css, /scrollbar-(width|color)/, "these switch the drawn bar off");
});

test("shows agent name on request heading and list only when several agents are present", () => {
  const el = element();
  let ear;
  mount(el, { tile: element(), on: (_, f) => { ear = f; }, fit() {}, toast() {}, answer: async () => true });
  const codexReq = { ...shell("Desk", "c1", "ls"), agent: "codex", agent_name: "Codex" };
  ear({ sessions: [], permissions: [codexReq], peers: [] });
  assert.doesNotMatch(el.querySelector(".t").innerHTML, /Codex/);
  assert.match(el.querySelector(".pcard").innerHTML, /Tell Codex why…/);

  ear({
    sessions: [{ id: "s2", project: "", title: "Fix bug", machine: "Desk", phase: "working", agents: [], tasks: [], agent: "claude", agent_name: "Claude" }],
    permissions: [codexReq],
    peers: [],
  });
  assert.strictEqual(el.querySelector(".t").innerHTML, 'Codex · app <span class="where">· Desk · Bash</span>');
  assert.match(el.querySelector(".lv").innerHTML, /Claude · working/);
});

test("blurs buttons when a fresh request comes on show", () => {
  let blurred = 0;
  const el = element();
  el.querySelectorAll = (sel) => (sel === "button" ? [{ blur: () => { blurred++; } }] : []);
  let ear;
  mount(el, { tile: element(), on: (_, f) => { ear = f; }, fit() {}, toast() {}, answer: async () => true });
  ear({ sessions: [], permissions: [A], peers: [] });
  assert.strictEqual(blurred, 1);
  ear({ sessions: [], permissions: [A], peers: [] });
  assert.strictEqual(blurred, 1);
  ear({ sessions: [], permissions: [B], peers: [] });
  assert.strictEqual(blurred, 2);
});

test("rows below the first request without a card show Answer button instead of Allow/Deny", () => {
  const plainA = { machine: "Desk", id: "p1", tool: "Bash", detail: "ls", cwd: "/w/app", session_id: "s1" };
  const plainB = { machine: "Desk", id: "p2", tool: "Bash", detail: "pwd", cwd: "/w/app", session_id: "s2" };
  const el = element();
  let ear;
  mount(el, { tile: element(), on: (_, f) => { ear = f; }, fit() {}, toast() {}, answer: async () => true });
  ear({ sessions: [], permissions: [plainA, plainB], peers: [] });
  const html = el.querySelector(".lv").innerHTML;
  assert.match(html, /data-pick="Desk:p2">Answer<\/button>/);
  assert.doesNotMatch(html, /data-pa=/);
});

test("session counts as asking only when machine, agent (default claude), and id match", () => {
  const el = element();
  let ear;
  mount(el, { tile: element(), on: (_, f) => { ear = f; }, fit() {}, toast() {}, answer: async () => true });
  const perm = { machine: "Desk", id: "p1", tool: "Bash", detail: "ls", cwd: "/w/app", session_id: "s1" };
  ear({
    sessions: [
      { id: "s1", project: "app", title: "Lap", machine: "Lap", phase: "working", agents: [], tasks: [] },
      { id: "s1", project: "app", title: "Codex", machine: "Desk", agent: "codex", phase: "working", agents: [], tasks: [] },
      { id: "s1", project: "app", title: "Claude", machine: "Desk", phase: "working", agents: [], tasks: [] },
    ],
    permissions: [perm],
    peers: [],
  });
  const html = el.querySelector(".lv").innerHTML;
  assert.strictEqual((html.match(/needs your answer/g) || []).length, 1);
});

test("folderOf treats non-string cwd as empty", () => {
  const page = open();
  assert.doesNotThrow(() => page.news({ ...A, cwd: 123 }, { ...B, cwd: { bad: true } }));
});
