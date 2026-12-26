/* The buddies rest when nothing happens. After `after` ms with no stir they all go to sleep, and each page stops its crew
   drawing loop once they lie still. A stir is a session starting, ending or changing phase, a helper joining or leaving,
   a permission request, or the person's own input. Tool-by-tool work is not a stir, so a long run lets them doze. */
export const restSig = (st) => JSON.stringify([
  st.sessions.filter((s) => s.phase !== "idle").map((s) => [s.machine, s.id, s.phase, s.agents.map((a) => a.id)]),
  st.permissions.map((q) => q.session_id),
]);

export function createRest({ after = 30000, now = () => performance.now() } = {}) {
  let at = now(), sig = null;
  return {
    stir() { at = now(); },
    // true when the state differs from the last one seen (and counts as a stir)
    seen(st) { const s = restSig(st); if (s === sig) return false; sig = s; at = now(); return true; },
    drowsy: () => now() - at > after,
  };
}
