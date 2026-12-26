/* The permission card's choices. AskUserQuestion gets its real answers as buttons (the core turns the picked
   option indices into Claude Code's `updatedInput`), ExitPlanMode gets plan approval, everything else Allow / Deny.
   Nothing here decides anything: the pages send a decision only from the user's own click. */
export const kindOf = (p) => !p ? "plain"
  : p.tool === "AskUserQuestion" && Array.isArray(p.questions) && p.questions.length ? "ask"
  : p.tool === "ExitPlanMode" ? "plan" : "plain";

export const labels = (kind) => kind === "plan" ? { allow: "Approve plan", deny: "Keep planning" } : { allow: "Allow", deny: "Deny" };

/* sel: one array of picked option indices per question. Returns a new selection. */
export function pick(sel, q, o, multi) {
  const next = sel.map((a) => a.slice());
  while (next.length <= q) next.push([]);
  if (!multi) next[q] = [o];
  else { const k = next[q].indexOf(o); if (k >= 0) next[q].splice(k, 1); else next[q].push(o); next[q].sort((a, b) => a - b); }
  return next;
}

export const ready = (questions, sel) => questions.length > 0
  && questions.every((q, i) => (sel[i] || []).length > 0 && (q.multiSelect || sel[i].length === 1));

export const answersBody = (questions, sel) => questions.map((_, i) => [...(sel[i] || [])].sort((a, b) => a - b));

export const NO_LONGER_WAITING = "That request is no longer waiting — answer in the terminal";

export const noLongerWaiting = (p) => !p || !p.agent || p.agent === "claude"
  ? NO_LONGER_WAITING
  : "That request is no longer waiting — answer in its own window";

/* truncated: more questions/options than the HUD shows (the core would refuse a partial answer), so only the
   question text and "Answer in terminal". note: a line under the questions, e.g. after a refused Send. */
export function questionsHtml(questions, sel, esc, { truncated = false, note = "" } = {}) {
  const qs = questions.map((q, i) => {
    const picked = sel[i] || [];
    const opts = truncated ? "" : (q.options || []).map((o, j) => `<button data-q="${i}" data-o="${j}" data-multi="${q.multiSelect ? 1 : 0}" class="pq-opt${picked.includes(j) ? " on" : ""}">${esc(o.label)}${o.description ? `<small>${esc(o.description)}</small>` : ""}</button>`).join("");
    return `<div class="pq"><div class="pq-q">${q.header ? `<span class="pq-h">${esc(q.header)}</span>` : ""}${esc(q.question)}${q.multiSelect ? ` <span class="pq-m">pick any</span>` : ""}</div><div class="pq-opts">${opts}</div></div>`;
  }).join("");
  const msg = note || (truncated ? "Too many choices to show here — answer it in the terminal" : "");
  const send = truncated ? "" : `<button class="pq-send" data-act="send"${ready(questions, sel) ? "" : " disabled"}>Send</button>`;
  return `<div class="pq-list">${qs}</div>${msg ? `<div class="pq-note">${esc(msg)}</div>` : ""}<div class="pq-act"><button class="pq-term" data-act="terminal">Answer in terminal</button>${send}</div>`;
}

/** Forgets what is kept (a set or a map, by request) for requests that are over. Those of a machine that is away may come back. */
export function pruneGone(kept, items, keyFn, peers) {
  if (!kept || !kept.size) return;
  const live = new Set((Array.isArray(items) ? items : []).map(keyFn));
  const away = (Array.isArray(peers) ? peers : []).filter((q) => !q.online).map((q) => keyFn({ machine: q.name, id: "" }));
  for (const k of kept.keys()) if (!live.has(k) && !away.some((m) => k.startsWith(m))) kept.delete(k);
}

/** The requests in the places they had (`was`: their keys, from top to bottom) and new ones below: the one being read stays where it is. */
export function inPlace(items, was, keyFn) {
  const place = (p) => { const i = was.indexOf(keyFn(p)); return i < 0 ? was.length : i; };
  return [...items].sort((a, b) => place(a) - place(b));
}

/* A request that comes up under the pointer must not take the click that was meant for the one before it, such as the
   second half of a double click. It can be answered once it has stood in its place for a moment. */
const STEADY_MS = 400;
export function createSteady({ now = () => performance.now() } = {}) {
  let places = new Map();   // key: its place in the list, and since when
  return {
    /** The requests as they are drawn now, from top to bottom. */
    shows(keys) { const t = now(); places = new Map(keys.map((k, i) => { const was = places.get(k); return [k, was?.i === i ? was : { i, since: t }]; })); },
    /** at: when the button went down, where a pointer pressed it. */
    ok(key, at = now()) { const p = places.get(key); return !!p && at - p.since >= STEADY_MS; },
  };
}
