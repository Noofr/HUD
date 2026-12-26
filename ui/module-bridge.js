// The only path by which a sandboxed module frame gets data. Read-only apart from `store` (the module's
// own JSON) and `fetch` (a website the user approved for this add-on; the HUD checks and asks): there is deliberately no
// message that reaches anything else. (`typing`, for the keyboard, is heard by ui/typing.js.) Contract:
// docs/modules.md.
// No DOM: the host matches window.message events to a frame id and passes `post`.

const MAX_STORE = 16384, SAVE_MS = 1000, MAX_URL = 2000, MAX_ASKING = 10;
const utf8 = new TextEncoder();
const isObj = (v) => !!v && typeof v === "object" && [Object.prototype, null].includes(Object.getPrototypeOf(v));
const plain = (v) => JSON.parse(JSON.stringify(v));
const text = (v) => (typeof v === "string" ? v : "");

// `topics`: name -> { every (ms), … }, the server's list of what a module may have (GET /api/modules). The server also
// reduces each answer to what a module may see: `form` is "web" for one that names websites, else "module".
// `closed`: nothing gets out of a frame here (platform/mod.rs in hud-app). Where that is not sure, as in an ordinary
// browser, an add-on that the user installed (it has a `rev`) gets only what may get out.
export function createBridge({ topics, fetchTopic, fetchUrl, saveData, closed = false, now = () => Date.now(), theme = () => ({}) }) {
  const frames = new Map(), shared = new Map();
  let paused = false;
  const entry = () => ({ value: undefined, at: -Infinity, busy: false });
  const send = (f, msg) => {
    try { f.post({ hud: 1, ...msg }); } catch { /* a dead frame must not starve the others */ }
  };

  // shortcut: a fetch that never settles stops its topic; give fetchTopic a timeout in the host.
  async function poll(topic, form, c, id, targets) {
    if (paused || c.busy || now() - c.at < topics.get(topic).every) return;
    c.busy = true;
    const prevAt = c.at;
    c.at = now();
    try {
      c.value = plain(await fetchTopic(topic, id, form));
      for (const f of targets()) send(f, { type: "data", topic, value: c.value });
    } catch {
      if (paused) c.at = prevAt;   // failed because of the pause: retry on the first tick after waking
    } finally {
      c.busy = false;
    }
  }

  const subscribers = (topic, form) => [...frames.values()].filter((f) => f.form === form && f.subs.has(topic));
  const sharedBy = (f, topic) => f.form + ":" + topic;   // what one form shows must never reach a tile of the other
  function refresh(f, topic) {
    if (topic !== "feed") {
      const { form } = f, key = sharedBy(f, topic);
      if (!shared.has(key)) shared.set(key, entry());
      return poll(topic, form, shared.get(key), null, () => subscribers(topic, form));
    }
    // Per instance. The identity checks drop a reply that outlived its frame or its options.
    const c = (f.feed ??= entry());
    return poll(topic, f.form, c, f.id, () => (frames.get(f.id) === f && f.feed === c && f.subs.has(topic) ? [f] : []));
  }

  function save(f) {
    const data = f.pending;
    f.pending = null;
    f.savedAt = now();
    const failed = () => { send(f, { type: "error", for: "store", error: "refused" }); return false; };
    try {
      f.saving = Promise.resolve(saveData(f.id, data)).then(() => { f.data = data; return true; }, failed);
    } catch { f.saving = Promise.resolve(failed()); }
    const saving = f.saving;
    saving.then(() => { if (f.saving === saving) f.saving = null; });
    return saving;
  }

  function store(f, data) {
    const refuse = (error) => send(f, { type: "error", for: "store", error });
    let json, copy;
    try {
      if (!isObj(data)) return refuse("refused");
      json = JSON.stringify(data);
      copy = JSON.parse(json);
    } catch {
      return refuse("refused");
    }
    if (utf8.encode(json).length > MAX_STORE) return refuse("too_big");
    f.pending = copy;
    if (now() - f.savedAt >= SAVE_MS) save(f);
  }

  // Which add-on and which tile asks is ours to say, not the frame's.
  async function ask(f, n, url) {
    if (!Number.isSafeInteger(n)) return;
    const answer = (value) => { if (frames.get(f.id) === f) send(f, { type: "fetched", n, value }); };
    const refuse = (error) => answer({ ok: false, error });
    if (paused) return refuse("paused");
    if (!f.web || typeof url !== "string" || url.length > MAX_URL) return refuse("not allowed");
    if (f.asking >= MAX_ASKING) return refuse("too many requests");
    f.asking++;
    try { answer(plain(await fetchUrl(f.addon, f.id, url))); } catch { refuse("request failed"); } finally { f.asking--; }
  }

  function detach(id) {
    const f = frames.get(id);
    if (f?.pending) save(f);
    frames.delete(id);
  }

  return {
    detach,
    async flush(id) {
      const f = frames.get(id);
      if (!f) return true;
      let saving, ok, rounds = 0;   // a tile that never stops storing doesn't hold up what waits for this
      do { saving = f.pending ? save(f) : f.saving; ok = await saving; }
      while (++rounds < 3 && frames.get(id) === f && (f.pending || (f.saving && f.saving !== saving)));
      return ok !== false;
    },
    attach({ id, manifest, opts = {}, data = {}, post }) {
      detach(id);
      const allowed = (Array.isArray(manifest?.data) ? manifest.data : []).filter((t) => topics.has(t));
      const form = manifest?.form === "web" || (manifest?.rev && !closed) ? "web" : "module", web = !!manifest?.hosts?.length;
      frames.set(id, { id, addon: manifest?.id, form, web, asking: 0, allowed: new Set(allowed), opts, data, post, ready: false, subs: new Set(), feed: null, pending: null, savedAt: -Infinity });
    },
    onMessage(id, msg) {
      const f = frames.get(id);
      if (!f || !isObj(msg) || msg.hud !== 1) return;
      const { type, topic } = msg;
      if (type === "ready") {
        f.ready = true;
        send(f, { type: "init", id, opts: f.opts, data: f.data, theme: theme(), topics: [...f.allowed] });
        if (paused) send(f, { type: "pause", on: true });
        return;
      }
      if (!f.ready) return;
      if (type === "store") return store(f, msg.data);
      if (type === "fetch") return ask(f, msg.n, msg.url);
      if (type === "unsub") { f.subs.delete(topic); return; }
      if (type !== "sub") return;
      if (!f.allowed.has(topic)) {
        const known = typeof topic === "string" && topics.has(topic);
        send(f, { type: "error", for: text(topic).slice(0, 40), error: known ? "refused" : "unknown" });
        return;
      }
      f.subs.add(topic);
      const cached = (topic === "feed" ? f.feed : shared.get(sharedBy(f, topic)))?.value;
      if (cached !== undefined) send(f, { type: "data", topic, value: cached });
      return refresh(f, topic);
    },
    setOpts(id, opts) {
      const f = frames.get(id);
      if (!f) return;
      f.opts = opts;
      f.feed = null;   // the feed URL may have changed: never replay the old one's value
      if (f.ready) send(f, { type: "opts", opts });
    },
    /** The topics that some module reads now, each with the form it gets. */
    topics() {
      const read = [...frames.values()].flatMap((f) => [...f.subs].map((topic) => [sharedBy(f, topic), { topic, form: f.form }]));
      return [...new Map(read).values()];
    },
    tick() {
      const due = [];
      for (const f of frames.values()) {
        if (f.pending && now() - f.savedAt >= SAVE_MS) save(f);
        for (const topic of f.subs) due.push(refresh(f, topic));
      }
      return Promise.all(due);
    },
    setPaused(on) {
      const next = !!on;
      if (next === paused) return;
      paused = next;
      for (const f of frames.values()) {
        if (f.ready) send(f, { type: "pause", on: paused });
      }
    },
  };
}
