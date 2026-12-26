import test from "node:test";
import assert from "node:assert";
import { createRoom } from "../dashboard/room.js";

// A column 844 px high for two tiles with a 22 px gap: a share of 0.5 is 411 px, the strip 64 px.
function setup(need = 0.3, resume = 0.7, below = "resume") {
  const L = { cols: [{ w: 1, mods: [{ id: "need", h: need }, { id: below, h: resume }] }] };
  const frames = [], classes = new Set();
  const room = createRoom({
    page: { get L() { return L; }, get geo() { return { availH: 844 }; }, layout() {}, drag: null, calm: true },
    tile: () => ({ classList: { toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)) } }),
    frame: (f) => frames.push(f), now: () => 0,
  });
  const settle = () => { let t = 1000; while (frames.length) frames.splice(0).forEach((f) => f((t += 1000))); };
  const heights = () => L.cols[0].mods.map((m) => +m.h.toFixed(3));
  return { L, room, settle, heights, classes };
}
const ask = (px, more = {}) => ({ open: true, px: () => px, fresh: true, ...more });

test("a_request_gets_the_room_it_needs_and_projects_gives_it", () => {
  const { room, settle, heights } = setup();
  room.fit(ask(411)); settle();
  assert.deepStrictEqual(heights(), [0.5, 0.5], "together they still fill the column");
  room.fit(ask(5000, { fresh: false })); settle();
  assert.deepStrictEqual(heights(), [0.7, 0.3], "never more than 70 %");
  room.fit({ open: true, px: null }); settle();
  assert.deepStrictEqual(heights(), [0.3, 0.7], "and back to the user's own size");
});

test("what_is_saved_is_the_users_own_size", () => {
  const { L, room, settle } = setup(0.4, 0.6);
  room.fit(ask(500)); settle();
  const copy = room.ungrow(structuredClone(L));
  assert.deepStrictEqual(copy.cols[0].mods.map((m) => +m.h.toFixed(3)), [0.4, 0.6]);
});

test("with_nothing_to_show_it_folds_to_a_strip_that_is_never_saved", () => {
  const { L, room, settle, heights, classes } = setup(0.4, 0.6);
  room.fit({ open: false, px: null }); settle();
  assert.deepStrictEqual([heights(), classes.has("clear")], [[0.4, 0.6], true], "the layout keeps the user's size");
  const s = room.strip(844);
  assert.deepStrictEqual([+(s.aH * 822).toFixed(1), +(s.aH + s.bH).toFixed(3)], [64, 1]);
  const saved = structuredClone(L); saved.cols[0].mods[0].h = 64 / 822; saved.cols[0].mods[1].h = 1 - 64 / 822;
  room.unstrip(saved, 844);
  assert.deepStrictEqual(saved.cols[0].mods.map((m) => +m.h.toFixed(3)), [0.4, 0.6]);
  let opened = 0;
  room.fit(ask(null, { opened: () => opened++ })); settle();
  assert.deepStrictEqual([room.strip(844), heights(), opened, classes.has("clear")], [null, [0.4, 0.6], 1, false]);
});

test("a_size_set_by_hand_is_the_one_to_come_back_to", () => {
  const { L, room, settle, heights } = setup();
  room.fit(ask(411)); settle();
  L.cols[0].mods[0].h = 0.55; L.cols[0].mods[1].h = 0.45;
  room.setByHand(0.55);
  room.fit({ open: true, px: null }); settle();
  assert.deepStrictEqual(heights(), [0.55, 0.45]);
});

test("without_projects_below_nothing_moves", () => {
  const { room, settle, heights } = setup(0.4, 0.6, "todo");
  room.fit(ask(800)); settle();
  room.fit({ open: false, px: null }); settle();
  assert.deepStrictEqual([heights(), room.strip(844)], [[0.4, 0.6], null]);
});

test("a_tile_taken_away_starts_afresh", () => {
  const { room, settle } = setup();
  room.fit({ open: false, px: null }); settle();
  room.release();
  assert.strictEqual(room.strip(844), null, "open again, as at the start");
});

test("a_small_pair_keeps_half_its_height_instead_of_going_negative", () => {
  const { L, room, settle } = setup(0.04, 0.04);
  L.cols[0].mods.push({ id: "a", h: 0.23 }, { id: "b", h: 0.23 }, { id: "c", h: 0.23 }, { id: "d", h: 0.23 });
  room.fit(ask(200)); settle();
  assert.ok(L.cols[0].mods[0].h > 0 && L.cols[0].mods[1].h > 0, "both heights stay positive");
  room.fit({ open: false, px: null }); settle();
  const s = room.strip(844);
  assert.ok(s.aH > 0 && s.bH > 0, "strip keeps both heights positive");
  const copy = room.ungrow(structuredClone(L));
  assert.ok(copy.cols[0].mods[0].h > 0 && copy.cols[0].mods[1].h > 0);
});
