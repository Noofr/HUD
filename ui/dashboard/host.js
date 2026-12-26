// Talks to the HUD's own server, where everything on this page comes from, and to the app around the page.
export const TOKEN = globalThis.location?.hash.slice(1) || "";
const ask = (path, more) => fetch(path, { cache: "no-store", headers: { "X-HUD-Token": TOKEN, "Content-Type": "application/json" }, ...more });

/** One call; `GET` without a body. */
export const api = async (path, body, signal) => (await ask(path, { signal, method: body ? "POST" : "GET", body: body ? JSON.stringify(body) : undefined })).json();
/** An answer, or `null` when there is none. */
export const read = async (path) => { try { const r = await ask(path, { signal: AbortSignal.timeout(10000) }); return r.ok ? await r.json() : null; } catch (e) { return null; } };
export const blob = async (path) => { try { const r = await ask(path); return r.ok ? await r.blob() : null; } catch (e) { return null; } };
/** Whether the app around this page closed the ways out of an add-on's frame that page rules do not cover. */
export const closed = (() => { try { return globalThis.parent?.hudClosed === true; } catch (e) { return false; } })();
/** The app, once it is there: settings and windows. */
export const py = () => window.pywebview?.api;
