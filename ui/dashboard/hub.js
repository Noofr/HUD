// Who listens to which topic. The dashboard feeds it with what the live line brings; the modules take from it. No DOM.
export const SETTINGS = "settings";   // the HUD's own settings: the page has them already, so the line is not asked

// changed(): the set of topics that someone listens to is another one now.
export function createHub({ log = () => {}, changed = () => {} } = {}) {
  const ears = new Map(), last = new Map(), lostEars = new Set();
  const tell = (what, fn, v) => { try { fn(v); } catch (e) { log(`${what}: ${e}`); } };
  return {
    /** Calls `fn` with the last value at once and with every new one; returns a function that ends it. */
    on(topic, fn) {
      if (!ears.has(topic)) { ears.set(topic, new Set()); changed(); }
      const of = ears.get(topic), ear = { fn };
      of.add(ear);
      if (last.has(topic)) tell(topic, fn, last.get(topic));
      return () => {
        of.delete(ear);
        if (of.size || ears.get(topic) !== of) return;
        ears.delete(topic);
        changed();
        if (topic !== SETTINGS) last.delete(topic);   // nothing keeps it up to date any more
      };
    },
    hear(topic, v) {
      if (ears.has(topic) || topic === SETTINGS) last.set(topic, v);
      for (const ear of [...(ears.get(topic) || [])]) if (ears.get(topic)?.has(ear)) tell(topic, ear.fn, v);
    },
    onLost(fn) { const ear = { fn }; lostEars.add(ear); return () => lostEars.delete(ear); },
    lost() { for (const k of [...last.keys()]) if (k !== SETTINGS) last.delete(k); for (const ear of [...lostEars]) tell("lost", ear.fn); },
    /** What the live line should carry for the listeners. */
    topics: () => [...ears.keys()].filter((t) => t !== SETTINGS),
  };
}
