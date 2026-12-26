import test from "node:test";
import assert from "node:assert";
import { kindOf, labels, pick, ready, answersBody, questionsHtml, NO_LONGER_WAITING, noLongerWaiting, pruneGone, inPlace } from "../perm-answers.js";

const Q = [
  { question: "Which framework?", header: "Framework", multiSelect: false, options: [{ label: "React", description: "lib" }, { label: "Vue", description: "" }] },
  { question: "Extras?", header: "Extras", multiSelect: true, options: [{ label: "A" }, { label: "B" }, { label: "C" }] },
];
const esc = (s) => String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));

test("kind_follows_the_tool", () => {
  assert.strictEqual(kindOf({ tool: "AskUserQuestion", questions: Q }), "ask");
  assert.strictEqual(kindOf({ tool: "AskUserQuestion" }), "plain", "no structured questions (old peer): plain card");
  assert.strictEqual(kindOf({ tool: "ExitPlanMode" }), "plan");
  assert.strictEqual(kindOf({ tool: "Bash" }), "plain");
  assert.strictEqual(kindOf(null), "plain");
});
test("labels_fit_the_kind", () => {
  assert.deepStrictEqual(labels("plan"), { allow: "Approve plan", deny: "Keep planning" });
  assert.deepStrictEqual(labels("plain"), { allow: "Allow", deny: "Deny" });
});
test("single_select_replaces_multi_toggles", () => {
  let s = pick([], 0, 1, false);
  assert.deepStrictEqual(s, [[1]]);
  s = pick(s, 0, 0, false);
  assert.deepStrictEqual(s, [[0]]);
  s = pick(s, 0, 0, false);
  assert.deepStrictEqual(s, [[0]], "tapping the picked one keeps it");
  s = pick(s, 1, 2, true); s = pick(s, 1, 0, true);
  assert.deepStrictEqual(s, [[0], [0, 2]]);
  s = pick(s, 1, 2, true);
  assert.deepStrictEqual(s, [[0], [0]]);
});
test("pick_never_mutates", () => {
  const a = [[0], [1]]; pick(a, 1, 2, true); pick(a, 0, 1, false);
  assert.deepStrictEqual(a, [[0], [1]]);
});
test("ready_only_when_every_question_answered", () => {
  assert.strictEqual(ready(Q, []), false);
  assert.strictEqual(ready(Q, [[0]]), false);
  assert.strictEqual(ready(Q, [[0], []]), false);
  assert.strictEqual(ready(Q, [[0], [1, 2]]), true);
  assert.strictEqual(ready([], []), false);
  assert.strictEqual(ready(Q, [[0, 1], [1]]), false, "single-select with two picks");
});
test("answers_body_is_sorted_indices_per_question", () => {
  assert.deepStrictEqual(answersBody(Q, [[1], [2, 0]]), [[1], [0, 2]]);
});
test("questions_html_marks_picks_and_gates_send", () => {
  const h = questionsHtml(Q, [[1]], esc);
  assert.match(h, /^<div class="pq-list">.*Extras\?.*<\/div><div class="pq-act">/s, "the questions scroll, the buttons stay below them");
  assert.match(h, /data-q="0" data-o="1"[^>]*class="pq-opt on"/);
  assert.doesNotMatch(h, /data-q="0" data-o="0"[^>]*class="pq-opt on"/);
  assert.match(h, /data-act="send" disabled/);
  assert.match(h, /data-act="terminal"/);
  assert.match(h, /Which framework\?/);
  assert.doesNotMatch(h, /data-d="allow"|data-d="deny"/, "no Allow/Deny for questions");
  assert.doesNotMatch(questionsHtml(Q, [[0], [1]], esc), /data-act="send" disabled/);
  assert.match(questionsHtml([{ question: "<b>", header: "", options: [{ label: "\"x\"" }] }], [], esc), /&lt;b&gt;.*&quot;x&quot;/s);
});

test("what_an_option_means_stands_under_it", () => {
  const h = questionsHtml([{ question: "Which?", options: [{ label: "A", description: "<fast>" }, { label: "B", description: "" }] }], [], esc);
  assert.match(h, />A<small>&lt;fast&gt;<\/small><\/button>/);
  assert.match(h, />B<\/button>/);
  assert.doesNotMatch(h, /title=/);
});

test("truncated_questions_offer_only_the_terminal", () => {
  const h = questionsHtml(Q, [[0], [1]], esc, { truncated: true });
  assert.match(h, /Which framework\?/);
  assert.match(h, /data-act="terminal"/);
  assert.doesNotMatch(h, /data-act="send"/);
  assert.doesNotMatch(h, /data-o=/);
  assert.match(h, /answer it in the terminal/i);
});
test("note_shows_under_the_questions", () => {
  assert.match(questionsHtml(Q, [], esc, { note: "That request is no longer waiting — answer in the terminal" }), /class="pq-note">That request is no longer waiting — answer in the terminal</);
});
test("no_longer_waiting_text_is_shared", () => {
  assert.strictEqual(NO_LONGER_WAITING, "That request is no longer waiting — answer in the terminal");
  assert.strictEqual(noLongerWaiting({ agent: "claude" }), NO_LONGER_WAITING);
  assert.strictEqual(noLongerWaiting({ agent: "codex" }), "That request is no longer waiting — answer in its own window");
});

test("pruneGone_drops_keys_not_in_state", () => {
  const gone = new Set(["mac:1", "mac:2", "pc:3"]);
  pruneGone(gone, [{ machine: "mac", id: "2" }, { machine: "pc", id: "4" }], (p) => `${p.machine}:${p.id}`);
  assert.deepStrictEqual([...gone], ["mac:2"]);
  pruneGone(gone, [], (p) => `${p.machine}:${p.id}`);
  assert.strictEqual(gone.size, 0);
});
test("what_was_typed_waits_for_a_machine_that_is_away", () => {
  const drafts = new Map([["mac:1", "no, use the other folder"], ["pc:3", "x"], ["mac 2:1", "y"]]), key = (p) => `${p.machine}:${p.id}`;
  pruneGone(drafts, [], key, [{ name: "mac", online: false }, { name: "pc", online: true }]);
  assert.deepStrictEqual([...drafts.keys()], ["mac:1"]);
  pruneGone(drafts, [], key, [{ name: "mac", online: true }]);
  assert.strictEqual(drafts.size, 0);
});
test("requests_keep_their_places_and_new_ones_go_below", () => {
  const news = [{ id: "new" }, { id: "b" }, { id: "newer" }, { id: "a" }], key = (p) => p.id;
  assert.deepStrictEqual(inPlace(news, ["a", "over", "b"], key).map(key), ["a", "b", "new", "newer"]);
  assert.deepStrictEqual(inPlace(news, [], key), news, "nothing shown yet: as they came");
});
