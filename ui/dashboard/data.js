// What the page shows arrives over one line to the HUD (ui/live.js), and only when it changed. What is on screen decides
// what the line carries; the hub hands it to the modules.
import { joinLive } from "../live.js";
import { createAnswers } from "./answers.js";
import { createHub } from "./hub.js";

export function createData(page, token) {
  let state = null, asking = false;
  const answers = createAnswers({ send: (path, body) => page.api(path, body, AbortSignal.timeout(15000)), changed: () => { if (state) show(); } });
  const hub = createHub({ log: page.hudLog, changed: () => { if (!asking) { asking = true; queueMicrotask(() => { asking = false; want(); }); } } });
  const line = joinLive(token, { value: heard, down() { state = null; hub.lost(); page.topbar.lost(); } });
  const forModule = (name, form) => page.topics.get(name).path + "?for=" + form;

  function want() {
    line.want(page.paused ? [] : [...new Set(["state", ...hub.topics(), ...page.tiles.topics().map((t) => forModule(t.topic, t.form))])]);
  }
  function show() {
    const st = { ...state, permissions: answers.open(state.permissions) };
    page.topbar.show(st);
    page.crew.sync(st);
    hub.hear("state", st);
  }
  function heard(topic, v) {
    if (topic.startsWith("media")) return hub.hear(topic, v);   // no answer is news too: that player is gone
    if (!v) return;   // no answer this time: what is shown stays
    if (topic !== "state") return hub.hear(topic, v);
    state = v;
    page.backdrop.onWallpaper(v.wallpaper_luma);
    page.settingsWatch.seen(v.settings_rev);
    show();
  }

  return {
    hub,
    want,
    /** The next value of a topic, or the last one when the line has it. */
    latest: (topic) => { want(); return line.latest(topic); },
    forModule,
    /** Asks for a topic now, after a change of our own. */
    refresh: async (topic) => { const v = await page.read("/api/" + topic); if (v) heard(topic, v); },
    answer: answers.answer,
  };
}
