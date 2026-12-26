// Timeline: every open milestone with a date, across the projects. A click ticks it off, with Undo for 5 s.
import { esc, setRows, todayISO, fmtDue } from "/dashboard/dom.js";
import { timelineGroups, setStatus } from "/projects.js";

const UNDO_MS = 5000;

export function mount(el, hud) {
  el.innerHTML = `<h2>Timeline <span class="n"></span></h2><div class="body"></div>`;
  const count = el.querySelector(".n"), list = el.querySelector(".body");
  const ticked = new Map(), timers = new Set();   // ticked: "project|index" -> { item, t }
  let projects = [], gone = false;
  const active = () => !gone;
  const groups = () => timelineGroups(projects, todayISO(), hud.opts.range);

  function show() {
    if (gone || hud.paused) return;
    const all = groups(), now = Date.now();
    for (const [k, v] of ticked) if (now - v.t > UNDO_MS) ticked.delete(k);
    const row = (it, done) => `<div class="row tl${done ? " tick" : ""}" data-tl="${esc(it.project)}|${it.index}"><span class="box"></span><div class="m"><div>${esc(it.text)}</div><small><a data-proj="${esc(it.project)}">${esc(it.project)}</a> · ${fmtDue(it.due)}</small></div>${done ? '<button class="undo" data-undo="1">Undo</button>' : ""}</div>`;
    const html = all.map((g) => `<div class="tlh${g.label === "Overdue" ? " late" : ""}">${g.label}</div>` + g.items.filter((it) => !ticked.has(it.project + "|" + it.index)).map((it) => row(it, false)).join("")).join("")
      + [...ticked.values()].map((v) => row(v.item, true)).join("");
    setRows(list, html || `<div class="empty">No dated milestones. Add - [ ] YYYY-MM-DD … to status/&lt;project&gt;.md in your projects folder</div>`);
    count.textContent = all.reduce((a, g) => a + g.items.length, 0) || "";
  }

  el.addEventListener("click", async (e) => {
    if (gone || hud.paused) return;
    const link = e.target.closest("[data-proj]");
    if (link) return dispatchEvent(new CustomEvent("hud:project", { detail: link.dataset.proj }));
    const r = e.target.closest("[data-tl]"); if (!r) return;
    const key = r.dataset.tl, cut = key.lastIndexOf("|"), project = key.slice(0, cut), index = +key.slice(cut + 1);
    if (e.target.dataset.undo) {
      const v = ticked.get(key); if (!v) return;
      ticked.delete(key);
      await setStatus(hud, project, { toggle: { index, text: v.item.text, done: true } }, active);
      return;
    }
    if (ticked.has(key)) return;
    const item = groups().flatMap((g) => g.items).find((x) => x.project === project && x.index === index); if (!item) return;
    ticked.set(key, { item, t: Date.now() }); show();
    const saved = await setStatus(hud, project, { toggle: { index, text: item.text, done: false } }, active);
    if (gone) return;
    if (!saved) { ticked.delete(key); show(); }
    const t = setTimeout(() => { timers.delete(t); show(); }, UNDO_MS + 100); timers.add(t);
  });
  hud.on("projects", (v) => { projects = v.projects || []; show(); });
  const day = setInterval(show, 60000);   // "Overdue" and "This week" move on at midnight

  return { opts: show, pause(on) { if (!on) show(); }, unmount() { gone = true; clearInterval(day); for (const t of timers) clearTimeout(t); } };
}
