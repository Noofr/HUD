// Live: the sessions running on every machine, and every request waiting for an answer. A request is answered here and
// only by the user's own click; nothing in this file decides anything by itself.
import { esc, setRows } from "../../dashboard/dom.js";
import { nameOf, several } from "../../agents.js";
import * as PERM from "../../perm-answers.js";
import * as CARD from "../../perm-card.js";

const ASK = { Bash: "Run a command", PowerShell: "Run a command", Edit: "Change a file", Write: "Write a file", NotebookEdit: "Change a notebook", WebFetch: "Open a web page", WebSearch: "Search the web",
  AskUserQuestion: "Answer a question", ExitPlanMode: "Approve a plan" };
const PING_MS = 2400;
const keyOf = (p) => `${p.machine}:${p.id}`;
const sessKey = (machine, agent, id) => `${machine}\0${agent || "claude"}\0${id}`;
const folderOf = (p) => (typeof p.cwd === "string" ? p.cwd : "").replace(/[\\/]+$/, "").split(/[\\/]/).pop();
const drafts = new Map();   // what was picked or typed and not sent yet, by request: it outlives the card, and the tile too
const draftOf = (p) => { const k = keyOf(p); if (!drafts.has(k)) drafts.set(k, { picks: [], open: false, text: "" }); return drafts.get(k); };
const isPlain = (p) => PERM.kindOf(p) === "plain" && !CARD.hasCard(p);

