/* One line from the server carries everything the open pages show (`GET /api/live`, crates/hud-core/src/live.rs): each
   topic once, then only when it changed. A page says which topics it wants now; the line is opened again when that
   changes, and closed when nobody wants anything. A topic is written as its own address after /api/, for example
   "state" or "media?from=PC". The shell makes one for its pages; a page on its own makes its own. */
const WAITS = [1000, 2000, 4000, 8000, 10000];   // before each new try after a loss
const GATHER_MS = 30;                            // pages start and wake together: one line for all of them, not one each

export function createLive({ connect, now = () => performance.now(), setTimeout: setT = globalThis.setTimeout, clearTimeout: clearT = globalThis.clearTimeout, quietMs = 25000 }) {
  const pages = new Set(), known = new Map();    // known: topic -> { v, at }, while the line stands
  let waiting = [], wanted = "", line = null, timer = 0, losses = 0, told = false;

  const each = (which, f) => { for (const p of [...pages]) if (which(p)) try { f(p.page); } catch (e) { console.error("live: a page failed", e); } };
  // a value that is given out later than it came: its clock went on
  const current = ({ v, at }) => (v && typeof v.now === "number" ? { ...v, now: v.now + (now() - at) / 1000 } : v);

  function take(text) {
    let m;
    try { m = JSON.parse(text); } catch (e) { return; }
    losses = 0; told = false;
    const v = m.s ? null : m.v;                  // null: the server could not answer this one
    known.set(m.t, { v, at: now() });
    each((p) => p.topics.has(m.t), (page) => page.value(m.t, v));
    settle((w) => w.topic === m.t, (w) => (v === null ? w.fail(new Error("no answer")) : w.done(v)));
  }
  function settle(which, f) {
    const ready = waiting.filter(which);
    waiting = waiting.filter((w) => !which(w));
    ready.forEach(f);
  }
  const giveUp = (which) => settle(which, (w) => w.fail(new Error("gone")));

  async function open() {
    const mine = line = new AbortController(), letters = new TextDecoder();
    let silence = 0, rest = "";
    const heard = () => { clearT(silence); silence = setT(() => mine.abort(), quietMs); };
    heard();
    try {
      for await (const bytes of connect(wanted.split("\n"), mine.signal)) {
        if (mine !== line) return;
        heard();
        const lines = (rest + letters.decode(bytes, { stream: true })).split("\n");
        rest = lines.pop();
        for (const l of lines) if (l && mine === line) take(l);   // a value can change what is wanted, and so the line
      }
    } catch (e) { /* lost: below */ } finally { clearT(silence); }
    if (mine !== line) return;                   // replaced or closed on purpose
    line = null; known.clear(); giveUp(() => true);
    timer = setT(open, WAITS[Math.min(losses++, WAITS.length - 1)]);
    if (!told) { told = true; each((p) => p.topics.size, (page) => page.down()); }
  }

  function sync() {
    const all = new Set([...pages].flatMap((p) => [...p.topics])), next = [...all].sort().join("\n");
    if (next === wanted) return;
    wanted = next; told = false;
    for (const t of known.keys()) if (!all.has(t)) known.delete(t);
    clearT(timer);
    const old = line;
    line = null;
    old?.abort();
    if (wanted) timer = setT(open, GATHER_MS);
  }

  return {
    // page: { value(topic, v), down() }. Every page gets the same object: copy it before changing anything.
    join(page) {
      const me = { page, topics: new Set() };
      pages.add(me);
      return {
        want(topics) {
          if (!pages.has(me)) return;
          const before = me.topics;
          me.topics = new Set(topics);
          giveUp((w) => w.me === me && !me.topics.has(w.topic));
          for (const t of me.topics) if (!before.has(t) && known.has(t)) Promise.resolve().then(() => { if (known.has(t) && me.topics.has(t)) page.value(t, current(known.get(t))); });
          sync();
        },
        /** The value as of now, or the next one to arrive. Fails when it can no longer come: the line was lost, the server
            could not answer, or the page does not want the topic (any more). */
        latest(topic) {
          if (!me.topics.has(topic)) return Promise.reject(new Error("not wanted"));
          const k = known.get(topic);
          if (k) return k.v === null ? Promise.reject(new Error("no answer")) : Promise.resolve(current(k));
          return new Promise((done, fail) => waiting.push({ me, topic, done, fail }));
        },
        leave() { pages.delete(me); giveUp((w) => w.me === me); sync(); },
      };
    },
  };
}

export const connectWith = (token) => async function* (topics, signal) {
  const r = await fetch("/api/live?" + topics.map((t) => "topic=" + encodeURIComponent(t)).join("&"), { headers: { "X-HUD-Token": token }, cache: "no-store", signal });
  if (!r.ok) throw new Error("HTTP " + r.status);
  const reader = r.body.getReader();
  try {
    for (;;) { const { done, value } = await reader.read(); if (done) return; yield value; }
  } finally { reader.cancel().catch(() => {}); }
};

export function joinLive(token, page) {
  let live = null;
  try { if (window.parent !== window) live = window.parent.hudLive; } catch (e) { /* somebody else's frame */ }
  const me = (live || createLive({ connect: connectWith(token) })).join(page);
  addEventListener("pagehide", (e) => { if (!e.persisted) me.leave(); });   // persisted: the browser may bring this page back as it is
  return me;
}
