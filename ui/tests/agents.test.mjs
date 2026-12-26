import test from "node:test";
import assert from "node:assert/strict";
import { nameOf, several, meters, windowLabel } from "../agents.js";
import { arrange } from "../modules/vitals/module.js";

const zero = { input: 0, output: 0, cache_read: 0, cache_write: 0, weighted: 0 };

test("nameOf returns agent_name or defaults to Claude", () => {
  assert.equal(nameOf(null), "Claude");
  assert.equal(nameOf({}), "Claude");
  assert.equal(nameOf({ agent: "codex" }), "Claude");
  assert.equal(nameOf({ agent: "codex", agent_name: "Codex" }), "Codex");
  assert.equal(nameOf({ agent: "antigravity", agent_name: "Antigravity" }), "Antigravity");
});

test("several detects when sessions, permissions, and plans together span more than one agent", () => {
  assert.equal(several(null), false);
  assert.equal(several({ sessions: [], permissions: [], plans: [] }), false);
  assert.equal(several({ sessions: [{ id: "1" }], permissions: [{ id: "2" }], plans: [] }), false);
  assert.equal(several({ sessions: [{ agent: "codex" }], permissions: [], plans: [{ agent: "codex" }] }), false);
  assert.equal(several({ sessions: [{ id: "1" }], permissions: [{ agent: "codex" }], plans: [] }), true);
  assert.equal(several({ sessions: [], permissions: [], plans: [{ agent: "claude" }, { agent: "antigravity" }] }), true);
});

test("windowLabel formats standard and custom durations", () => {
  assert.equal(windowLabel(300), "5 hours");
  assert.equal(windowLabel(10080), "this week");
  assert.equal(windowLabel(4320), "3 days");
  assert.equal(windowLabel(1440), "24 hours");
  assert.equal(windowLabel(60), "1 hour");
  assert.equal(windowLabel(45), "45 min");
});

test("meters computes Claude limits and machine splits identically to vitals", () => {
  const state = {
    machine: "Desk",
    budgets: { five_hour: 1000, week: 10000 },
    limits: { five_hour: { pct: 40, resets_at: "2026-12-24T22:00:00Z" }, week: null },
    usage_by_machine: {
      Desk: { five_hour: { ...zero, weighted: 300 }, week: { ...zero, weighted: 1500 } },
      Lap: { five_hour: { ...zero, weighted: 100 }, week: { ...zero, weighted: 500 } },
    },
    plans: [{ agent: "claude", name: "Claude", of: null, windows: [{ minutes: 300, pct: 40, resets_at: "2026-12-24T22:00:00Z" }] }],
  };
  const m = meters(state);
  assert.equal(m.length, 2);
  assert.deepEqual(m[0], {
    key: "five_hour",
    who: "Claude",
    label: "5 hours",
    pct: 40,
    resets_at: "2026-12-24T22:00:00Z",
    real: true,
    parts: [["Desk", 30], ["Lap", 10]],
  });
  assert.deepEqual(m[1], {
    key: "week",
    who: "Claude",
    label: "this week",
    pct: 20,
    resets_at: null,
    real: false,
    parts: [["Desk", 15], ["Lap", 5]],
  });
});

test("meters appends other agents' plans shortest first and puts 'of' into who", () => {
  const state = {
    machine: "Desk",
    budgets: { five_hour: 1000, week: 10000 },
    limits: { five_hour: { pct: 10, resets_at: null }, week: { pct: 5, resets_at: null } },
    usage_by_machine: { Desk: { five_hour: zero, week: zero } },
    plans: [
      { agent: "claude", name: "Claude", of: null, windows: [{ minutes: 300, pct: 10 }] },
      { agent: "antigravity", name: "Antigravity", of: "Gemini Models", windows: [
        { minutes: 10080, pct: 22.4, resets_at: "2026-12-28T12:00:00Z" },
        { minutes: 300, pct: 21, resets_at: "2026-12-24T23:00:00Z" },
      ] },
      { agent: "codex", name: "Codex", of: null, windows: [{ minutes: 1440, pct: 50, resets_at: null }] },
    ],
  };
  const m = meters(state);
  assert.deepEqual(m.map((x) => [x.who, x.label, x.pct]), [
    ["Claude", "5 hours", 10],
    ["Claude", "this week", 5],
    ["Antigravity · Gemini Models", "5 hours", 21],
    ["Antigravity · Gemini Models", "this week", 22.4],
    ["Codex", "24 hours", 50],
  ]);
});

test("meters leaves Claude out when Claude has no limits, used nothing in the week, and another agent has a plan", () => {
  const state = {
    machine: "Desk",
    budgets: { five_hour: 1000, week: 10000 },
    limits: null,
    usage_by_machine: { Desk: { five_hour: zero, week: zero } },
    plans: [{ agent: "codex", name: "Codex", of: null, windows: [{ minutes: 300, pct: 15, resets_at: null }] }],
  };
  const m = meters(state);
  assert.equal(m.length, 1);
  assert.equal(m[0].who, "Codex");
  assert.equal(m[0].label, "5 hours");
  assert.equal(m[0].pct, 15);
});

const meter = (who, label, pct, real = true) => ({ key: `${who}:${label}`, who, label, pct, real });
const two = [meter("Claude", "5 hours", 42), meter("Claude", "this week", 63), meter("Codex", "5 hours", 18), meter("Codex", "this week", 71)];

test("a small tile shows the meters that say most, in their usual order", () => {
  const list = [meter("Claude", "5 hours", 0, false), meter("Claude", "this week", 0, false), meter("Codex", "5 hours", 35), meter("Codex", "this week", 10), meter("Antigravity", "5 hours", 80), meter("Antigravity", "this week", 0)];
  assert.deepEqual(arrange(list, 540, 100, false).shown.map((m) => m.key), ["Codex:5 hours", "Antigravity:5 hours"]);
});

test("meters stand in even rows, and a low tile leaves out their last line", () => {
  assert.deepEqual(arrange(two, 593, 148, false), { shown: two, cols: 3, short: true });    // with processor and memory: three and three
  assert.deepEqual(arrange(two, 593, 180, false), { shown: two, cols: 3, short: false });
  assert.deepEqual(arrange(two, 900, 180, false), { shown: two, cols: 6, short: false });   // room for all in one row
  assert.deepEqual(arrange(two, 280, 180, false), { shown: [two[1], two[3]], cols: 2, short: false });   // a narrow tile has no last line
});
