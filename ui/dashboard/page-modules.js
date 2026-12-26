// Starts and stops the HUD's own modules (kind "page"): a script each, which gets the empty box of its tile and a `hud`.
// The contract is in docs/modules.md. Add-ons never come here; they are frames.
const own = (m) => m?.kind === "page" && m.source === "builtin" && /^\/modules\/(?!custom\/)[a-z0-9_-]+\/[A-Za-z0-9_-][A-Za-z0-9._-]*\.js$/.test(m.url || "");

// base: what every module gets as it is (act, toast, refresh, save). failed(id, error): the tile has to say so.
export function createPageModules({ hub, base, load = (url) => import(url), addStyle, failed }) {
  const running = new Map();
  let paused = false, tries = 0;
  const end = (r) => { for (const off of r.offs.splice(0)) off(); };

  async function attach({ id, manifest, opts, el, tile }) {
    detach(id);
    const r = { offs: [], module: null, gone: false };
    const keep = (off) => { if (r.gone) off(); else r.offs.push(off); return off; };
    r.hud = { ...base, id, tile, opts, get paused() { return paused; }, on: (topic, fn) => keep(hub.on(topic, fn)), onLost: (fn) => keep(hub.onLost(fn)) };
    running.set(id, r);
    try {
      if (!own(manifest)) throw new Error("not a module of the HUD");
      const again = tries ? `?again=${tries}` : "";
      const [script] = await Promise.all([load(manifest.url + again), manifest.style ? addStyle(manifest.style, again) : null]);
      if (r.gone) return;
      r.module = script.mount(el, r.hud) || {};
      if (paused) r.module.pause?.(true);
    } catch (e) {
      tries++;   // a browser can remember a failed load, so the next try asks under another address
      if (r.gone) return;
      r.gone = true;
      end(r);
      running.delete(id);
      failed(id, e);
    }
  }

  function detach(id) {
    const r = running.get(id);
    if (!r) return;
    r.gone = true;
    running.delete(id);
    end(r);
    try { r.module?.unmount?.(); } catch (e) { base.log?.(`module ${id} did not stop cleanly: ${e}`); }
  }

  return {
    attach,
    detach,
    setOpts(id, opts) { const r = running.get(id); if (r) { r.hud.opts = opts; r.module?.opts?.(opts); } },
    pause(on) { paused = on; for (const r of running.values()) r.module?.pause?.(on); },
  };
}
