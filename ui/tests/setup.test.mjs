// The setup window's logic (ui/setup/steps.js): what each step shows, sends and takes back.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { STEPS, PLAN_LIMITS_TEXT, addHookFor, adding, draftOf, folderRows, musicRows, pairing, primary, removeHookFor, saidOf, status, summary, terminalRows, toggleAgent } from "../setup/steps.js";
import { scenes } from "../../tools/frozen/scenes.mjs";

const hookOf = (id, state = "off", detail = "") => ({
  state, detail,
  file: id === "claude" ? "/Users/x/.claude/settings.json" : "/Users/x/.codex/hooks.json",
  lines: `{"command":"claude-hud-hook${id === "codex" ? " --agent codex" : ""}"}`,
});
const makeAgents = (over = {}) => [
  { id: "claude", name: "Claude", found: true, command: true, sessions: 12, on: true, answers: "yes", hook: hookOf("claude"), hint: null, ...over.claude },
  { id: "codex", name: "Codex", found: false, command: false, sessions: 0, on: true, answers: "yes", hook: hookOf("codex"), hint: "Codex asks once whether to trust it.", ...over.codex },
  { id: "antigravity", name: "Antigravity", found: false, command: false, sessions: 0, on: true, answers: "no", hook: null, hint: null, ...over.antigravity },
];

const fresh = { ...scenes["setup-new"].answers.setup, agents: makeAgents() };
const set = { ...scenes["setup-set"].answers.setup, agents: makeAgents({ claude: { hook: hookOf("claude", "on") } }) };
const bare = { ...scenes["setup-bare"].answers.setup, agents: makeAgents({ claude: { found: false, command: false, sessions: 0, hook: null }, codex: { hook: null } }) };
const none = { skipped: new Set(), visited: new Set() };
const with_ = (change) => ({ ...fresh, ...change });

test("nothing is offered for sending until something was changed", () => {
  for (const data of [fresh, set, bare]) {
    for (const { id } of STEPS.filter((s) => !["agents", "done"].includes(s.id))) {
      assert.deepEqual(primary(id, data, draftOf(data)), { label: "Next" }, id);
    }
  }
});

test("each step sends its own setting, and the one from before to undo it", () => {
  const change = {
    plan_limits: [{ plan_limits: true }, "save", { plan_limits: true }, { plan_limits: false }],
    folders: [{ folders: ["/Users/x/code"] }, "save", { folders: ["/Users/x/code"] }, { folders: ["~/projects"] }],
    music: [{ player: "spotify" }, "save", { player: "spotify" }, { player: "none" }],
    terminal: [{ terminal: "iterm" }, "save", { terminal: "iterm" }, { terminal: "auto" }],
    look: [{ look: "solid", buddies: false }, "save", { look: { dash_opacity: 1, bg_opacity: 1, buddies: false } }, { look: { dash_opacity: 0.64, bg_opacity: 0.82, buddies: true } }],
    login: [{ login: true }, "login", { on: true }, { on: false }],
  };
  for (const [id, [draft, what, body, before]] of Object.entries(change)) {
    const { label, send } = primary(id, fresh, { ...draftOf(fresh), ...draft });
    assert.deepEqual([label, send.what, send.body, send.undo], ["Save", what, body, before], id);
    assert.ok(send.done && send.undone, id);
  }
});

test("a look of the user's own is kept, and comes back", () => {
  const data = with_({ look: { ...fresh.look, dash_opacity: 0.3, bg_opacity: 0.4 } }), draft = draftOf(data);
  assert.equal(draft.look, "own");
  assert.deepEqual(primary("look", data, { ...draft, buddies: false }).send.body, { look: { dash_opacity: 0.3, bg_opacity: 0.4, buddies: false } });
  assert.deepEqual(primary("look", data, { ...draft, look: "solid" }).send.undo, { look: { dash_opacity: 0.3, bg_opacity: 0.4, buddies: true } });
});

