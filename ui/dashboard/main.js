// Starts the dashboard: reads the layout, makes the parts of the page, places the tiles, then opens the line. `page` is
// what the parts share; each part is a file here, and none of them asks another for anything before all of them exist.
import { createSettingsWatch } from "../settings-watch.js";
import { createBackdrop } from "./backdrop.js";
import { createCrew } from "./crew.js";
import { createData } from "./data.js";
import { createEditor } from "./editor.js";
import { TOKEN, api, blob, closed, py, read } from "./host.js";
import { SETTINGS } from "./hub.js";
import { createLogo } from "./logo.js";
import { createPlace } from "./place.js";
import { createRoom } from "./room.js";
import { createStore } from "./store.js";
import { createTiles } from "./tiles.js";
import { dropToastAction, hideToast, toast } from "./toast.js";
import { createTopbar } from "./topbar.js";
import { createView } from "./view.js";
import { watchTyping } from "../typing.js";
watchTyping();

const PAD = 22, GAP = 22, OLD_LAYOUT = "hud-dash-layout-v3";
const page = {
  PAD, GAP, MIN_W: 190, MIN_H: 64,
  el: {}, L: null, geo: null, registry: new Map(), topics: new Map(),   // el: the tiles by id; L: the layout; geo: where it stands
  mode: "dash", flying: false, paused: false, editing: false, get drag() { return page.editor?.drag ?? null; },
  layoutSync: true, waitingTiles: [], undoSnap: null, saveTimer: null,
  calm: matchMedia("(prefers-reduced-motion: reduce)").matches,   // less motion: nothing moves on its own
  api, blob, read, py, closed, toast, hideToast, dropToastAction, hudLog,
  saveSettings(patch) { page.settingsWatch.editing(); try { py()?.save_settings(patch); } catch (e) {} },
  async readSettings() { try { useSettings(await py().get_settings()); } catch (e) {} },
  redraw() { page.tiles.sync(); page.layout(); if (page.editing) page.editor.renderDrawer(); },
};

function useSettings(s) {
  page.data.hub.hear(SETTINGS, s);
  if (s.buddies !== undefined) page.crew.setEnabled(!!s.buddies, true);
  if (typeof s.dash_opacity === "number") page.backdrop.setDash(s.dash_opacity);
  if (typeof s.background === "string") page.backdrop.setBgStyle(s.background, true);
}

page.settingsWatch = createSettingsWatch({
  read: async () => { let s = null; try { s = await py()?.get_settings(); } catch (e) {} return { s, lay: await read("/api/layout") }; },
  apply({ s, lay }) {
    if (!lay) return false;
    if (page.editing || page.drag) return false;
    if (page.store.take(lay) === false) return false;
    if (s) useSettings(s);
  },
});
page.room = createRoom({ page, tile: () => page.el.need });
page.store = createStore(page, {
  old: () => { try { return JSON.parse(localStorage.getItem(OLD_LAYOUT)); } catch (e) { return null; } },
  height: (head) => Math.max(120, innerHeight - PAD * 2 - head - GAP),
});
let earlyMode = null;
window.hudMode = () => page.view ? page.mode : earlyMode || page.mode;
window.hudMorph = async (to) => {
  if (page.view) return page.view.morph(to);
  if (earlyMode === to) return;
  earlyMode = to;
  if (to === "widget") try { await py()?.dashboard_folded(); } catch (e) { hudLog("early fold failed: " + e); }
};
if (window.hudEarlyFold) window.hudMorph("widget");
const stillWaiting = () => toast("The HUD is taking a while to answer. Still trying.", "", {
  ms: 0, ...(py() ? { action: "Back to widget", onAction: () => { stillWaiting(); window.hudMorph("widget"); } } : {}),
});
await page.store.load(stillWaiting);

page.topbar = createTopbar(page);
page.layout = createPlace(page);
[page.backdrop, page.logo] = await Promise.all([createBackdrop(page), createLogo(page)]);
page.data = createData(page, TOKEN);
page.tiles = createTiles(page);
page.editor = createEditor(page);
page.crew = createCrew(page);
page.view = createView(page);
if (earlyMode === "widget") await page.view.morph("widget", true);

page.redraw();
addEventListener("resize", page.layout);
if (!page.calm && page.mode === "dash") Object.values(page.el).forEach((m, i) => m.animate([{ opacity: 0, transform: "translateY(12px)" }, { opacity: 1, transform: "none" }], { duration: 520, delay: i * 55, easing: "cubic-bezier(.3,.7,.1,1)", fill: "backwards" }));   // the tiles rise in one after another
setInterval(() => {
  if (page.paused) return;
  if (page.editing || page.drag) page.settingsWatch.editing();
  page.data.want();
  page.tiles.tick();
}, 1000);

// for the app and its windows (ui/shell.html)
window.hudCovered = page.view.cover;
window.hudFlying = () => page.flying;
document.getElementById("toWidget").addEventListener("click", () => window.hudMorph("widget"));

// The HUD opens this page in a hidden window. Unless it was left open last time, start folded and paused.
await new Promise((done) => { if (py()) return done(); addEventListener("pywebviewready", done, { once: true }); setTimeout(done, 4000); });
page.readSettings();
try { if (!earlyMode && py() && (await py().get_settings()).view !== "dashboard") await page.view.morph("widget", true); } catch (e) {}
window.hudBooted = true;   // tools/frozen waits for it
