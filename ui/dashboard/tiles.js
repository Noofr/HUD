// The tiles: one box for each module of the layout, with the module inside. The HUD's own modules run in the page
// (page-modules.js); add-ons run in sandboxed frames that only talk through ui/module-bridge.js.
import { createBridge } from "../module-bridge.js";
import { defaultOpts } from "../module-registry.js";
import { esc } from "./dom.js";
import { createPageModules } from "./page-modules.js";

const FRAME_PAGE = /^(?!.*\.\.)\/modules\/(?:custom\/)?[a-z0-9_-]+\/[A-Za-z0-9_-][A-Za-z0-9._-]*\.html$/;   // only the HUD's own sandboxed module pages, never another address

export function newTile(classes) {
  const tile = document.createElement("div"), glow = document.createElement("canvas");
  tile.className = "glass-container mod " + classes.join(" ");
  tile.style.borderRadius = "18px";
  glow.className = "glow"; glow.width = glow.height = 2;
  tile.append(glow);
  document.getElementById("mods").append(tile);
  return tile;
}

function modBar(id, name, hasOpts) {
  const bar = document.createElement("div"), n = esc(name);
  bar.className = "mod-bar";
  bar.innerHTML = `<button class="mod-drag" type="button" data-drag-mod="${esc(id)}" title="Drag to move"><span>⋮⋮ ${n}</span></button>`
    + (hasOpts ? `<button class="mod-act" type="button" data-opt-mod="${esc(id)}" title="Module options" aria-label="Options for ${n}">⚙</button>` : "")
    + `<button class="mod-act" type="button" data-rm-mod="${esc(id)}" title="Remove module" aria-label="Remove ${n}">×</button>`;
  return bar;
}

function readTheme() {
  const cs = getComputedStyle(document.documentElement), of = (name, or) => cs.getPropertyValue(name).trim() || or;
  return {
    accent: of("--accent", "#E07F5F"), t1: of("--t1", "#F3F1ED"), t2: of("--t2", "rgba(243,241,237,.90)"), t3: of("--t3", "rgba(243,241,237,.85)"), line: of("--line", "rgba(255,255,255,.075)"),
    font: getComputedStyle(document.body).fontFamily, mono: '"Cascadia Mono", Consolas, ui-monospace, monospace',
  };
}

