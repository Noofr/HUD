// Projects: every project folder with its status file, newest activity first.
import * as LAUNCH from "/launch-ui.js";
import { nameOf } from "../../agents.js";
import { isHidden, latestByProject, setStatus, STAGES, STAGE_SHORT } from "/projects.js";
import { esc, ago, setRows, todayISO, fmtDue } from "/dashboard/dom.js";

export function mount(el, hud) {
  el.innerHTML = `<h2>Projects <span class="n"></span></h2><div class="last"></div><div class="body list"></div>`;
  const countEl = el.querySelector(".n"), lastEl = el.querySelector(".last"), listEl = el.querySelector(".list");
  let shown = [], HIST = [], HIDDEN = [], PROJ = [], HERE = "", paused = false;
  const where = (m) => (m && m === HERE ? "This machine" : m || "");
  const hideKey = (r) => "p:" + r.at + "|" + r.name;
  const stageSel = (r, i) => `<select class="stage${r.st && r.st.stage ? "" : " none"}" data-stage="${i}" title="Project stage">${r.st && r.st.stage ? "" : '<option value="" selected>set stage</option>'}${STAGES.map((g) => `<option value="${g}"${r.st && r.st.stage === g ? " selected" : ""}>${STAGE_SHORT[g]}</option>`).join("")}</select>`;
  const nextOf = (r) => (r.st ? r.st.next || "" : "");

  function showRecent() {
    if (el.contains(document.activeElement) && document.activeElement.matches("input, select")) return;   // redraw after the edit ends, not under the user's typing
    const now = Date.now() / 1000, today = todayISO(), latest = latestByProject(HIST, PROJ, HERE);
    const rows = PROJ.map((p) => {
      const h = latest.get(p.name), st = p.status, open = st ? st.milestones.filter((m) => !m.done && m.due).sort((a, b) => a.due.localeCompare(b.due)) : [];
      return { name: p.name, root: p.root, st, h, at: h ? h.machine : HERE, live: !!(h && h.live), last: h ? h.last_ts : 0, due: open[0] ? open[0].due : null, upcoming: st ? st.milestones.filter((m) => !m.done).slice(0, 3) : [] };
    });
    shown = rows.filter((r) => r.live || !isHidden(HIDDEN, r.name)).sort((a, b) => b.live - a.live || b.last - a.last || a.name.localeCompare(b.name));
    const meter = (r) => (r.st && r.st.total ? `<div class="steps pm"><i style="width:${(r.st.done / r.st.total) * 100}%"></i></div>` : "");
    const sub = (r) => [r.h ? ago(r.h.last_ts, now) : "", r.h ? where(r.h.machine) : ""].filter(Boolean).join(" · ");
    const due = (r) => (r.due ? `<span class="due${r.due < today ? " late" : ""}">${fmtDue(r.due)}</span>` : "");
    const nx = (r, i) => `<span class="nx" data-next="${i}" title="Click to edit the next step">${nextOf(r) ? "next: " + esc(nextOf(r)) : r.st ? "set the next step" : "No status yet"}</span>`;
    const f = shown[0];
    lastEl.style.display = f ? "" : "none";
    setRows(lastEl, f ? `<div class="k"><span>${f.live ? '<i class="live-dot"></i>Running now' : f.h ? "Last worked on" : "Project"}</span><span>${f.h ? esc(where(f.at)) + (f.live ? "" : " · " + ago(f.last, now)) : ""}</span></div>
      <div class="p pr"><span>${esc(f.name)}</span>${stageSel(f, 0)}</div><div class="d">${nx(f, 0)}</div><div class="steps"><i style="width:${f.st && f.st.total ? (f.st.done / f.st.total) * 100 : 0}%"></i></div>
      ${f.upcoming.length ? `<div class="ms">${f.upcoming.map((m) => `<div><span class="box"></span><span class="mt" title="${esc(m.text)}">${esc(m.text)}</span>${m.due ? ` <span class="due${m.due < today ? " late" : ""}">${fmtDue(m.due)}</span>` : ""}</div>`).join("")}</div>` : ""}
      <div class="a"><button class="btn go" data-go="0">${esc(LAUNCH.resumeButtonLabel(f, HERE))}</button>${LAUNCH.showOpenFolder(f, HERE) ? '<button class="btn quiet" data-folder="0">Open folder</button>' : ""}${f.live ? "" : '<button class="btn quiet" data-hide="0" title="Hide here and in the Brain">Hide</button>'}</div>` : "");
    setRows(listEl, (f ? shown.slice(1).map((r, k) => { const i = k + 1; return `<div class="item proj" data-i="${i}" data-name="${esc(r.name)}"><div class="m"><b>${r.live ? '<i class="live-dot"></i>' : ""}${esc(r.name)} ${stageSel(r, i)}</b>${nx(r, i)}<span>${esc(sub(r))}</span></div>
      <div class="r"><div class="w">${r.st && r.st.total ? `${r.st.done}/${r.st.total}` : ""}</div><div>${due(r)}</div>${meter(r)}</div><button class="goto" data-go="${i}">${esc(LAUNCH.resumeButtonLabel(r, HERE, { arrow: true }))}</button>${r.live ? "" : `<button class="x" data-hide="${i}" title="Hide here and in the Brain">×</button>`}</div>`; }).join("") : `<div class="empty">No project folders found</div>`)
      + (HIDDEN.length ? `<button class="unhide" data-unhide="1">Show hidden (${HIDDEN.length})</button>` : ""));
    countEl.textContent = shown.length || "";
  }

  function saveHidden() { hud.save({ hidden: HIDDEN }); showRecent(); }

  el.addEventListener("change", (e) => {
    const i = e.target.dataset.stage;
    if (i !== undefined && shown[+i] && e.target.value) { e.target.blur(); setStatus(hud, shown[+i].name, { stage: e.target.value }); }
  });
  el.addEventListener("focusout", (e) => { if (e.target.matches("select")) setTimeout(showRecent, 0); });
  el.addEventListener("click", async (e) => {
    if (e.target.closest("select, input")) return;
    if (e.target.dataset.unhide) { HIDDEN = []; return saveHidden(); }
    if (e.target.dataset.hide !== undefined) { const r = shown[+e.target.dataset.hide]; if (r && !isHidden(HIDDEN, r.name)) HIDDEN.push(hideKey(r)); return saveHidden(); }
    const ed = e.target.closest("[data-next]");
    if (ed) {   // edit the next step in place: Enter saves, Esc or leaving cancels
      const r = shown[+ed.dataset.next]; if (!r) return;
      const inp = document.createElement("input"); inp.className = "nxe"; inp.value = nextOf(r); inp.placeholder = "Next step"; ed.replaceWith(inp); inp.focus();
      let done = false;
      const end = (save) => { if (done) return; done = true; const v = inp.value.trim(); inp.blur(); if (save && v !== nextOf(r)) setStatus(hud, r.name, { next: v }); else { listEl._sig = lastEl._sig = null; showRecent(); } };
      inp.addEventListener("keydown", (k) => { if (k.key === "Enter") end(true); else if (k.key === "Escape") end(false); });
      inp.addEventListener("blur", () => end(false));
      return;
    }
    const hit = e.target.closest("[data-go], [data-folder], .item[data-i]"); if (!hit) return;
    const r = shown[+(hit.dataset.go ?? hit.dataset.folder ?? hit.dataset.i)]; if (!r) return;
    try {
      if (hit.dataset.folder !== undefined || !r.h) { const a = await hud.act("/api/open", { path: r.root }); return hud.toast(a.ok ? `Opened the ${r.name} folder` : "That folder is no longer there"); }
      if (r.live) return hud.toast(`${r.name} is already running`, `Its ${nameOf(r.h)} window is open on ${where(r.at)}.`);
      const a = await hud.act("/api/resume", LAUNCH.resumeRequestBody(r, HERE));
      const msg = LAUNCH.resumeToast(a, { name: r.name, machine: r.at, remote: LAUNCH.isRemoteSession(r, HERE) });
      let copied = !msg.copy;
      if (msg.copy) { try { await navigator.clipboard.writeText(msg.copy); copied = true; } catch (_) {} }
      hud.toast(msg.title, LAUNCH.copiedDetail(msg, copied));
    } catch (err) { hud.toast("The HUD did not respond"); }
  });

  let flashTimer = 0;
  const onProject = (e) => {
    const t = [...listEl.querySelectorAll(".item")].find((x) => x.dataset.name === e.detail) || lastEl;
    t.scrollIntoView({ block: "nearest", behavior: "smooth" });
    t.classList.add("flash");
    clearTimeout(flashTimer);
    flashTimer = setTimeout(() => t.classList.remove("flash"), 1500);
  };
  addEventListener("hud:project", onProject);

  hud.on("projects", (v) => { PROJ = v?.projects || []; showRecent(); });
  hud.on("history", (v) => { HIST = v?.sessions || []; showRecent(); });
  hud.on("state", (v) => { if (v?.machine !== undefined && v.machine !== HERE) { HERE = v.machine || ""; showRecent(); } });
  hud.on("settings", (s) => { if (Array.isArray(s?.hidden)) { HIDDEN = s.hidden; showRecent(); } });

  const timer = setInterval(() => { if (!paused) showRecent(); }, 15000);
  return {
    pause(on) { paused = on; if (!on) showRecent(); },
    unmount() { clearInterval(timer); clearTimeout(flashTimer); removeEventListener("hud:project", onProject); },
  };
}
