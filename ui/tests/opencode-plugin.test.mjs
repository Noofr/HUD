// The plug-in that Setup puts into OpenCode (crates/hud-core/src/agents/opencode.js), with a stand-in for the hook program.
import test from "node:test";
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { readFileSync, writeFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const text = readFileSync(new URL("../../crates/hud-core/src/agents/opencode.js", import.meta.url), "utf8");
const file = join(mkdtempSync(join(tmpdir(), "hud-plug-in-")), "hud.mjs");
writeFileSync(file, text.replace("__HOOK__", JSON.stringify("/a b/hud-hook")));
const { Hud } = await import(pathToFileURL(file));
const settled = () => new Promise((r) => setTimeout(r, 15));

// `answers`: what the hook prints for a request; undefined: it goes on waiting
async function open({ answers = () => "", known = {}, raw = true, official = true, code = 0, get, start } = {}) {
  const started = [], replies = [];
  const run = start ?? ((program, args) => {
    const child = Object.assign(new EventEmitter(), { stdout: new EventEmitter(), stdin: new EventEmitter(), killed: false });
    const end = (out) => { if (out) child.stdout.emit("data", out); child.emit("close", code, null); };
    child.kill = () => { child.killed = true; end(""); };
    child.stdin.end = (sent) => {
      child.sent = JSON.parse(sent);
      started.push(Object.assign(child, { program, args }));
      const out = child.sent.hook_event_name === "PermissionRequest" ? answers(child.sent) : "";
      if (out !== undefined) setImmediate(end, out);
    };
    return child;
  });
  const client = {
    session: { get: get ?? (async ({ path }) => ({ data: known[path.id] })) },
    postSessionIdPermissionsPermissionId: async (o) => { replies.push(["official", o.path.id, o.path.permissionID, o.body.response]); return { response: { ok: official } }; },
  };
  if (raw) client._client = { post: async (o) => { replies.push(["raw", o.url, o.body]); if (typeof raw === "function") await raw(); return { response: { ok: raw === true } }; } };
  const hud = await Hud({ client, directory: "/w/site" }, undefined, run);
  return {
    hud, started, replies,
    said: () => started.map((c) => c.sent),
    tell: async (type, properties) => { await hud.event({ event: { type, properties } }); await settled(); },
  };
}
const created = (id, more) => ["session.created", { info: { id, title: "New session - 2026-12-24T10:00:00.000Z", directory: "/w/site", ...more } }];
const status = (sessionID, type) => ["session.status", { sessionID, status: { type } }];
const decision = (d) => JSON.stringify({ hookSpecificOutput: { hookEventName: "PermissionRequest", decision: d } });
// OpenCode tells what a tool is called with before the tool asks
const calls = (o, args = { command: "ls" }, sessionID = "ses_root") => o.hud["tool.execute.before"]({ tool: "bash", sessionID, callID: "c1" }, { args });
const ask = (more) => ["permission.asked", { id: "per_1", sessionID: "ses_root", permission: "bash", patterns: ["ls"], metadata: { command: "ls" }, always: [], tool: { callID: "c1" }, ...more }];

test("a session is told from its first prompt to its end", async () => {
  const o = await open();
  await o.tell(...created("ses_root"));
  assert.deepEqual(o.said(), [], "nothing has happened in it yet");
  await o.hud["chat.message"]({ sessionID: "ses_root" }, { parts: [{ type: "text", text: "Build it" }, { type: "file" }] });
  await o.tell(...status("ses_root", "busy"));
  await o.tell(...status("ses_root", "idle"));
  assert.deepEqual(o.said(), [
    { hook_event_name: "UserPromptSubmit", session_id: "ses_root", cwd: "/w/site", prompt: "Build it" },
    { hook_event_name: "Stop", session_id: "ses_root", cwd: "/w/site" },
  ]);
  assert.deepEqual([o.started[0].program, o.started[0].args], ["/a b/hud-hook", ["--agent", "opencode"]]);
  await o.hud.dispose();
  assert.equal(o.said().at(-1).hook_event_name, "SessionEnd");
});

test("a session that is continued has the title it had", async () => {
  const o = await open({ known: { ses_root: { id: "ses_root", title: "The shop", directory: "/w/shop" } } });
  await o.tell(...status("ses_root", "busy"));
  assert.deepEqual(o.said(), [{ hook_event_name: "UserPromptSubmit", session_id: "ses_root", cwd: "/w/shop", prompt: "The shop" }]);
});

test("helpers are told with the session at the top, and how far below it they are", async () => {
  const o = await open();
  await o.tell(...created("ses_root"));
  await o.tell(...created("ses_a", { parentID: "ses_root", title: "Look around (@explore subagent)", agent: "explore" }));
  await o.tell(...created("ses_b", { parentID: "ses_a", title: "Deeper (@general subagent)" }));
  await o.tell(...status("ses_b", "busy"));
  await o.tell(...status("ses_b", "idle"));
  const at = { session_id: "ses_root", cwd: "/w/site" };
  assert.deepEqual(o.said(), [
    { hook_event_name: "SubagentStart", ...at, agent_id: "ses_b", agent_type: "general", description: "Deeper", depth: 2 },
    { hook_event_name: "SubagentStop", ...at, agent_id: "ses_b" },
  ]);
  await o.tell(...status("ses_a", "busy"));
  assert.deepEqual([o.said().at(-1).agent_type, o.said().at(-1).depth], ["explore", 1]);
});

test("the click in the HUD answers OpenCode, with the reason for a no", async () => {
  for (const [d, reply] of [[{ behavior: "allow" }, { reply: "once" }], [{ behavior: "deny", message: "Not that" }, { reply: "reject", message: "Not that" }]]) {
    const o = await open({ answers: () => decision(d) });
    await o.tell(...created("ses_root"));
    await calls(o);
    await o.tell(...ask());
    assert.deepEqual(o.replies, [["raw", "/permission/per_1/reply", reply]]);
    assert.deepEqual(o.said()[0], { hook_event_name: "PermissionRequest", session_id: "ses_root", cwd: "/w/site", tool_name: "Bash", tool_input: { command: "ls", workdir: resolve("/w/site") } });
  }
});

test("where the first way to answer is gone, the other one is taken", async () => {
  for (const raw of [false, "refused"]) {
    const o = await open({ answers: () => decision({ behavior: "deny", message: "No" }), raw });
    await o.tell(...created("ses_root"));
    await calls(o);
    await o.tell(...ask());
    assert.deepEqual(o.replies.at(-1), ["official", "ses_root", "per_1", "reject"]);
  }
});

test("only a clear yes or no is an answer", async () => {
  for (const out of ["", "not JSON", "null", "{}", decision({}), decision({ behavior: "ask" }), decision(null)]) {
    const o = await open({ answers: () => out });
    await o.tell(...created("ses_root"));
    await calls(o);
    await o.tell(...ask());
    assert.deepEqual(o.replies, [], out);
    assert.equal(o.said().at(-1).hook_event_name, "Notification", "now it waits in its own window");
  }
});

test("an answer in OpenCode ends the wait of the HUD", async () => {
  const o = await open({ answers: () => undefined });
  await o.tell(...created("ses_root"));
  await calls(o);
  await o.tell(...ask());
  assert.equal(o.started[0].killed, false);
  await o.tell("permission.replied", { sessionID: "ses_root", requestID: "per_1", reply: "once" });
  assert.equal(o.started[0].killed, true);
  assert.deepEqual([o.replies.length, o.said().length], [0, 1]);
  // also when it comes before the HUD was asked
  const early = await open({ answers: () => undefined, known: { ses_root: { id: "ses_root", title: "x", directory: "/w" } } });
  await calls(early);
  early.hud.event({ event: { type: "permission.asked", properties: ask()[1] } });
  await early.tell("permission.replied", { sessionID: "ses_root", requestID: "per_1" });
  assert.equal(early.started.filter((c) => !c.killed && c.sent.hook_event_name === "PermissionRequest").length, 0);
});

test("a question of OpenCode's is one that the HUD does not answer", async () => {
  const o = await open();
  await o.tell(...created("ses_root"));
  await o.tell("question.asked", { id: "q", sessionID: "ses_root" });
  await o.tell("question.replied", { sessionID: "ses_root", requestID: "q" });
  assert.deepEqual(o.said().map((s) => s.hook_event_name), ["Notification", "UserPromptSubmit"]);
});

test("each request is put the way the HUD shows it", async () => {
  const of = async (more, call) => {
    const o = await open();
    await o.tell(...created("ses_root"));
    if (call) await o.hud["tool.execute.before"]({ tool: call.tool, sessionID: "ses_root", callID: "c1" }, { args: call.args });
    await o.tell(...ask(more));
    const { tool_name, tool_input } = o.said()[0];
    return [tool_name, tool_input];
  };
  const head = "Index: /w/site/a.js\n===\n--- /w/site/a.js\n+++ /w/site/a.js\n";
  assert.deepEqual(await of({}, { tool: "bash", args: { command: "ls", description: "Lists" } }), ["Bash", { command: "ls", description: "Lists", workdir: resolve("/w/site") }]);
  for (const metadata of [{}, { command: "" }]) {
    assert.deepEqual(await of({ metadata, patterns: ["git push *"] }, { tool: "bash", args: {} }), ["Bash", { command: "git push *", workdir: resolve("/w/site") }], "never an empty one");
  }
  assert.deepEqual(
    await of({ permission: "edit", metadata: { filepath: "/w/site/a.js", diff: `${head}@@ -1,2 +1,2 @@\n same\n-old\n--- x\n+new\n+++ y\n\\ No newline at end of file\n` } }),
    ["Edit", { file_path: "/w/site/a.js", old_string: "old\n-- x", new_string: "new\n++ y", where: "Line 2", changes: "@@ -1,2 +1,2 @@\n same\n-old\n--- x\n+new\n+++ y\n\\ No newline at end of file\n" }]);
  assert.deepEqual(
    await of({ permission: "edit", metadata: { filepath: "/w/site/a.js", diff: `${head}@@ -0,0 +1,2 @@\n+one\n+two\n` } }),
    ["Write", { file_path: "/w/site/a.js", content: "one\ntwo" }]);
  const patchText = "*** Begin Patch\n*** Add File: b.js\n+x\n*** End Patch";
  assert.deepEqual(await of({ permission: "edit", metadata: { filepath: "b.js, c.js", diff: "" } }, { tool: "apply_patch", args: { patchText } }), ["apply_patch", { command: patchText }]);
  assert.deepEqual(await of({ permission: "webfetch", metadata: { url: "https://x.y", format: "text" } }), ["WebFetch", { url: "https://x.y" }]);
  assert.deepEqual(await of({ permission: "websearch", metadata: { query: "rust" } }), ["WebSearch", { query: "rust" }]);
  assert.deepEqual(
    await of({ permission: "external_directory", metadata: { command: "cat /etc/x", directories: ["/etc"], patterns: ["/etc/*"] } }),
    ["external_directory", { command: "cat /etc/x", directories: ["/etc"] }]);
  assert.deepEqual(
    await of({ permission: "external_directory", metadata: { filepath: "/etc/x", parentDir: "/etc" } }),
    ["external_directory", { file_path: "/etc/x", directories: ["/etc"] }]);
  // a tool of a server says nothing of itself: what it was called with is what counts
  assert.deepEqual(await of({ permission: "shop_order", metadata: {}, patterns: ["*"] }, { tool: "shop_order", args: { item: "tea" } }), ["shop_order", { item: "tea" }]);
  assert.deepEqual(await of({ permission: "read", metadata: {}, patterns: ["secret.env"] }), ["read", { patterns: "secret.env" }]);
});

test("nothing that goes wrong reaches OpenCode", async () => {
  const missing = () => { const c = Object.assign(new EventEmitter(), { stdout: new EventEmitter(), stdin: new EventEmitter(), kill() {} }); c.stdin.end = () => {}; setImmediate(() => { c.stdin.emit("error", new Error("EPIPE")); c.emit("error", new Error("ENOENT")); }); return c; };
  for (const start of [missing, () => { throw new Error("no"); }]) {
    const o = await open({ start });
    await o.tell(...status("ses_unknown", "busy"));
    await o.tell(...ask());
    for (const odd of [undefined, null, {}, { sessionID: 7 }]) {
      for (const type of ["session.created", "session.status", "session.deleted", "permission.asked", "permission.replied", "question.asked", "something.new"]) await o.tell(type, odd);
    }
    await o.hud["tool.execute.before"](undefined, undefined);
    await o.hud["tool.execute.after"](undefined);
    await o.hud["chat.message"](undefined, undefined);
    await o.hud.event(undefined);
    await o.hud.dispose();
    assert.deepEqual(o.replies, []);
  }
});

test("OpenCode closed: nobody is left who asks", async () => {
  const o = await open({ answers: () => undefined });
  await o.tell(...created("ses_root"));
  await calls(o);
  await o.tell(...ask());
  await o.hud.dispose();
  assert.equal(o.started[0].killed, true);
  assert.deepEqual(o.replies, []);
});

test("a command is shown with the folder that it runs in", async () => {
  const folder = async (args, directory = "/w/site") => {
    const o = await open();
    await o.tell(...created("ses_root"));
    await o.tell(...created("ses_a", { parentID: "ses_root", directory }));
    await calls(o, args, "ses_a");
    await o.tell(...ask({ sessionID: "ses_a" }));
    const { cwd, tool_input } = o.said()[0];
    return [cwd, tool_input.workdir];
  };
  assert.deepEqual(await folder({ command: "ls" }, "/w/other"), ["/w/site", resolve("/w/other")], "a helper's own folder");
  assert.deepEqual(await folder({ command: "ls", workdir: "/etc" }), ["/w/site", resolve("/etc")]);
  assert.deepEqual(await folder({ command: "ls", workdir: "../x" }), ["/w/site", resolve("/w/x")]);
});

test("a command that nobody told of is left to OpenCode's own window", async () => {
  const o = await open({ answers: () => decision({ behavior: "allow" }) });
  await o.tell(...created("ses_root"));
  await o.tell(...ask());
  assert.deepEqual([o.said().map((s) => s.hook_event_name), o.replies], [["Notification"], []], "it may run in another folder");
});

test("a session that OpenCode does not know has no folder to show", async () => {
  const o = await open({ answers: () => decision({ behavior: "allow" }) });
  await calls(o);
  await o.tell(...ask());
  assert.deepEqual([o.started, o.replies], [[], []]);
});

test("several changes in one file are shown as they stand in it", async () => {
  const input = async (diff) => {
    const o = await open();
    await o.tell(...created("ses_root"));
    await o.tell(...ask({ permission: "edit", metadata: { filepath: "/w/site/a.js", diff: `--- a\n+++ a\n${diff}` } }));
    return o.said()[0].tool_input;
  };
  const one = "@@ -1,3 +1,2 @@\n-a\n+b\n keep\n-c\n", other = "@@ -1,3 +1,2 @@\n-a\n keep\n-c\n+b\n";
  assert.deepEqual([(await input(one)).changes, (await input(other)).changes], [one, other]);
  assert.equal((await input("@@ -1 +1 @@\n-a\n+b\n")).changes, undefined, "one change needs no more than its line");
  const end = "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+a\n";
  assert.equal((await input(end)).changes, end, "nothing else tells what it does");
});

test("the same change in two places of a file is not the same request", async () => {
  const where = async (diff) => {
    const o = await open();
    await o.tell(...created("ses_root"));
    await o.tell(...ask({ permission: "edit", metadata: { filepath: "/w/site/a.js", diff } }));
    return o.said()[0].tool_input.where;
  };
  assert.equal(await where("@@ -1,2 +1,2 @@\n-a\n+b\n x\n"), "Line 1");
  assert.equal(await where("@@ -3 +3 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n"), "Line 3");
  assert.equal(await where("@@ -77,4 +77,4 @@\n x\n y\n z\n-a\n+b\n"), "Line 80");
  assert.equal(await where("@@ -1,5 +1,5 @@\n-a\n-b\n+c\n x\n x\n+d\n@@ -80 +80 @@\n-a\n+b\n"), "Lines 1, 5, 80");
});

test("two sessions may call their tools by the same id", async () => {
  const o = await open();
  await o.tell(...created("ses_root"));
  await o.tell(...created("ses_two"));
  await calls(o, { command: "ls", description: "Lists" });
  await calls(o, { command: "ls", description: "Another", workdir: "/etc" }, "ses_two");
  await o.tell(...ask());
  assert.deepEqual(o.said()[0].tool_input, { command: "ls", description: "Lists", workdir: resolve("/w/site") });
});

test("an answer that does not arrive leaves the session waiting in OpenCode", async () => {
  const o = await open({ answers: () => decision({ behavior: "allow" }), raw: "refused", official: false });
  await o.tell(...created("ses_root"));
  await calls(o);
  await o.tell(...ask());
  assert.equal(o.replies.length, 2);
  assert.equal(o.said().at(-1).hook_event_name, "Notification");
});

test("one that OpenCode answers meanwhile is not answered a second time", async () => {
  let o;
  const raw = () => o.hud.event({ event: { type: "permission.replied", properties: { sessionID: "ses_root", requestID: "per_1" } } });
  o = await open({ answers: () => decision({ behavior: "allow" }), raw });
  await o.tell(...created("ses_root"));
  await calls(o);
  await o.tell(...ask());
  assert.deepEqual(o.replies.map((r) => r[0]), ["raw"]);
});

test("a hook that failed has not answered, whatever it printed", async () => {
  for (const code of [1, null]) {
    const o = await open({ answers: () => decision({ behavior: "allow" }), code });
    await o.tell(...created("ses_root"));
    await calls(o);
    await o.tell(...ask());
    assert.deepEqual(o.replies, []);
  }
  const other = JSON.stringify({ hookSpecificOutput: { hookEventName: "PreToolUse", decision: { behavior: "allow" } } });
  const o = await open({ answers: () => other });
  await o.tell(...created("ses_root"));
  await calls(o);
  await o.tell(...ask());
  assert.deepEqual(o.replies, []);
});

test("a session deleted while it is looked up stays gone", async () => {
  let found;
  const o = await open({ get: () => new Promise((r) => { found = r; }) });
  await o.tell(...status("ses_old", "busy"));
  await o.tell("session.deleted", { info: { id: "ses_old", directory: "/w" } });
  found({ data: { id: "ses_old", title: "Old", directory: "/w" } });
  await settled();
  await o.tell(...status("ses_old", "busy"));
  assert.deepEqual(o.said().map((s) => s.hook_event_name), ["SessionEnd"]);
});
