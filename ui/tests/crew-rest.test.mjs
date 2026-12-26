import { test } from "node:test";
import assert from "node:assert/strict";
import { createRest } from "../crew-rest.js";

const st = (phase, agents = []) => ({ sessions: [{ machine: "Mac", id: "a", phase, agents }], permissions: [] });

test("the crew dozes after a quiet spell and wakes on a real change", () => {
  let t = 0; const r = createRest({ after: 1000, now: () => t });
  assert.equal(r.seen(st("working")), true);
  t = 999; assert.equal(r.drowsy(), false);
  t = 1001; assert.equal(r.drowsy(), true);
  assert.equal(r.seen(st("working")), false, "the same state is not a stir");
  assert.equal(r.drowsy(), true);
  assert.equal(r.seen(st("waiting")), true, "a phase change is");
  assert.equal(r.drowsy(), false);
  t = 2100; assert.equal(r.seen(st("waiting", [{ id: "h1" }])), true, "a helper joining is");
  t = 3200; assert.equal(r.drowsy(), true); r.stir(); assert.equal(r.drowsy(), false, "input wakes them");
});

test("idle sessions and tool activity do not stir the crew", () => {
  let t = 0; const r = createRest({ after: 10, now: () => t });
  r.seen({ sessions: [{ machine: "Mac", id: "a", phase: "idle", agents: [], last_ts: 1 }], permissions: [] });
  t = 20;
  assert.equal(r.seen({ sessions: [{ machine: "Mac", id: "a", phase: "idle", agents: [], last_ts: 2 }], permissions: [] }), false);
  assert.equal(r.seen({ sessions: [{ machine: "Mac", id: "b", phase: "working", agents: [], last_ts: 3 }], permissions: [] }), true);
  t = 40; assert.equal(r.seen({ sessions: [{ machine: "Mac", id: "b", phase: "working", agents: [], last_ts: 9 }], permissions: [] }), false);
  assert.equal(r.drowsy(), true);
});