export function createTiles(page) {
  const placed = new Map();   // id -> { type, manifest, entry, tile, inner, frame, optsSig, dataSig }
  const styles = new Map();
  const optsOf = (r) => ({ ...defaultOpts(r.manifest), ...(r.entry.opts || {}) });
  const dataSig = (r) => JSON.stringify(r.entry.data || {});

  const bridge = createBridge({
    topics: page.topics,
    closed: page.closed,
    // a feed belongs to one module and its address can change, so it is asked for on its own
    fetchTopic: (topic, id, form) => (topic === "feed" ? page.api(`/api/feed?for=${form}&id=${encodeURIComponent(id)}`) : page.data.latest(page.data.forModule(topic, form))),
    fetchUrl: (addon, tile, url) => page.api("/api/addons/fetch", { addon, tile, url }),
    async saveData(id, data) {
      const r = placed.get(id), frame = r?.frame;
      try {
        await page.store.saveData(id, data);
        if (frame && r.frame === frame) r.dataSig = JSON.stringify(data);
      } catch (e) {
        if (!frame || r.frame !== frame) page.toast("Could not save the removed tile's data.");
        throw e;
      }
    },
    theme: readTheme,
  });
  addEventListener("message", (e) => {
    for (const [id, r] of placed) if (r.frame && r.frame.contentWindow === e.source) return bridge.onMessage(id, e.data);
  });

  const modules = createPageModules({
    hub: page.data.hub,
    base: {
      act: page.api, blob: page.blob, toast: page.toast, log: page.hudLog, calm: page.calm, refresh: page.data.refresh,
      save: page.saveSettings, answer: page.data.answer, glow: page.backdrop.glow, fit: (ask) => (ask ? page.room.fit(ask) : page.room.release()),
    },
    addStyle(href, again) {
      if (!styles.has(href)) styles.set(href, new Promise((done, fail) => {
        const l = document.createElement("link"); l.rel = "stylesheet"; l.href = href + again;
        l.onload = done;
        l.onerror = () => { styles.delete(href); l.remove(); fail(new Error("Could not load " + href)); };
        document.head.append(l);
      }));
      return styles.get(href);
    },
    failed(id, e) {
      page.hudLog(`module ${id} could not start: ${e}`);
      if (placed.has(id)) stopped(id);
    },
  });

  function stopped(id) {
    const { inner, manifest } = placed.get(id);
    inner.innerHTML = `<h2>${esc(manifest.name || manifest.id)}</h2><div class="mod-stopped"><div>Module stopped</div><button class="btn" type="button">Reload</button></div>`;
    inner.querySelector("button").addEventListener("click", () => start(id));
  }

  function start(id) {
    const r = placed.get(id), { manifest, inner, tile } = r;
    r.optsSig = JSON.stringify(optsOf(r));
    inner.textContent = "";
    if (manifest.kind === "page") return modules.attach({ id, manifest, opts: optsOf(r), el: inner, tile });
    r.dataSig = dataSig(r);
    inner.innerHTML = `<h2>${esc(manifest.name || manifest.id)}</h2>`;
    if (!FRAME_PAGE.test(manifest.url || "")) return;
    const frame = r.frame = document.createElement("iframe");
    frame.setAttribute("sandbox", "allow-scripts");
    frame.setAttribute("referrerpolicy", "no-referrer");
    frame.title = manifest.name || manifest.id;
    frame.src = manifest.url;
    let loads = 0;
    frame.addEventListener("load", () => { if (++loads === 2) { end(id); stopped(id); } });   // it went to another page by itself
    bridge.attach({ id, manifest, opts: optsOf(r), data: r.entry.data || {}, post: (msg) => frame.contentWindow?.postMessage(msg, "*") });
    inner.append(frame);
  }

  function end(id) {
    const r = placed.get(id);
    if (r.manifest?.kind === "page") return modules.detach(id);
    if (!r.frame) return;
    r.frame.remove();
    r.frame = null;
    bridge.detach(id);
  }

  function place(id, entry) {
    const manifest = page.registry.get(entry.type), name = manifest?.name || entry.type;
    // a frame's own class is prefixed: a bare type name (clock, usage) would pick up the page's own styles
    const tile = newTile(!manifest ? ["frame"] : manifest.kind === "page" ? [entry.type] : ["frame", "m-" + entry.type]), inner = document.createElement("div");
    tile.dataset.modId = id;
    inner.className = "in";
    tile.append(modBar(id, name, !!manifest?.options?.length), inner);
    page.el[id] = tile;
    placed.set(id, { type: entry.type, manifest, entry, tile, inner });
    if (manifest) return start(id);
    inner.innerHTML = `<h2>${esc(name)}</h2><div class="mod-stopped"><div>Not installed here</div><small>Its place and settings are kept.</small></div>`;
  }

  function takeAway(id) {
    end(id);
    placed.get(id).tile.remove();
    placed.delete(id);
    delete page.el[id];
  }

  /** The options in the layout go to the module, when they changed. */
  function setOpts(id) {
    const r = placed.get(id), opts = optsOf(r), sig = JSON.stringify(opts);
    if (sig === r.optsSig) return;
    r.optsSig = sig;
    if (r.manifest.kind === "page") modules.setOpts(id, opts); else bridge.setOpts(id, opts);
  }

  /** Makes the tiles those of the layout. What stays is not touched. */
  function sync() {
    const wanted = new Map(page.L.cols.flatMap((c) => c.mods).map((m) => [m.id, m]));
    for (const [id, r] of [...placed]) if (wanted.get(id)?.type !== r.type || page.registry.get(r.type) !== r.manifest) takeAway(id);
    for (const [id, entry] of wanted) {
      const r = placed.get(id);
      if (!r) { place(id, entry); continue; }
      r.entry = entry;
      if (!r.manifest) continue;
      if (r.manifest.kind !== "page" && dataSig(r) !== r.dataSig) { end(id); start(id); } else setOpts(id);   // a frame gets its data once, at its start
    }
    for (const r of placed.values()) r.tile.querySelector("[data-rm-mod]").disabled = wanted.size <= 1;
    page.crew.repair();
    page.data.want();
  }

  return {
    sync,
    setOpts,
    flushData: (id) => bridge.flush(id),
    async flushAllData() { return (await Promise.all([...placed.keys()].map((id) => bridge.flush(id)))).every(Boolean); },
    /** What the frames want to hear from the line. */
    topics: () => bridge.topics().filter((t) => t.topic !== "feed"),
    tick: () => bridge.tick(),
    pause(on) { bridge.setPaused(on); modules.pause(on); },
  };
}
