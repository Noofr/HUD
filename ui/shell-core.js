// Pure logic of the one-window shell (no DOM). Tested with `node --test ui/tests/`.
const PASS = { get_settings: null, widget_rect: null, quit: null };

export function createShell({ invoke, frames, viewport = () => ({ w: globalThis.innerWidth, h: globalThis.innerHeight }), setTimeout: setTimeoutFn = globalThis.setTimeout, raf = (fn) => (globalThis.requestAnimationFrame ? globalThis.requestAnimationFrame(fn) : globalThis.setTimeout(fn, 16)) }) {
  let gen = 0, last = null, covered = false;
  let framesLoaded = false, gotState = false, readySent = false, settingsApplied = false;
  let widgetIn = false, retryPending = false, openGen = 0;
  let drag = null, dragId = null, dragSeq = 0;   // drag: the widget frame's rect at the first move of drag `dragId`
  const requestWidget = () => invoke("request_view", { to: "widget" }).catch(() => {});
  // the dashboard page reports "flying" while a morph runs; never treat that as folded
  const pageFolded = () => !!frames.dash.mode && frames.dash.mode() === "widget";
  const fadeWidget = (on) => { widgetIn = on; frames.widget.fade(on); };
  const maybeReady = () => {
    if (readySent || !framesLoaded || !gotState || !settingsApplied) return;
    readySent = true;
    invoke("ready");
  };
  return {
    async call(name, args = [], from) {
      switch (name) {
        case "get_settings": {
          if (from === "dash" || settingsApplied) return invoke(name);
          try { return await invoke(name); }
          finally { raf(() => { settingsApplied = true; maybeReady(); }); }
        }
        case "drag_widget": {
          // the widget page's header drag: dx/dy are totals since pointer-down, in CSS px
          const [phase, dx, dy, id] = args;
          if (from !== "widget" || last !== "widget" || (phase !== "move" && phase !== "end")) return false;
          if (!Number.isFinite(dx) || !Number.isFinite(dy) || !Number.isFinite(id)) return false;
          if (id !== dragId) drag = null;   // a drag whose end was lost: this one starts from where the frame is now
          if (!drag) {
            if (phase === "end") return false;
            drag = frames.widget.pos();
            dragId = id;
          }
          const page = viewport();
          const clamp = (v, max) => Math.min(Math.max(0, v), Math.max(0, max));
          const x = clamp(drag.x + dx, page.w - drag.w), y = clamp(drag.y + dy, page.h - drag.h);
          frames.widget.place(x, y);
          const save = phase === "end";
          const drag0 = drag;
          if (save) drag = null;
          const mine = ++dragSeq;
          const o = drag0 || {};
          const r = await invoke("move_widget", save ? { x, y, save: true } : { x, y, sx: o.x, sy: o.y });
          if (mine !== dragSeq) return true;   // overtaken by a later move: stale
          if (r && typeof r === "object") { if (Number.isFinite(r.x) && Number.isFinite(r.y)) frames.widget.place(r.x, r.y); }
          else { drag = null; if (frames.widget.resync) frames.widget.resync(); }   // the view changed mid-drag: Rust's rect is the truth
          return true;
        }
        case "widget_rect": case "quit":
          return invoke(name);
        case "typing":
          return invoke(name, { on: typeof args[0] === "boolean" ? args[0] : null });
        case "save_settings":
          return invoke("save_settings", { changes: args[0] });
        case "open_dashboard":
          return invoke("request_view", { to: "dashboard" });
        case "show_widget":
          frames.widget.show();
          if (!widgetIn) fadeWidget(true);
          // the page folded by itself: Rust must follow
          if (last === "dashboard" || last === "opening") requestWidget();
          return true;
        case "dashboard_folded":
          // a reduced-motion fold skips show_widget: the page folded by itself, so Rust must follow first
          if (last === "dashboard" || last === "opening") {
            frames.widget.show();
            if (!widgetIn) fadeWidget(true);
            await requestWidget();
          }
          return invoke("view_done");
        default:
          throw new Error("unknown host call: " + name);
      }
    },
    onView(state) {
      const mine = ++gen;
      last = state;
      if (state !== "widget") drag = null;
      if (state === "opening") {
        frames.dash.show();
        frames.dash.morph("dash");
        fadeWidget(false);
        setTimeoutFn(() => { if (gen === mine && last === "opening") invoke("view_done"); }, 800);
        retryPending = true;
        const myOpen = ++openGen;
        setTimeoutFn(() => {
          if (myOpen !== openGen) return;   // a later opening owns the retry window
          retryPending = false;
          if ((last === "opening" || last === "dashboard") && pageFolded()) frames.dash.morph("dash");
        }, 900);
      } else if (state === "folding") {
        frames.dash.morph("widget");
      } else if (state === "widget") {
        frames.widget.show();
        if (!widgetIn) fadeWidget(true);
        frames.dash.hide();
      } else if (state === "dashboard") {
        frames.dash.show();
        fadeWidget(false);
        frames.widget.hide();
        // the page is folded but Rust thinks it is open: follow the page
        if (!retryPending && pageFolded()) requestWidget();
      }
    },
    setCovered(on) {
      covered = !!on;
      frames.widget.cover?.(covered);
      frames.dash.cover?.(covered);
    },
    // a reloaded widget page never sends the "end" of a drag it started
    onWidgetLoaded() {
      drag = null;
      if (last && !widgetIn) fadeWidget(false);   // it loaded behind the dashboard: said before the page could hear it
      if (covered) frames.widget.cover?.(true);
    },
    onDashLoaded() { if (covered) frames.dash.cover?.(true); },
    onFramesLoaded() { framesLoaded = true; maybeReady(); },
    onFirstState() { gotState = true; maybeReady(); },
  };
}