test("agents: primary adds the hook for the first found and switched-on agent that lacks it", () => {
  const p0 = primary("agents", fresh, draftOf(fresh));
  assert.deepEqual([p0.label, p0.send.what, p0.send.body, p0.send.undo], ["Add the hook for Claude", "hook", { agent: "claude", on: true }, { agent: "claude", on: false }]);

  // when Claude is switched off, Codex is next and includes its hint in done
  const codexNext = with_({ agents: makeAgents({ claude: { on: false }, codex: { found: true, command: true } }) });
  const p1 = primary("agents", codexNext, draftOf(codexNext));
  assert.deepEqual([p1.label, p1.send.body, p1.send.undo], ["Add the hook for Codex", { agent: "codex", on: true }, { agent: "codex", on: false }]);
  assert.ok(p1.send.done.includes("Codex asks once whether to trust it."));

  // the other HUD's entry is only in the backup, so there is no undo to offer
  const other = with_({ agents: makeAgents({ claude: { hook: hookOf("claude", "other", "other-hud") } }) });
  const p2 = primary("agents", other, draftOf(other));
  assert.deepEqual([p2.label, p2.send.body, p2.send.undo], ["Use this HUD for Claude", { agent: "claude", on: true }, undefined]);

  const broken = with_({ agents: makeAgents({ claude: { hook: hookOf("claude", "broken", "bad json") } }) });
  assert.deepEqual(primary("agents", broken, draftOf(broken)), { label: "Look again", again: true });
  assert.deepEqual(primary("agents", set, draftOf(set)), { label: "Next" });
  assert.deepEqual(primary("agents", bare, draftOf(bare)), { label: "Next" });

  const rm = removeHookFor(fresh.agents[0]);
  assert.deepEqual([rm.what, rm.body, rm.undo], ["hook", { agent: "claude", on: false }, { agent: "claude", on: true }]);
  const sw = toggleAgent(fresh.agents[1]);
  assert.deepEqual([sw.what, sw.body, sw.undo], ["save", { agents: { codex: false } }, { agents: { codex: true } }]);
});

test("the list says what is on, off, skipped or not here", () => {
  const seen = { skipped: new Set(["music"]), visited: new Set(STEPS.map((s) => s.id)) };
  const all = (data, been) => Object.fromEntries(STEPS.map((s) => [s.id, status(s.id, data, been)]));
  const off = all(fresh, none);
  assert.deepEqual([off.agents, off.plan_limits, off.folders, off.look, off.done], ["to do", "to do", "on", "to do", ""]);
  const visited = all(fresh, seen);
  assert.deepEqual([visited.agents, visited.plan_limits, visited.music, visited.look, visited.pairing], ["off", "off", "skipped", "done", "off"], "seen is not on");
  assert.deepEqual([all(set, none).agents, all(set, none).login, all(set, none).pairing], ["on", "on", "on"]);
  // what is on stays on, even when the step was skipped later
  assert.equal(all(set, { ...seen, skipped: new Set(["agents"]) }).agents, "on");
  assert.deepEqual([all(bare, seen).agents, all(bare, seen).login], ["not found", "not here"]);

  const broken = with_({ agents: makeAgents({ claude: { hook: hookOf("claude", "broken", "bad json") } }) });
  assert.equal(status("agents", broken, none), "needs you");
  const other = with_({ agents: makeAgents({ claude: { hook: hookOf("claude", "other", "other-hud") } }) });
  assert.equal(status("agents", other, none), "needs you");

  // an agent with no hook (like Antigravity) is done once visited
  const antiOnly = with_({ agents: makeAgents({ claude: { found: false }, antigravity: { found: true } }) });
  assert.equal(status("agents", antiOnly, none), "to do");
  assert.equal(status("agents", antiOnly, seen), "done");
});

test("a folder that is not there is not counted", () => {
  const gone = (chosen, missing) => with_({ folders: { ...fresh.folders, chosen, missing } });
  const line = (data) => summary(data).find((l) => l.id === "folders").text;
  assert.deepEqual([status("folders", gone(["/away"], ["/away"]), none), line(gone(["/away"], ["/away"]))], ["to do", "None"]);
  assert.deepEqual([status("folders", gone(["~/projects", "/away"], ["/away"]), none), line(gone(["~/projects", "/away"], ["/away"]))], ["on", "1 folder"]);
});

test("folders: found, chosen before, typed in, and gone", () => {
  const data = with_({ folders: { chosen: ["~/projects", "/away"], found: [{ path: "~/projects", projects: 1 }, { path: "/Users/x/code", projects: 7 }], missing: ["/away"] } });
  assert.deepEqual(folderRows(data, { ...draftOf(data), folders: ["~/projects", "/new"] }), [
    { path: "~/projects", note: "1 project", on: true }, { path: "/Users/x/code", note: "7 projects", on: false },
    { path: "/away", note: "not there now", on: false }, { path: "/new", note: "", on: true },
  ]);
});

test("names of players and terminals", () => {
  assert.deepEqual(musicRows(fresh).map((r) => r[1]), ["Whatever plays", "Spotify", "Music", "None"]);
  assert.deepEqual(musicRows(with_({ music: { player: "vlc", choices: ["auto", "none"] } })).map((r) => r[0]), ["auto", "none", "vlc"]);
  assert.deepEqual(terminalRows(fresh).map((r) => r[0]), ["auto", "iterm", "terminal"]);
  assert.deepEqual(terminalRows(with_({ terminal: { chosen: "custom", found: [] } })).map((r) => r[0]), ["auto", "custom"]);
});

