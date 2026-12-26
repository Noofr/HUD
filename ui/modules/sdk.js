/* HUD module SDK. A module is a sandboxed frame: it has no access to the HUD's API and gets
   read-only data from the dashboard by postMessage. See the modules guide in the README.
     HUD.ready(({ id, opts, data, theme, topics }) => ...)   options, stored data, theme colours
     HUD.on("state", (value) => ...)                          subscribe to a topic named in module.json "data"
     HUD.off("state")
     HUD.onOpts((opts) => ...)                                the user changed the options
     HUD.store({ ... })                                       save this module's own JSON (16 KB at most)
     HUD.fetch(url)                                           a website named in module.json "hosts" that the user approved:
                                                              resolves to { status, json } or { status, text }
     HUD.onError(({ for: what, error }) => ...)               a refusal from the dashboard
     HUD.every(ms, fn)                                        interval that stops while paused and runs once on wake */
(() => {
  const subs = {}, ready = [], optsFns = [], errFns = [], timers = new Set(), asked = new Map();
  let init = null, paused = false, asks = 0;
  const send = (m) => parent.postMessage({ hud: 1, ...m }, "*");
  const theme = (t) => { for (const [k, v] of Object.entries(t || {})) if (typeof v === "string") document.documentElement.style.setProperty("--" + k, v); };
  const setPaused = (on) => {
    const next = !!on;
    if (next === paused) return;
    paused = next;
    for (const t of [...timers]) {
      if (paused) { clearInterval(t.id); t.id = null; }
      else if (timers.has(t)) {
        try { t.fn(); } catch {}
        if (timers.has(t) && !paused && t.id === null) t.id = setInterval(t.fn, t.ms);
      }
    }
  };
  // The HUD has the keyboard only while the user types in one of its text boxes, or works in a part marked `data-keys`. This
  // tells the dashboard (ui/typing.js) when that is so here. The dashboard makes sure of the click by itself, and says when the
  // box has to be left.
  let typing = false, box, check;
  const takesKeys = (el) => !!el?.isContentEditable || !!el?.closest("[data-keys]") || (/^(INPUT|TEXTAREA)$/.test(el?.tagName) && !/^(button|checkbox|color|file|image|radio|range|reset|submit)$/.test(el.type));
  const lookTyping = (clicked) => {
    const el = document.activeElement, on = takesKeys(el);
    if (on) box = el;
    if (on ? clicked !== true : !typing) return;
    typing = on;
    clearInterval(check);
    if (on) check = setInterval(lookTyping, 1000);
    parent.postMessage({ hud: 1, type: "typing", on }, { targetOrigin: "*", includeUserActivation: true });
  };
  const leaveBox = () => { if (typing) { document.activeElement?.blur(); lookTyping(); } };
  for (const name of ["pointerdown", "click"]) addEventListener(name, (e) => { if (e.isTrusted) setTimeout(() => lookTyping(true)); }, true);
  addEventListener("focusout", () => setTimeout(lookTyping, 100));
  addEventListener("keydown", (e) => {
    const ends = e.key === "Escape" || e.key === "Enter" && e.target.tagName === "INPUT";
    if (ends && !e.isComposing && e.keyCode !== 229) setTimeout(() => { if (!e.defaultPrevented) leaveBox(); });   // 229: this Enter ends a composed word
  });

  addEventListener("message", (e) => {
    const m = e.data;
    if (e.source !== parent || !m || m.hud !== 1) return;
    if (m.type === "init") { init = m; theme(m.theme); ready.splice(0).forEach((f) => f(m)); }
    else if (m.type === "data" && subs[m.topic]) subs[m.topic](m.value);
    else if (m.type === "opts") { if (init) init.opts = m.opts; optsFns.forEach((f) => f(m.opts)); }
    else if (m.type === "error") errFns.forEach((f) => f(m));
    else if (m.type === "pause") setPaused(m.on);
    else if (m.type === "typing" && !m.on) leaveBox();
    else if (m.type === "typing") { box?.focus(); lookTyping(true); }   // another module took the focus, not the user
    else if (m.type === "fetched" && asked.has(m.n)) {
      const { done, failed } = asked.get(m.n), { ok, error, ...answer } = m.value || {};
      asked.delete(m.n);
      if (ok) done(answer); else failed(new Error(error || "request failed"));
    }
  });
  window.HUD = {
    ready(f) { if (init) f(init); else ready.push(f); },
    on(topic, f) { subs[topic] = f; send({ type: "sub", topic }); },
    off(topic) { delete subs[topic]; send({ type: "unsub", topic }); },
    onOpts(f) { optsFns.push(f); },
    onError(f) { errFns.push(f); },
    store(data) { send({ type: "store", data }); },
    fetch: (url) => new Promise((done, failed) => { asked.set(++asks, { done, failed }); send({ type: "fetch", n: asks, url: String(url) }); }),
    every(ms, fn) {
      const t = { ms, fn, id: paused ? null : setInterval(fn, ms) };
      timers.add(t);
      return () => { timers.delete(t); if (t.id !== null) { clearInterval(t.id); t.id = null; } };
    },
    esc: (v) => String(v ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c])),
  };
  send({ type: "ready" });
})();
