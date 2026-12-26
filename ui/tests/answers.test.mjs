import test from "node:test";
import assert from "node:assert/strict";
import { createSteady } from "../perm-answers.js";
import { createAnswers } from "../dashboard/answers.js";

test("a request that just took another's place cannot be answered yet", () => {
  let t = 0;
  const steady = createSteady({ now: () => t });
  steady.shows(["a", "b"]);
  t = 1000;
  assert.ok(steady.ok("a") && steady.ok("b"));
  steady.shows(["b"]);   // a was answered: b slides under the pointer, where the second half of a double click lands
  t = 1300;
  assert.equal(steady.ok("b"), false);
  steady.shows(["b", "c"]);   // redrawn, and another one below: b stays where it is
  t = 1500;
  assert.ok(steady.ok("b"));
  assert.equal(steady.ok("c"), false);
  assert.equal(steady.ok("a"), false, "gone");
});

function open() {
  const sent = [], news = [];
  let reply;
  const answers = createAnswers({ send: (path, body) => { sent.push([path, body]); return new Promise((ok, no) => { reply = { ok, no }; }); }, changed: () => news.push(1) });
  return { answers, sent, news, reply: () => reply };
}
const P = { machine: "Desk", id: "p1" };

test("one request gets one answer, however often it is clicked", async () => {
  const t = open();
  const first = t.answers.answer(P, { decision: "allow" }), second = t.answers.answer(P, { decision: "deny" });
  t.reply().ok({ ok: true });
  assert.deepEqual([await first, await second], [true, true]);
  assert.deepEqual(t.sent, [["/api/permission/p1/decide", { decision: "allow", machine: "Desk" }]]);
  assert.equal(await t.answers.answer(P, { decision: "deny" }), true, "answered already");
  assert.equal(t.sent.length, 1);
});

test("an answered request stays away until the news no longer has it", async () => {
  const t = open(), waiting = [P, { machine: "Lap", id: "p1" }];
  const done = t.answers.answer(P, {}, "cancel");
  assert.equal(t.answers.open(waiting).length, 2, "still on its way");
  t.reply().ok({ ok: true });
  await done;
  assert.deepEqual(t.news, [1]);
  assert.deepEqual(t.answers.open(waiting), [waiting[1]]);
  t.answers.open([]);
  assert.equal(t.answers.open([P]).length, 1, "asked again under the same number");
});

import { createData } from "../dashboard/data.js";

test("an answer that failed can be given again", async () => {
  const t = open();
  let done = t.answers.answer(P, { decision: "allow" });
  t.reply().ok({ ok: false });
  assert.equal(await done, false);
  done = t.answers.answer(P, { decision: "allow" });
  t.reply().no(new Error("gone"));
  await assert.rejects(done);
  assert.equal(t.answers.open([P]).length, 1);
  t.answers.answer(P, { decision: "allow" });
  assert.equal(t.sent.length, 3);
  assert.deepEqual(t.news, []);
});

test("request id is encoded in the URL and data.js times out answers after 15 seconds", async (t) => {
  const sent = [];
  const answers = createAnswers({ send: async (path, body) => { sent.push([path, body]); return { ok: true }; }, changed() {} });
  await answers.answer({ machine: "Desk", id: "../evil?x=1#y" }, { decision: "allow" });
  assert.equal(sent[0][0], "/api/permission/..%2Fevil%3Fx%3D1%23y/decide");

  const controller = new AbortController();
  const timeout = t.mock.method(AbortSignal, "timeout", () => controller.signal);
  const prevES = globalThis.EventSource, prevAdd = globalThis.addEventListener;
  globalThis.EventSource = class { addEventListener() {} close() {} };
  globalThis.addEventListener = () => {};
  t.after(() => { globalThis.EventSource = prevES; globalThis.addEventListener = prevAdd; });
  const apiCalls = [];
  const page = {
    paused: false, hudLog() {},
    topbar: { show() {}, lost() {} }, crew: { sync() {} },
    backdrop: { onWallpaper() {} }, settingsWatch: { seen() {} },
    tiles: { topics: () => [] },
    api: (path, body, signal) => {
      apiCalls.push({ path, body, signal });
      return new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
    },
  };
  const data = createData(page, "tok");
  const pending = data.answer(P, { decision: "allow" });
  controller.abort(new Error("timeout"));
  await assert.rejects(pending, /timeout/);
  assert.deepEqual(timeout.mock.calls[0].arguments, [15000]);
  assert.equal(apiCalls[0].signal, controller.signal);
});