test("pairing sends only what was clicked", () => {
  assert.deepEqual([pairing.code.what, pairing.code.body], ["code", {}]);
  assert.deepEqual(pairing.add(" claude-hud|lap|… ").body, { code: "claude-hud|lap|…" });
  assert.deepEqual(pairing.forget("lap", 1).body, { forget: "lap" });
  assert.deepEqual(primary("pairing", fresh, draftOf(fresh)), { label: "Next" }, "the main button never asks for the code");
});

test("a computer that is removed while others stay paired still knows the key, and that is said", () => {
  assert.equal(pairing.forget("lap", 1).done, "lap is removed.");
  assert.equal(pairing.forget("lap", 2).done, "lap is off the list, but it still knows the common key. To lock it out, remove all computers and pair the others again.");
});

test("says when a change counts only after a restart", () => {
  const later = " It counts once the HUD has started again.", waits = with_({ restart: true, can_restart: true });
  const sends = [pairing.add("x"), pairing.forget("lap", 2), { what: "save", body: { folders: [] }, done: "Saved." }, { what: "save", body: { player: "none" }, done: "Saved." }];
  for (const send of sends) {
    assert.equal(saidOf(send, waits), send.done + later);
    assert.equal(saidOf(send, fresh), send.done, "nothing waits");
    assert.equal(saidOf(send, with_({ restart: true, can_restart: false })), send.done);
  }
  // these count at once, whatever else is waiting
  for (const send of [pairing.forget("lap", 1), removeHookFor(fresh.agents[0]), toggleAgent(fresh.agents[0]), { what: "save", body: { terminal: "auto" }, done: "Saved." }]) {
    assert.equal(saidOf(send, waits), send.done);
  }
});

test("what was typed is what the step's buttons send", () => {
  const draft = draftOf(fresh);
  assert.deepEqual(adding("folders", fresh, draft, " /new ").body, { folders: ["~/projects", "/new"] });
  assert.deepEqual(adding("pairing", fresh, draft, "claude-hud|… "), pairing.add("claude-hud|…"));
  assert.deepEqual([adding("folders", fresh, draft, "  "), adding("pairing", fresh, draft, ""), adding("look", fresh, draft, "x")], [null, null, null]);
});

test("the end restarts only when something needs it and the app can", () => {
  const end = (data) => primary("done", data, draftOf(data));
  assert.deepEqual([end(set).label, end(set).send.what], ["Finish and restart the HUD", "restart"]);
  for (const data of [fresh, with_({ restart: true, can_restart: false })]) {
    assert.deepEqual([end(data).label, end(data).send.what, end(data).send.body], ["Finish", "window", { on: false }]);
  }
});

test("the summary has a line for every step", () => {
  for (const data of [fresh, set, bare]) {
    assert.deepEqual(summary(data).map((l) => l.id), STEPS.slice(0, -1).map((s) => s.id));
  }
  const line = (data, id) => summary(data).find((l) => l.id === id).text;
  assert.deepEqual([line(set, "agents"), line(set, "pairing"), line(fresh, "plan_limits"), line(bare, "login"), line(set, "look")],
    ["Claude answers here", "lap", "Off", "Not available", "See-through, with the crew"]);

  const both = with_({ agents: makeAgents({ claude: { hook: hookOf("claude", "on") }, codex: { found: true, hook: hookOf("codex", "on") } }) });
  assert.equal(line(both, "agents"), "Claude, Codex answer here");
  assert.equal(line(bare, "agents"), "Not found");
});

test("says where the sign-in goes", () => {
  assert.equal(PLAN_LIMITS_TEXT, "Asks Anthropic how much of Claude's plan is used. For this the HUD reads Claude Code's sign-in and sends it to Anthropic, and nowhere else. Without it the meters show an estimate from the logs on this computer.");
});

test("text can be read on its background", () => {
  const css = readFileSync(new URL("../setup/setup.css", import.meta.url), "utf8");
  const value = (name) => css.match(new RegExp(`--${name}: ([^;]+);`))[1];
  const rgb = (v) => (v[0] === "#" ? [1, 3, 5].map((i) => parseInt(v.slice(i, i + 2), 16)).concat(1) : v.match(/[\d.]+/g).map(Number));
  const on = (top, under) => top.slice(0, 3).map((c, i) => c * top[3] + under[i] * (1 - top[3]));
  const light = (c) => c.map((v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
  for (const under of ["bg", "surface"]) {
    const back = rgb(value(under));
    for (const name of ["t1", "t2", "t3", "accent", "up", "down"]) {
      const [a, b] = [light(on(rgb(value(name)), back)), light(back.slice(0, 3))];
      assert.ok((a + 0.05) / (b + 0.05) >= 4.5, `${name} on ${under}`);
    }
  }
});
