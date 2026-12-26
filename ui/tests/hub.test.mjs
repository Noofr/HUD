import test from "node:test";
import assert from "node:assert";
import { createHub } from "../dashboard/hub.js";

test("a_listener_gets_the_last_value_at_once_and_every_new_one", () => {
  const hub = createHub(), a = [], b = [];
  hub.on("projects", (v) => a.push(v));
  hub.hear("projects", 1);
  const end = hub.on("projects", (v) => b.push(v));
  hub.hear("projects", 2);
  end();
  hub.hear("projects", 3);
  assert.deepStrictEqual([a, b], [[1, 2, 3], [1, 2]]);
});

test("only_what_someone_listens_to_is_asked_for", () => {
  const hub = createHub();
  const ends = [hub.on("state", () => {}), hub.on("state", () => {}), hub.on("media?from=Lap", () => {}), hub.on("settings", () => {})];
  assert.deepStrictEqual(hub.topics(), ["state", "media?from=Lap"], "the settings do not come over the line");
  ends[0]();
  assert.deepStrictEqual(hub.topics(), ["state", "media?from=Lap"]);
  ends[1](); ends[2]();
  assert.deepStrictEqual(hub.topics(), []);
});

test("what_nobody_listened_to_since_is_not_shown_as_new", () => {
  const hub = createHub(), late = [];
  const end = hub.on("system", () => {});
  hub.hear("system", "old");
  end();
  hub.on("system", (v) => late.push(v));
  assert.deepStrictEqual(late, [], "nothing kept it up to date meanwhile");
});

test("one_that_throws_does_not_starve_the_others", () => {
  const said = [], hub = createHub({ log: (m) => said.push(m) }), got = [];
  hub.on("state", () => { throw new Error("broken"); });
  hub.on("state", (v) => got.push(v));
  hub.onLost(() => got.push("lost"));
  hub.hear("state", 1);
  hub.lost();
  assert.deepStrictEqual(got, [1, "lost"]);
  assert.match(said[0], /state.*broken/);
});

test("lost_forgets_all_values_except_settings", () => {
  const hub = createHub(), seenState = [], seenSettings = [];
  hub.on("state", () => {});
  hub.hear("state", { old: true });
  hub.hear("settings", { theme: "dark" });
  hub.lost();
  hub.on("state", (v) => seenState.push(v));
  hub.on("settings", (v) => seenSettings.push(v));
  assert.deepStrictEqual(seenState, []);
  assert.deepStrictEqual(seenSettings, [{ theme: "dark" }]);
});
