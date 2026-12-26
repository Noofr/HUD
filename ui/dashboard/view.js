// Dashboard or widget. Folding: every tile shrinks and flies into the spot where the small widget's window sits, nearest
// first, and the widget's own window fades up as they land. Every tile shrinks by the same amount on the same curve, and
// opening is the fold played exactly backwards. The windows themselves never move; only their contents do.
import { freshThenUnpause } from "../glow.js";

const DUR = 620, LAG = 180, ALL = DUR + LAG, CURVE = "cubic-bezier(.45,0,.2,1)", SMALL = 0.2;
const fin = (v) => (Number.isFinite(v) ? v : 0);

export function createView(page) {
  const { el, calm, py, hudLog } = page, body = document.body.classList;
  let folded = false, covered = false, heavyOn = true, widget = null, next = null;
  const settled = () => Object.values(el).forEach((m) => m.getAnimations().forEach((an) => an.cancel()));

  async function morph(to, instant) {
    hudLog(`morph ${to}${instant ? " (instant)" : ""}: mode ${page.mode}, flying ${page.flying}`);
    if (page.flying) { next = { to, instant }; return; }
    if (page.mode === to) return;
    page.flying = true;
    try { await fly(to, instant); } catch (e) { hudLog("morph failed " + (e && e.stack || e)); page.mode = to; } finally { page.flying = false; const q = next; next = null; if (q && q.to !== page.mode) await morph(q.to, q.instant); }
  }

  async function fly(to, instant) {
    if (to === "widget" && page.editing) page.editor.setEditing(false, { instant: true });
    try { if (py()) widget = await py().widget_rect(); } catch (e) {}
    const wr = widget || { x: innerWidth - 424, y: 0, w: 424, h: 712, gutter: 24 }, wx = wr.x + (wr.w + wr.gutter) / 2, wy = wr.y + (wr.h - wr.gutter) / 2, fold = to === "widget";
    settled();
    // offsetLeft/Width ignore transforms and always exist, even before the layout has been applied
    const parts = Object.values(el).map((m) => { const dx = fin(wx - (m.offsetLeft + m.offsetWidth / 2)), dy = fin(wy - (m.offsetTop + m.offsetHeight / 2));
      return { m, d: Math.hypot(dx, dy), frames: [{ transform: "none", opacity: 1 }, { opacity: 1, offset: 0.35 }, { transform: `translate(${dx}px, ${dy}px) scale(${SMALL})`, opacity: 0 }] }; });
    const far = Math.max(1, ...parts.map((q) => q.d));
    if (!fold) { folded = false; syncPause({ deferHeavy: true }); body.remove("as-widget"); }
    body.add("folding");
    // each tile starts a little later the further it is from the widget; padding the end keeps every animation the same length, so opening is the fold played exactly backwards
    const runs = parts.map((q) => { const wait = (q.d / far) * LAG; return q.m.animate(q.frames, { duration: DUR, delay: fold ? wait : LAG - wait, endDelay: fold ? LAG - wait : wait, easing: CURVE, fill: "both", direction: fold ? "normal" : "reverse" }); });
    if (!calm && !instant) {
      if (fold) setTimeout(() => { try { py()?.show_widget(); } catch (e) {} }, ALL * 0.45);
      // never wait forever: a page that stops drawing can leave an animation unfinished
      await Promise.race([Promise.all(runs.map((r) => r.finished)), new Promise((r) => setTimeout(r, ALL + 400))]);
    }
    runs.forEach((r) => { try { r.finish(); } catch (e) {} });
    body.remove("folding");
    if (fold) body.add("as-widget");
    else {
      settled();
      // the web view sometimes leaves a big tile's contents undrawn after it was shrunk; making them be drawn afresh fixes it
      requestAnimationFrame(() => Object.values(el).forEach((m) => { const i = m.querySelector(".in"); if (i) { i.style.display = "none"; void i.offsetHeight; i.style.display = ""; } }));
      setTimeout(() => !folded && heavy(true), 150);
    }
    page.mode = to;
    hudLog(`morph ${to} done`);
    if (fold) { folded = true; syncPause(); if (!instant) try { py()?.dashboard_folded(); } catch (e) {} }
  }

  // Folding unloads the heavy parts. Covered or hidden, everything only holds its last picture, so nothing flashes when
  // the window shows again.
  function syncPause({ deferHeavy = false } = {}) {
    if (folded) heavy(false);
    const next = folded || covered || document.hidden;
    if (next === page.paused) return;
    page.paused = next;
    body.toggle("resting", next);
    page.tiles.pause(next);
    page.logo.rest();
    page.backdrop.paint();
    page.data.want();
    if (next) return;
    if (!deferHeavy) { heavy(true); page.readSettings(); page.crew.wake(); }
    page.topbar.tick();
    page.tiles.tick();
  }

  // The moving background, logo, brain and crew are stopped while folded (hiding the web view itself would be cheaper,
  // but it costs the window its see-through background). They restart only once the tiles have landed, so starting them
  // up never stalls the animation; the tiles keep their last colours meanwhile.
  function heavy(on) {
    dispatchEvent(new CustomEvent("hud:fold", { detail: !on }));
    if (on === heavyOn) return;
    heavyOn = on;
    const { backdrop } = page, { glow } = backdrop;
    if (!on) backdrop.fold(true);
    // the music state is from before the fold: ask once before the glow comes back, so a stopped song's glow never pops in
    else if (el.music) freshThenUnpause({ poll: () => page.data.latest("media").catch((e) => { if (!glow.known()) throw e; }), notLive: () => glow.music(false, null), unpause: () => backdrop.fold(false), open: () => !folded });
    else { glow.music(false, null); backdrop.fold(false); }
    page.logo.pause(!on);
    if (on) { page.readSettings(); page.crew.wake(); }
  }

  document.addEventListener("visibilitychange", () => syncPause());
  return { morph, cover(on) { covered = !!on; syncPause(); } };
}
