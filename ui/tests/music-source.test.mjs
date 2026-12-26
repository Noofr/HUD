import test from "node:test";
import assert from "node:assert";
import { pickSource, nextPin } from "../music-source.js";

const mk = (machine) => (open, playing = false) =>
  open ? { ok: true, open: true, title: "T", artist: "A", playing, machine } : { ok: true, open: false, machine };
const L = mk("Mac"), P = mk("PC");

test("local_playing_wins", () => {
  const p = pickSource({ local: L(true, true), peers: [P(true, true)], pinned: null });
  assert.strictEqual(p.machine, "Mac"); assert.strictEqual(p.both, true);
});
test("peer_playing_beats_local_paused", () => {
  assert.strictEqual(pickSource({ local: L(true), peers: [P(true, true)], pinned: null }).machine, "PC");
});
test("local_open_beats_peer_paused", () => {
  assert.strictEqual(pickSource({ local: L(true), peers: [P(true)], pinned: null }).machine, "Mac");
});
test("peer_open_when_local_closed", () => {
  const p = pickSource({ local: L(false), peers: [P(true)], pinned: null });
  assert.strictEqual(p.machine, "PC"); assert.strictEqual(p.both, false);
});
test("nothing_open_stays_local", () => {
  const local = L(false), p = pickSource({ local, peers: [P(false)], pinned: null });
  assert.strictEqual(p.machine, "Mac"); assert.strictEqual(p.state, local);
});
test("pin_switches_and_holds", () => {
  const args = { local: L(true, true), peers: [P(true)], pinned: "PC" };
  const p = pickSource(args);
  assert.strictEqual(p.machine, "PC");
  assert.strictEqual(nextPin({ pick: p, local: args.local, peers: args.peers }), "Mac");
});
test("picker_drops_a_vanished_pin", () => {
  assert.strictEqual(pickSource({ local: L(true), peers: [], pinned: "PC" }).machine, "Mac");
});
test("no_pin_without_both", () => {
  const args = { local: L(false), peers: [P(true, true)], pinned: null };
  assert.strictEqual(nextPin({ pick: pickSource(args), local: args.local, peers: args.peers }), null);
});
