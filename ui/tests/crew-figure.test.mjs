import test from "node:test";
import assert from "node:assert/strict";
import * as figure from "../crew-figure.js";

const { GAP, sizeOf, crewOf, drawFigure } = figure;

test("the further down a helper is, the smaller", () => {
  assert.strictEqual(GAP, 22);
  assert.strictEqual(sizeOf(0), 2);
  assert.strictEqual(sizeOf(1), 1.5);
  assert.strictEqual(sizeOf(2), 1);
  assert.strictEqual(sizeOf(3), 0.75);
  assert.strictEqual(sizeOf(5), 0.75);
});

test("crewOf: 7 working sessions give 7 figures, idle give none", () => {
  const sessions = Array.from({ length: 7 }, (_, i) => ({
    machine: "M", id: "s" + i, agent: "claude", phase: "working", agents: [],
  }));
  sessions.push({ machine: "M", id: "idle1", agent: "codex", phase: "idle", agents: [{ id: "h0" }] });
  const m = crewOf({ permissions: [], sessions });
  assert.strictEqual(m.size, 7);
  assert.ok(!m.has("s:M:codex:idle1"));
  assert.ok(!m.has("a:M:codex:idle1:h0"));
});

test("crewOf: 1 session with 9 helpers gives 10 figures (no caps)", () => {
  const agents = Array.from({ length: 9 }, (_, i) => ({ id: "h" + i, depth: (i % 4) + 1 }));
  const m = crewOf({
    permissions: [],
    sessions: [{ machine: "M", id: "s1", agent: "codex", phase: "working", agents }],
  });
  assert.strictEqual(m.size, 10);
  assert.strictEqual(m.get("s:M:codex:s1").P, 2);
  assert.strictEqual(m.get("a:M:codex:s1:h0").P, 1.5);
  assert.strictEqual(m.get("a:M:codex:s1:h1").P, 1);
  assert.strictEqual(m.get("a:M:codex:s1:h2").P, 0.75);
  assert.strictEqual(m.get("a:M:codex:s1:h3").P, 0.75);
});

test("crewOf: missing depth is 1, missing agent is claude, same helper id on two machines gives two", () => {
  const m = crewOf({
    permissions: [],
    sessions: [
      { machine: "Desk", id: "s1", phase: "working", agents: [{ id: "h1" }] },
      { machine: "Lap", id: "s2", agent: "qwen", phase: "waiting", agents: [{ id: "h1", depth: 2 }] },
    ],
  });
  assert.strictEqual(m.size, 4);
  assert.strictEqual(m.get("s:Desk:claude:s1").agent, "claude");
  assert.strictEqual(m.get("s:Desk:claude:s1").P, 2);
  assert.strictEqual(m.get("a:Desk:claude:s1:h1").agent, "claude");
  assert.strictEqual(m.get("a:Desk:claude:s1:h1").P, 1.5);
  assert.strictEqual(m.get("a:Lap:qwen:s2:h1").agent, "qwen");
  assert.strictEqual(m.get("a:Lap:qwen:s2:h1").P, 1);
});

test("crewOf: guard rules for matching session and fallback", () => {
  const matching = crewOf({
    permissions: [{ session_id: "s2" }],
    sessions: [
      { machine: "M", id: "s1", phase: "working", agents: [{ id: "h1" }] },
      { machine: "M", id: "s2", phase: "waiting", agents: [{ id: "h2" }] },
    ],
  });
  assert.strictEqual(matching.get("s:M:claude:s1").guard, false);
  assert.strictEqual(matching.get("a:M:claude:s1:h1").guard, false);
  assert.strictEqual(matching.get("s:M:claude:s2").guard, true);
  assert.strictEqual(matching.get("a:M:claude:s2:h2").guard, false);

  const fallback = crewOf({
    permissions: [{ session_id: "missing" }],
    sessions: [
      { machine: "M", id: "s1", phase: "working", agents: [{ id: "h1" }] },
    ],
  });
  assert.strictEqual(fallback.get("s:M:claude:s1").guard, true);
  assert.strictEqual(fallback.get("a:M:claude:s1:h1").guard, false);
});

test("crewOf: sessions of two agents, and helpers of two sessions, may have the same id", () => {
  const s = (agent, id) => ({ machine: "M", agent, id, phase: "working", agents: [{ id: "h" }] });
  const m = crewOf({ permissions: [{ session_id: "x", agent: "qwen", machine: "M" }], sessions: [s("claude", "x"), s("qwen", "x"), s("qwen", "y")] });
  assert.strictEqual(m.size, 6);
  assert.deepStrictEqual([...m].filter(([, w]) => w.guard).map(([k]) => k), ["s:M:qwen:x"]);
});

function recordDraw(agent, P, pose) {
  const rects = [];
  const ctx = {
    fillStyle: "",
    fillRect(x, y, w, h) {
      rects.push({ c: this.fillStyle, x, y, w, h });
    },
  };
  drawFigure(ctx, agent, P, pose);
  return rects;
}

test("drawFigure: bounds and rect count across all agents, poses, and sizes", () => {
  const agents = ["claude", "codex", "antigravity", "qwen", "opencode", "custom-agent", "constructor", "__proto__"];
  const sizes = [2, 1.5, 1, 0.75];
  const eyesList = ["open", "blink", "shut", "wide"];
  const looks = [-1, 0, 1];

  for (const agent of agents) {
    for (const P of sizes) {
      for (const flying of [false, true]) {
        for (const low of [false, true]) {
          for (const moving of [false, true]) {
            for (const lift of [false, true]) {
              for (const look of looks) {
                for (const eyes of eyesList) {
                  const rects = recordDraw(agent, P, { flying, low, moving, lift, look, eyes });
                  assert.ok(rects.length > 0, `${agent} drew nothing`);
                  assert.ok(rects.length < 60, `${agent} drew ${rects.length} rects: many of them are out at once`);
                  for (const r of rects) {
                    assert.ok(r.x >= -7 * P - 0.2, `${agent} x=${r.x} < ${-7 * P}`);
                    assert.ok(r.x + r.w <= 7 * P + 0.2, `${agent} x+w=${r.x + r.w} > ${7 * P + 0.2}`);
                    assert.ok(r.y >= -9 * P - 0.2, `${agent} y=${r.y} < ${-9 * P}`);
                    assert.ok(r.y + r.h <= 0.2, `${agent} y+h=${r.y + r.h} > 0.2`);
                  }
                }
              }
            }
          }
        }
      }
    }
  }
});

test("drawFigure: different agents differ, and open vs shut eyes differ for each agent", () => {
  const basePose = { flying: false, low: false, moving: false, lift: false, look: 0, eyes: "open" };
  const shutPose = { ...basePose, eyes: "shut" };
  const claude = JSON.stringify(recordDraw("claude", 2, basePose));
  const codex = JSON.stringify(recordDraw("codex", 2, basePose));
  assert.notStrictEqual(claude, codex);

  for (const agent of ["claude", "codex", "antigravity", "qwen", "opencode", "constructor", "__proto__"]) {
    const openR = JSON.stringify(recordDraw(agent, 2, basePose));
    const shutR = JSON.stringify(recordDraw(agent, 2, shutPose));
    assert.notStrictEqual(openR, shutR, `${agent} open and shut eyes should differ`);
  }
});
