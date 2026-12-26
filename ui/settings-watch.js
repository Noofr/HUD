/* Re-read the synced settings when the core's settings_rev moves, so an open page never pushes a stale value back. The
   first one counts as moved: a page may rest for hours between its start and the first state it hears.
   seen(rev) is called with every state that arrives; editing() is called whenever this page saves a setting itself. */
export function createSettingsWatch({ read, apply, now = () => Date.now(), quietMs = 1500, setTimeout: setT = globalThis.setTimeout }) {
  let known = null, pending = false, reading = false, waiting = false, lastEdit = -Infinity;
  const quiet = () => now() - lastEdit >= quietMs;
  const later = () => { if (!waiting) { waiting = true; setT(() => { waiting = false; settle(); }, quietMs); } };   // nothing arrives while nothing changes
  async function settle() {
    if (!pending || reading) return;
    if (!quiet()) return later();
    reading = true;
    const at = known;   // a newer rev arriving mid-read stays pending
    try { const s = await read(); if (!quiet()) return; /* edited mid-read: stay pending */ if (known === at) pending = false; if (apply(s) === false) pending = true; /* not now: try again */ } catch (e) { /* keep pending */ }
    finally { reading = false; if (pending) later(); }
  }
  async function seen(rev) {
    if (typeof rev !== "number") return;
    if (rev !== known) { known = rev; pending = true; }
    await settle();
  }
  return { seen, editing() { lastEdit = now(); } };
}

/* Debounces settings saves while merging all pending changes so a second change never drops the first. */
export function createSettingsSaver({ save, delayMs = 250, setTimeout: setT = globalThis.setTimeout, clearTimeout: clearT = globalThis.clearTimeout }) {
  let pending = {}, timer = null;
  return (changes, immediate = false) => {
    Object.assign(pending, changes);
    clearT(timer);
    timer = setT(() => {
      const batch = pending;
      pending = {};
      timer = null;
      save(batch);
    }, immediate ? 0 : delayMs);
  };
}
