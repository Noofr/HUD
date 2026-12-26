// The room the Live tile takes. With Projects right below it the two share their height: Live folds to a strip while
// there is nothing to show, grows for what a request needs, and comes back to the size the user gave it.
import { restoreNeedHeight } from "../layout.js";

const GAP = 22, STRIP = 64, MOST = 0.7, MS = 460;
const stripShare = (availH, c) => { const ah = availH - GAP * (c.mods.length - 1); return ah > 4 * STRIP ? STRIP / ah : null; };
function pairOf(lay) {
  for (const c of lay?.cols || []) {
    const i = c.mods.findIndex((m) => m.id === "need");
    if (i >= 0 && c.mods[i + 1]?.id === "resume") return { c, a: c.mods[i], b: c.mods[i + 1] };
  }
  return null;
}
const cap = (total) => total - Math.min(0.1, total / 2);
const give = (p, h) => { const total = p.a.h + p.b.h; p.a.h = Math.min(h, cap(total)); p.b.h = total - p.a.h; };

// page: L, geo, layout(), drag, calm. tile(): the tile's element, if it is there.
export function createRoom({ page, tile, frame = (f) => requestAnimationFrame(f), now = () => performance.now() }) {
  let own = null;   // the height the user gave it, as a share
  let open = true, grown = false, moving = false, turn = 0;
  let shown = null;   // the height on its way between strip and open; the layout keeps the user's

  const strip1 = (p) => (page.geo && p ? stripShare(page.geo.availH, p.c) : null);
  const base = () => restoreNeedHeight(own, strip1(pairOf(page.L)), 0.30);
  function wanted(px) {
    const b = base(), p = pairOf(page.L), need = page.geo && p ? px?.() : null;
    if (need == null) return b;
    const want = Math.min(MOST, Math.max(b, need / (page.geo.availH - GAP * (p.c.mods.length - 1))));
    grown = want > b + 0.005;
    return want;
  }

  // visual: only what is shown moves, the layout keeps the user's size
  function move(target, done, { visual = false, from: start = null } = {}) {
    const pair = pairOf(page.L); if (!pair) return;
    const from = start ?? shown ?? pair.a.h, t0 = now(), ms = page.calm || globalThis.document?.hidden ? 1 : MS, mine = ++turn;
    const goal = Math.max(0.01, Math.min(target ?? from, cap(pair.a.h + pair.b.h)));   // no target: the window has no size yet, the strip is set once it has
    const onlyShown = visual || start != null;
    moving = true;
    if (!onlyShown) shown = null;
    (function step(t) {
      if (mine !== turn) return;   // a newer one took over
      const p = pairOf(page.L);
      if (!p) { moving = false; shown = null; return; }
      const k = Math.min(1, (t - t0) / ms), h = from + (goal - from) * (1 - Math.pow(1 - k, 3));
      if (onlyShown) shown = h; else { p.b.h += p.a.h - h; p.a.h = h; }
      page.layout();
      if (k < 1) return frame(step);
      if (!visual && start != null) give(p, goal);
      shown = null; moving = false; page.layout(); done?.();
    })(t0);
  }

  function setOpen(next, px, opened) {
    if (next === open) return;
    open = next;
    const pair = pairOf(page.L), ss = strip1(pair);
    tile()?.classList.toggle("clear", !open);
    if (open) return move(wanted(px), opened, { from: ss != null && pair ? Math.min(ss, cap(pair.a.h + pair.b.h)) : pair?.a.h });
    let from = null;
    if (grown && pair) { from = shown ?? pair.a.h; give(pair, base()); }   // fold from the grown height, but leave the user's size in the layout
    else if (pair) own = restoreNeedHeight(pair.a.h, ss, null) ?? own;
    grown = false;
    move(ss, null, { visual: true, from });
  }

  return {
    /** What the tile wants now. open: false folds it to a strip. px(): the height its content needs, or null for the
        user's own size. fresh: something new, so it may shrink too. opened(): called when it has unfolded. */
    fit({ open: next, px = null, fresh = false, opened }) {
      if (open && next && !moving && !page.drag) {
        const a = pairOf(page.L)?.a;
        if (!px && !fresh) { if (grown) { grown = false; move(base()); } }
        else {
          if (fresh && !grown && a) own = restoreNeedHeight(a.h, strip1(pairOf(page.L)), null) ?? own;
          if (!px) grown = false;
          const w = wanted(px);
          if (a && (fresh ? Math.abs(w - a.h) : w - a.h) > 0.01) move(w);
        }
      }
      setOpen(next, px, opened);
    },
    /** While it is folded or on its way: the heights to show for it and Projects. */
    strip(availH) {
      const p = open && !moving ? null : pairOf(page.L); if (!p) return null;
      const h = moving && shown != null ? Math.max(0.01, shown) : open ? null : stripShare(availH, p.c);
      if (h === null) return null;
      const total = p.a.h + p.b.h, aH = Math.min(h, cap(total));
      return { a: p.a, b: p.b, aH, bH: total - aH, folded: !open };
    },
    /** `lay` without the height it grew to: that is not the user's size. */
    ungrow(lay) { const p = grown && open && pairOf(lay); if (p) give(p, base()); return lay; },
    /** A strip never gets into a saved layout. */
    unstrip(lay, availH) { const p = pairOf(lay), ss = p && stripShare(availH, p.c); if (p && ss !== null && p.a.h <= ss + 0.01) give(p, restoreNeedHeight(own, ss, 0.30)); return lay; },
    setByHand(h) { grown = false; own = h; },
    /** The tile was taken away. */
    release() { turn++; open = true; grown = moving = false; shown = null; },
  };
}
