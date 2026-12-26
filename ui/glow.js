/* Music gate: the lava lamp and glow exist only while music plays and a cover scheme is ready.
   Fades in/out over 2.6 s (1 ms when calm), unmounts after the fade out. Pure: all effects are injected. */

export function createGlowGate({
  mount, unmount, level, calm = false,
  raf = (fn) => requestAnimationFrame(fn),
  now = () => performance.now(),
}) {
  const dur = calm ? 1 : 2600;
  let live = false, cover = null, isPaused = false, mounted = false;
  let cur = 0, target = 0, run = 0;

  const smooth = (k) => k * k * (3 - 2 * k);

  function fade(to) {
    target = to;
    const from = cur, t0 = now(), id = ++run; let last = -Infinity;
    (function step() {
      if (id !== run) return;
      const ts = now(), k = Math.max(0, Math.min(1, (ts - t0) / dur));
      if (k === 1 || ts - last >= 40) { last = ts; cur = from + (to - from) * smooth(k); if (k === 1) cur = to; level(cur); }
      if (k < 1) raf(step);
      else if (to === 0 && mounted) { mounted = false; unmount(); }
    })();
  }

  function start(scheme) {
    if (!mounted) { mounted = true; cur = 0; mount(scheme); }
    if (target !== 1) fade(1);
  }

  function state() {
    if (isPaused) return "off";
    if (!mounted) return live ? "waiting" : "off";
    if (target === 0) return "out";
    return cur >= 1 ? "on" : "in";
  }

  return {
    music(isLive, art) {
      live = !!isLive; cover = art || null;
      if (isPaused) return;
      if (!live) {
        if (mounted && target !== 0) fade(0);
        return;
      }
      if (cover) { start(cover); return; }
      if (mounted && target !== 1) fade(1);
    },
    paused(on) {
      on = !!on;
      if (on === isPaused) return;
      isPaused = on;
      if (on) {
        run++;
        if (mounted) { mounted = false; unmount(); }
        cur = 0; target = 0;
      } else if (live && cover) {
        mounted = true; mount(cover); cur = target = 1; run++; level(1);
      }
    },
    state,
  };
}

/* Opening the dashboard: the music state from before the fold is stale (nothing polls while folded), so ask once
   before unpausing the gate. A poll that fails or takes longer than `wait` counts as not live; the next regular
   poll fades the glow in if music is in fact playing. Nothing is unpaused if the dashboard folded again meanwhile. */
export async function freshThenUnpause({ poll, notLive, unpause, open, wait = 1500 }) {
  let timer, ok = false;
  try {
    ok = await Promise.race([Promise.resolve().then(poll).then(() => true), new Promise((r) => { timer = setTimeout(() => r(false), wait); })]);
  } catch (e) { ok = false; }
  clearTimeout(timer);
  if (!open()) return;
  if (!ok) notLive();
  unpause();
}