export function mount(el, hud) {
  el.innerHTML = `<h2>Live <span class="n"></span><span class="lsum"></span></h2>
    <div class="t"></div><div class="c mono"></div><div class="pqs"></div><div class="pcard"></div>
    <div class="btns"><button class="btn go" data-need="allow">Allow</button><button class="btn" data-need="deny">Deny</button></div>
    <div class="body lv"></div>`;
  const [count, sum, title, detail, questions, card, list] = [".n", ".lsum", ".t", ".c", ".pqs", ".pcard", ".lv"].map((s) => el.querySelector(s));
  const flag = (cls, on) => hud.tile.classList.toggle(cls, on);
  let state = null, asked = null, shownKey = "", busy = false, places = [], pingT = 0, pressed = 0, width = 0, again = 0, gone = false;   // asked: the request in the card; places: the requests' keys, from top to bottom

  const steady = PERM.createSteady();
  const ping = () => { flag("ping", true); clearTimeout(pingT); pingT = setTimeout(() => flag("ping", false), PING_MS); };
  const drawQuestions = () => { questions.innerHTML = PERM.questionsHtml(asked.questions, draftOf(asked).picks, esc, { truncated: !!asked.truncated }); };
  function contentHeight() {   // what the whole request needs, scrolled parts included
    return 44 + [...el.children].reduce((sum, x) => {
      const cs = getComputedStyle(x); if (cs.display === "none") return sum;
      const h = x === questions ? [...x.children].reduce((a, c) => a + c.scrollHeight, 0) : x === detail || x === card ? x.scrollHeight : x.offsetHeight;
      return sum + h + parseFloat(cs.marginTop) + parseFloat(cs.marginBottom);
    }, 0);
  }

  function edge() {   // Deny and Allow stay in sight: how much of the request lies below them
    const buttons = card.querySelector(".pc-btns"), text = buttons?.previousElementSibling;
    card.style.setProperty("--under", `${text ? Math.max(0, text.offsetTop + text.offsetHeight - buttons.offsetTop) : 0}px`);
  }

  function show() {
    if (!state) return;
    const live = state.sessions.filter((x) => x.phase !== "idle"), perms = PERM.inPlace(state.permissions, places, keyOf);
    places = perms.map(keyOf);
    PERM.pruneGone(drafts, perms, keyOf, state.peers);
    steady.shows(places);
    showList(perms, live);
    showRequest(perms, live.length);
  }

  function showList(perms, live) {
    const multiAgent = several(state);
    const reqs = perms.slice(1).map((p) => `<div class="row req"><span class="wait"></span><div class="m"><div>${esc((p.card && p.card.title) || ASK[p.tool] || "Use " + p.tool)}${folderOf(p) ? " in " + esc(folderOf(p)) : ""}</div><small>${multiAgent ? esc(nameOf(p)) + " · " : ""}${esc(p.machine)}</small></div>`
      + `<button class="btn" data-pick="${esc(keyOf(p))}">${CARD.hasCard(p) ? "Review" : "Answer"}</button></div>`);
    const asking = new Set(perms.map((p) => sessKey(p.machine, p.agent, p.session_id)));
    const runs = live.map((x) => {
      const isAsking = asking.has(sessKey(x.machine, x.agent, x.id));
      const cur = x.tasks.find((t) => t.status === "in_progress"), n = x.tasks.length, step = cur ? x.tasks.indexOf(cur) + 1 : 0, wait = x.phase === "waiting" || isAsking;
      const bits = [multiAgent ? nameOf(x) : "", x.project, isAsking ? "needs your answer" : x.phase === "waiting" ? "waiting for you" : step ? `step ${step} of ${n}` : "working", x.agents.length ? `${x.agents.length} helper${x.agents.length > 1 ? "s" : ""}` : ""].filter(Boolean);
      return `<div class="row"><span class="${wait ? "wait" : "spin"}"></span><div class="m"><div>${esc(cur ? cur.active || cur.content : x.title)}</div><small>${esc(bits.join(" · "))}</small></div><span class="where">${esc(x.machine)}</span></div>`;
    });
    setRows(list, reqs.join("") + runs.join(""));
    const waiting = perms.length + live.filter((x) => x.phase === "waiting" && !asking.has(sessKey(x.machine, x.agent, x.id))).length;
    sum.textContent = live.length || waiting ? `${live.length} running${waiting ? ` · ${waiting} waiting for you` : ""}` : "";
  }

  function showRequest(perms, running) {
    const p = asked = perms[0] || null;
    flag("idle", !p);
    count.textContent = perms.length > 1 ? perms.length : "";
    if (!p) { shownKey = ""; return hud.fit({ open: running > 0 }); }
    const kind = PERM.kindOf(p), rich = kind !== "ask" && CARD.hasCard(p), names = PERM.labels(kind), folder = folderOf(p), multiAgent = several(state);
    title.innerHTML = rich
      ? `${multiAgent ? `${esc(nameOf(p))} · ` : ""}${folder ? esc(folder) + " " : ""}<span class="where">${folder ? "· " : ""}${esc(p.machine)} · ${esc(p.tool)}</span>`
      : `${esc(ASK[p.tool] || "Use " + p.tool)}${folder ? " in " + esc(folder) : ""}${multiAgent ? " · " + esc(nameOf(p)) : ""} <span class="where">· ${esc(p.machine)}</span>`;
    detail.textContent = p.detail || ""; detail.classList.toggle("plan", kind === "plan");
    flag("ask", kind === "ask"); flag("rich", rich);
    for (const b of el.querySelectorAll("[data-need]")) b.textContent = names[b.dataset.need];
    const fresh = keyOf(p) !== shownKey, wasOpen = !hud.tile.classList.contains("clear");
    if (fresh) {   // redrawn only for a new request, so picks and a typed reason are never wiped
      for (const b of el.querySelectorAll("button")) b.blur?.();
      shownKey = keyOf(p);
      questions.innerHTML = card.innerHTML = "";
      if (kind === "ask") drawQuestions();
      else if (rich) card.innerHTML = CARD.cardHtml(p.card, esc, { reasonOpen: draftOf(p).open, reason: draftOf(p).text, agentName: nameOf(p) });
    }
    hud.fit({ open: true, fresh, px: kind === "plain" && !rich ? null : contentHeight, opened: () => { if (asked) ping(); } });
    edge();
    if (fresh && wasOpen) ping();   // open already, for the running sessions: still flag a new request
  }

  /** `p`: the request the user clicked on; `what`: "decide", or "cancel" to hand it back to the terminal. */
  async function answer(p, body, what = "decide") {
    if (busy) return;
    busy = true;
    const controls = card.querySelectorAll("button, textarea"); controls.forEach((x) => (x.disabled = true));
    try {
      if (!(await hud.answer(p, body, what))) hud.toast(isPlain(p) ? "That request is no longer waiting" : PERM.noLongerWaiting(p));
    } catch (e) { hud.toast("Could not send the answer", "The HUD did not respond."); }
    if (gone) return;
    controls.forEach((x) => (x.disabled = false));   // also after a yes: the card may hold another request than the one answered
    busy = false;
    show();
  }

  el.addEventListener("pointerdown", () => { pressed = performance.now(); });
  el.addEventListener("click", (e) => {
    const b = e.target.closest("button"); if (!b || busy) return;
    const send = (p, body, what) => { if (steady.ok(keyOf(p), e.detail ? pressed : undefined)) answer(p, body, what); };   // no detail: the keyboard
    const { pick, need, act, o, q, multi, id } = b.dataset;
    if (pick) { places.unshift(pick); return show(); }
    if (!asked) return;
    if (need) return send(asked, { decision: need });
    const draft = draftOf(asked);
    if (questions.contains(b)) {
      if (o !== undefined) { draft.picks = PERM.pick(draft.picks, +q, +o, multi === "1"); const top = questions.firstChild?.scrollTop; drawQuestions(); questions.firstChild.scrollTop = top; }
      else if (act === "send" && !asked.truncated && PERM.ready(asked.questions, draft.picks)) send(asked, { decision: "allow", answers: PERM.answersBody(asked.questions, draft.picks) });
      else if (act === "terminal") send(asked, {}, "cancel");
      return;
    }
    if (!card.contains(b) || !act) return;
    if (act === "toggle-reason") {
      const box = card.querySelector(".pc-reason-box");
      draft.open = box.hidden; box.hidden = !draft.open;
      if (!box.hidden) box.querySelector(".pc-reason-in").focus();
      edge();
      return hud.fit({ open: true, fresh: true, px: contentHeight });
    }
    const body = CARD.decideBody(act, { id, reason: draft.open ? card.querySelector(".pc-reason-in").value : undefined });
    if (body) send(asked, body);
  });
  card.addEventListener("input", (e) => {
    const box = e.target.closest(".pc-reason-in"); if (!box) return;
    if (box.value.length > CARD.MAX_REASON) box.value = box.value.slice(0, CARD.MAX_REASON);
    if (asked) draftOf(asked).text = box.value;
    card.querySelector(".pc-reason-cnt").textContent = `${box.value.length}/${CARD.MAX_REASON}`;
  });
  card.addEventListener("scroll", edge, { passive: true });
  hud.on("state", (s) => { state = s; if (!busy) show(); });

  // a narrower tile breaks lines: the request may need more height than it got
  const sized = new ResizeObserver(([{ contentRect: r }]) => {
    if (!r.width || r.width === width) return;
    if (width) { clearTimeout(again); again = setTimeout(() => { if (!busy) show(); }, 300); }
    width = r.width;
  });
  sized.observe(el);
  const fits = new ResizeObserver(edge); fits.observe(card);

  return { unmount() { gone = true; sized.disconnect(); fits.disconnect(); clearTimeout(pingT); clearTimeout(again); hud.fit(null); } };
}
