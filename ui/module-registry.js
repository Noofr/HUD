// The modules this HUD has, from the server's list (GET /api/modules). No DOM.
const ID_RE = /^[a-z0-9_-]{1,40}$/;

/** id -> manifest; the first one with an id counts. A page module (part of the dashboard) can be there only once. */
export function registryOf(list) {
  const map = new Map();
  for (const m of Array.isArray(list) ? list : []) {
    if (!m || typeof m !== "object" || typeof m.id !== "string" || !ID_RE.test(m.id) || map.has(m.id)) continue;
    const page = m.kind === "page" && m.source === "builtin";
    map.set(m.id, page ? { ...m, multiple: false } : { ...m, kind: "frame" });
  }
  return map;
}

export function defaultOpts(manifest) {
  const out = {};
  for (const o of manifest?.options || []) {
    if (o && typeof o.key === "string" && o.default !== undefined) out[o.key] = o.default;
  }
  return out;
}
