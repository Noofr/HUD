import test from "node:test";
import assert from "node:assert";
import { migrateLayout, matchProject, latestByProject, timelineGroups, isHidden, setStatus, STAGES, STAGE_SHORT } from "../projects.js";

const P = [
  { name: "demo-app", root: "/Users/alex/projects/demo-app", status: { milestones: [
    { text: "Initial build", due: "2026-12-01", done: true },
    { text: "Beta release", due: "2026-12-20", done: false },
    { text: "README", due: null, done: false } ] } },
  { name: "notes", root: "/Users/alex/projects/notes", status: { milestones: [
    { text: "Ch4", due: "2026-12-05", done: false },
    { text: "Ch5", due: "2026-12-06", done: false },
    { text: "Ch6", due: "2026-12-12", done: false },
    { text: "Ch7", due: "2026-12-13", done: false } ] } },
  { name: "tools", root: "/Users/alex/projects/tools", status: null },
];

test("migrate_drops_now_into_todo", () => {
  const L = { cols: [{ mods: [["need", .17], ["resume", .83]] }, { mods: [["brain", 1]] }, { mods: [["now", .26], ["todo", .27], ["usage", .30], ["music", .17]] }] };
  migrateLayout(L);
  assert.deepStrictEqual(L.cols[2].mods.map((m) => m[0]), ["todo", "usage", "music"]);
  assert.ok(Math.abs(L.cols[2].mods[0][1] - 0.53) < 1e-9);
});
test("migrate_leaves_new_layout_alone", () => {
  const L = { cols: [{ mods: [["need", .3], ["resume", .7]] }, { mods: [["todo", .53], ["usage", .3], ["music", .17]] }] };
  assert.deepStrictEqual(migrateLayout(JSON.parse(JSON.stringify(L))), L);
});
test("migrate_spreads_now_when_no_todo", () => {
  const L = { cols: [{ mods: [["now", .5], ["a", .25], ["b", .25]] }] };
  migrateLayout(L);
  assert.deepStrictEqual(L.cols[0].mods, [["a", .5], ["b", .5]]);
});
test("local_row_matches_by_path_including_worktrees", () => {
  assert.strictEqual(matchProject({ machine: "studio", cwd: "/Users/alex/projects/demo-app/.worktrees/claude-x" }, P, "studio").name, "demo-app");
  assert.strictEqual(matchProject({ machine: "studio", cwd: "/Users/Alex/Projects/NOTES" }, P, "studio").name, "notes");
  assert.strictEqual(matchProject({ machine: "studio", cwd: "/Users/alex/projects/demo-app-old" }, P, "studio"), null);
});
test("peer_row_matches_by_segment", () => {
  assert.strictEqual(matchProject({ machine: "peer-a", cwd: "C:\\Users\\alex\\projects\\demo-app" }, P, "studio").name, "demo-app");
  assert.strictEqual(matchProject({ machine: "peer-a", cwd: "C:\\elsewhere" }, P, "studio"), null);
});
test("latest_row_wins", () => {
  const rows = [{ id: "a", machine: "studio", cwd: "/Users/alex/projects/notes", last_ts: 5 }, { id: "b", machine: "studio", cwd: "/Users/alex/projects/notes", last_ts: 9 }, { id: "c", machine: "studio", cwd: "/tmp", last_ts: 99 }];
  const m = latestByProject(rows, P, "studio");
  assert.strictEqual(m.get("notes").id, "b");
  assert.strictEqual(m.size, 1);
});
test("today_is_this_week_not_overdue", () => {
  const g = timelineGroups(P, "2026-12-06");
  const at = (label) => (g.find((x) => x.label === label) || { items: [] }).items.map((i) => i.text);
  assert.deepStrictEqual(at("Overdue"), ["Ch4"]);
  assert.deepStrictEqual(at("This week"), ["Ch5", "Ch6"]);
  assert.deepStrictEqual(at("Later"), ["Ch7", "Beta release"]);
  assert.deepStrictEqual(g.map((x) => x.label), ["Overdue", "This week", "Later"]);
  const pt = g[2].items.find((i) => i.text === "Beta release");
  assert.deepStrictEqual([pt.project, pt.index, pt.due], ["demo-app", 1, "2026-12-20"]);
});
test("undated_and_done_are_left_out", () => {
  const all = timelineGroups(P, "2026-12-06").flatMap((g) => g.items.map((i) => i.text));
  assert.ok(!all.includes("README") && !all.includes("Initial build"));
  assert.deepStrictEqual(timelineGroups([P[2]], "2026-12-06"), []);
});
test("stages_are_fixed", () => {
  assert.deepStrictEqual(STAGES, ["planning", "designing", "development", "refining", "live"]);
  assert.strictEqual(STAGE_SHORT.development, "DEV");
});
test("the_timeline_can_look_a_month_ahead", () => {
  const p = [{ name: "a", status: { milestones: ["2026-12-05", "2026-12-06", "2027-01-04", "2027-01-05"].map((due) => ({ text: due, due, done: false })) } }];
  assert.deepStrictEqual(timelineGroups(p, "2026-12-06", "month").map((g) => [g.label, g.items.length]), [["Overdue", 1], ["This month", 2], ["Later", 1]]);
});
test("a_status_change_is_sent_and_shown_and_a_refusal_said", async () => {
  const did = [], hud = (r) => ({ act: async (p, b) => { did.push([p, b]); if (!r) throw new Error("gone"); return r; }, toast: (t) => did.push(t), refresh: async (t) => did.push(["refresh", t]) });
  const sent = ["/api/projects/status", { name: "a", stage: "live" }], fresh = ["refresh", "projects"];
  assert.deepStrictEqual([await setStatus(hud({ ok: true }), "a", { stage: "live" }), did.splice(0)], [true, [sent, fresh]]);
  assert.deepStrictEqual([await setStatus(hud({ ok: false, error: "No file" }), "a", { stage: "live" }), did.splice(0)], [false, [sent, "No file", fresh]]);
  assert.deepStrictEqual([await setStatus(hud(null), "a", { stage: "live" }), did.splice(0)], [false, [sent, "The HUD did not respond"]]);
});

test("a hidden project stays hidden, whichever computer it was last worked on", () => {
  const hidden = ["p:PC|logs", "s:notes", "tools"];
  assert.deepStrictEqual(["logs", "notes", "tools", "PC|logs"].map((name) => isHidden(hidden, name)), [true, false, false, false]);
  assert.strictEqual(isHidden([], "logs"), false);
});
