// The setup window: draws the steps of steps.js and sends what the user clicks. Nothing is sent before a click.
import { STEPS, PLAN_LIMITS_TEXT, addHookFor, adding, count, draftOf, folderRows, lookRows, musicRows, pairing, primary, removeHookFor, saidOf, status, summary, terminalRows, toggleAgent } from "./steps.js";

const TOKEN = location.hash.slice(1), $ = (id) => document.getElementById(id);
const been = { skipped: new Set(), visited: new Set() };
const openFolds = new Set();
let data = null, draft = null, at = 0, busy = false;
let typed = "", code = "";          // a folder or a pairing code being typed in, and this computer's own code
let said = null;                    // { ok, text, undo?, again? }
const step = () => STEPS[at].id;

async function ask(what, body) {
  const headers = { "X-HUD-Token": TOKEN, "Content-Type": "application/json" };
  const r = await fetch("/api/setup" + (what ? "/" + what : ""), what ? { method: "POST", headers, body: JSON.stringify(body) } : { headers });
  if (!what && !r.ok) throw new Error("HTTP " + r.status);
  return r.json();
}
const look = async () => { data = await ask(); draft = draftOf(data); };

/** Runs one request at a time; `again` is offered when the HUD does not answer. */
async function run(work) {
  if (busy) return;
  busy = true;
  said = null;
  try { await work(); } catch (e) { said = { text: "The HUD does not answer.", again: () => run(work) }; }
  busy = false;
  draw();
}

const send = (sent, then) => run(async () => {
  const { what, body, undo, done, undone } = sent;
  const r = await ask(what, body);
  if (!r.ok) { said = { text: r.error || "That did not work." }; return; }
  if (then) then(r);
  been.skipped.delete(step());
  if (what === "window" || what === "restart") return;
  const now = done && { ok: true, text: done + (r.backup ? ` The file from before is ${r.backup}.` : ""), undo: undo && { what, body: undo, done: undone } };
  const counted = () => now && { ...now, text: saidOf({ ...sent, done: now.text }, data) };
  // it is done, whether or not the HUD can still be asked how things stand
  try { await look(); } catch { said = { ...now, ok: false, text: `${now?.text || "Done."} The HUD does not answer now.`, again: () => run(async () => { await look(); said = counted(); }) }; return; }
  said = counted();
});

function go(n) {
  if (busy) return;
  at = n;
  [typed, code, said] = ["", "", null];
  if (data) draft = draftOf(data);
  been.visited.add(step());
  draw();
  $("title").focus();
}

function main() {
  if (!data) return run(look);
  if (add()) return;
  const p = primary(step(), data, draft);
  if (p.again) return run(look);
  return p.send ? send(p.send) : go(at + 1);
}

// --- drawing

function el(tag, attrs, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (typeof v === "function") node.addEventListener(k, v);
    else if (k in node && typeof v === "boolean") node[k] = v;
    else if (v != null) node.setAttribute(k, v);
  }
  node.append(...children.filter((c) => c != null));
  return node;
}
const p = (text, cls = "lead") => el("p", { class: cls }, text);
const button = (id, text, click, cls = "btn") => el("button", { type: "button", id, class: cls, click }, text);
const choice = (type, id, text, on, change, note) => el("label", { class: "choice" },
  el("input", { type, id, name: type === "radio" ? step() : id, checked: on, change: (e) => { change(e.target.checked); draw(); } }), el("span", { class: "choice-text" }, text), note ? el("span", { class: "choice-meta" }, note) : null);
const radios = (rows, key) => el("div", { class: "choice-list", role: "radiogroup", "aria-labelledby": "title" }, ...rows.map(([v, text]) => choice("radio", `${key}-${v}`, text, draft[key] === v, () => { draft[key] = v; })));
const field = (label, hint, act, enter) => el("div", { class: "add-row" },
  el("input", { type: "text", id: "typed", class: "text-in mono", "aria-label": label, placeholder: hint, value: typed, spellcheck: "false", autocomplete: "off", input: (e) => { typed = e.target.value; }, keydown: (e) => { if (e.key === "Enter") { e.preventDefault(); enter(); } } }),
  button("add", act, enter));

/** Sends what is typed into the step's field; false when there is nothing to send. */
function add() {
  const s = adding(step(), data, draft, typed), sent = typed;
  // the code that is shown goes too: this computer may have taken another key
  if (s) send(s, () => { code = ""; if (typed === sent) typed = ""; });   // not what was typed meanwhile
  return !!s;
}

function agentHook(a) {
  const h = a.hook;
  if (!h) return [p("Hook setup is not available in this copy.", "note")];
  const path = p(h.file, "path-line mono");
  if (h.state === "broken") return [p("Settings cannot be changed. The HUD leaves the file as it is.", "note"), p(h.detail, "field-err"), path];
  if (h.state === "on") return [
    a.on ? p("Requests come to this HUD.", "note") : null,
    el("div", { class: "agent-act" }, button("hook-" + a.id, "Remove the hook", () => send(removeHookFor(a)))),
    path,
  ];
  if (!a.on) return [];
  return [
    ...(h.state === "other" ? [p("Asks another HUD now:", "note"), p(h.detail, "path-line mono")] : []),
    el("div", { class: "agent-act" },
      button("hook-" + a.id, h.state === "other" ? "Use this HUD instead" : "Add the hook", () => send(addHookFor(a))),
      a.hint ? el("span", { class: "note agent-hint" }, a.hint) : null),
    path,
    el("details", {
      class: "fold",
      open: openFolds.has(a.id),
      toggle: (e) => { if (e.target.open) openFolds.add(a.id); else openFolds.delete(a.id); },
    },
    el("summary", null, "Lines that are added"),
    el("div", { class: "fold-body" },
      el("pre", { class: "code-box mono", tabindex: "0", "aria-label": `Lines that are added for ${a.name}` }, h.lines),
      p("A copy of the file is kept next to it.", "note"))),
  ];
}

function agentRow(a) {
  const meta = a.sessions ? count(a.sessions, "session") : "No sessions yet";
  const swId = "show-" + a.id;
  const body = a.answers === "yes" ? agentHook(a)
    : a.answers === "waits" ? [p("The HUD tells you when it waits. Answer in its own window.", "note")]
      : [p("It does not say when it asks. Answer in its own window.", "note")];
  return el("div", { class: "card agent-row" + (a.on ? "" : " is-off") },
    el("div", { class: "agent-head" },
      el("div", { class: "agent-id" }, el("strong", { class: "agent-name" }, a.name), el("span", { class: "agent-meta" }, meta)),
      el("label", { class: "switch-wrap", for: swId },
        el("span", { class: "switch-lbl" }, "Show"),
        el("button", { type: "button", id: swId, class: "switch" + (a.on ? " on" : ""), role: "switch", "aria-label": `Show ${a.name}`, "aria-checked": String(a.on), click: () => send(toggleAgent(a)) }))),
    el("div", { class: "agent-body" }, ...body),
    a.id === "claude" ? p("The HUD sees only Claude Code that keeps its folder at ~/.claude of this account, not one inside WSL or with another CLAUDE_CONFIG_DIR.", "note") : null);
}

const BODY = {
  agents() {
    const all = data.agents || [], found = all.filter((a) => a.found), missing = all.filter((a) => !a.found);
    if (!found.length) {
      return [p("No coding agents were found on this computer. The HUD stays empty until one is installed and used.")];
    }
    return [
      p("Nothing is approved without a click. Without an answer, an agent asks in its own window as before. Open sessions need a restart to use a new hook."),
      el("div", { class: "agent-list" }, ...found.map(agentRow)),
      missing.length ? p(`Not found here: ${missing.map((a) => a.name).join(", ")}.`, "note") : null,
    ];
  },
  plan_limits: () => [p(PLAN_LIMITS_TEXT), el("div", { class: "choice-list" }, choice("checkbox", "limits", "Show how much of my plan is used", draft.plan_limits, (on) => { draft.plan_limits = on; }))],
  folders: () => [
    p("In which folders are your projects? Each folder inside them is one project."),
    el("div", { class: "choice-list" }, ...folderRows(data, draft).map((r) => choice("checkbox", "folder-" + r.path, r.path, r.on, (on) => { draft.folders = on ? [...draft.folders, r.path] : draft.folders.filter((f) => f !== r.path); }, r.note))),
    field("Another folder", "Another folder, with its whole path", "Add", add),
    p("The first 40 projects are shown.", "note"),
    data.folders.status ? p(`Stages and next steps are kept in ${data.folders.status}`, "note path-line") : null,
  ],
  music: () => [p(data.music.system_covers ? "Shows what plays now, with the cover that Windows gives." : "Shows what plays now. Covers are loaded from Spotify."), data.music.choices.includes("music") ? p("macOS asks you once to allow it.", "note") : null, radios(musicRows(data), "player")],
  terminal: () => [p("Which terminal opens when you continue a session?"), radios(terminalRows(data), "terminal")],
  look() {
    const bar = () => el("i"), tile = () => el("div", { class: "preview-tile" }, bar(), bar()), clear = draft.look === "solid" ? "solid" : "translucent";
    return [
      p("How should the HUD look on your desktop?"),
      el("div", { class: "preview-wrap", "aria-hidden": "true" }, el("div", { class: "preview-win " + clear }, el("div", { class: "preview-bar" }), el("div", { class: "preview-cols" }, tile(), tile()), el("div", { class: "preview-crew" + (draft.buddies ? "" : " off") }, el("span"), el("span")))),
      radios(lookRows(data), "look"),
      el("div", { class: "choice-list" }, choice("checkbox", "crew", "Show the crew, one small figure per session", draft.buddies, (on) => { draft.buddies = on; })),
    ];
  },
  login: () => (data.login === null ? [p("Not available in this copy.")] : [p("The HUD can be there as soon as you sign in to this computer."), el("div", { class: "choice-list" }, choice("checkbox", "login", "Start when I sign in", draft.login, (on) => { draft.login = on; })), p("The system's own list can switch it off as well: Login Items on the Mac, Startup apps on Windows.", "note")]),
  pairing() {
    const { address, others, name } = data.pairing, inside = el("div", { class: "fold-body" });
    if (others.length) inside.append(el("div", { class: "card" }, ...others.map((o) => el("div", { class: "peer-row" }, el("span", null, `${o.name} (${o.host})`), button("forget-" + o.name, "Remove", () => send(pairing.forget(o.name, others.length)), "btn quiet")))));
    if (!address) inside.append(p("Both computers need Tailscale for this."));
    else inside.append(
      p(`1. Copy the code of this computer, ${name}, and paste it into the setup of the other one.`, "note"),
      code ? el("input", { type: "text", id: "code", class: "text-in mono", readonly: "", value: code, "aria-label": "Code of this computer", focus: (e) => e.target.select() }) : el("div", null, button("show", "Show the code", () => send(pairing.code, (r) => { code = r.code; }))),
      p("Treat it like a password: who has it can answer your agents' requests for you.", "note"),
      p("2. Paste the code of the other computer here.", "note"),
      field("Code of the other computer", "claude-hud|…", "Pair", add),
    );
    return [p("Two computers can show each other's sessions and answer each other's requests."), el("details", { class: "fold", open: folded === false || others.length > 0, toggle: (e) => { folded = !e.target.open; } }, el("summary", { id: "fold" }, "Do you use agents on another computer too?"), inside)];
  },
  done: () => [
    data.agents?.some((a) => a.found && a.on && a.hook?.state === "on") ? p("Open sessions need a restart to use the hook.") : null,
    el("ul", { class: "summary-list" }, ...summary(data).map((l) => el("li", { class: "summary-item" }, el("button", { type: "button", id: "sum-" + l.id, class: "summary-link", click: () => go(STEPS.findIndex((s) => s.id === l.id)) }, el("span", null, l.title), el("span", { class: "summary-val" + (l.on ? " on" : "") }, l.text))))),
    p("You find all of this again under Setup… when you edit the dashboard.", "note"),
  ],
};
let folded = true;

function draw() {
  // everything is drawn anew, so what had the focus gets it back
  const had = document.activeElement?.id, sel = had === "typed" ? $("typed").selectionStart : null, top = $("stepBody").scrollTop;
  $("stepList").replaceChildren(...STEPS.map((s, i) => {
    const state = data ? status(s.id, data, been) : "";
    return el("li", null, el("button", { type: "button", id: "step-" + s.id, class: "step-btn", "aria-current": i === at ? "step" : null, click: () => go(i) }, el("span", { class: "step-title" }, s.title), el("span", { class: "step-state" + (state === "needs you" ? " needs" : "") }, state)));
  }));
  const title = el("h2", { id: "title", tabindex: "-1" }, STEPS[at].title);
  $("stepBody").replaceChildren(title, ...(data ? BODY[step()]() : [p(busy ? "One moment…" : "The settings could not be read.")]).filter(Boolean));
  $("stepFeedback").replaceChildren(...(said ? [el("span", { class: said.ok ? "fb-ok" : "fb-err" }, said.text), said.undo ? button("undo", "Undo", () => send(said.undo), "btn quiet") : null, said.again ? button("again", "Try again", said.again) : null].filter(Boolean) : []));
  const next = data ? primary(step(), data, draft) : { label: "Try again" };
  $("stepFoot").replaceChildren(...[
    at ? button("back", "Back", () => go(at - 1), "btn quiet") : null, el("div", { class: "sp" }),
    (next.send || next.again) && step() !== "done" ? button("skip", "Skip", () => { been.skipped.add(step()); go(at + 1); }, "btn quiet") : null,
    button("main", next.label, main, "btn go"),
  ].filter(Boolean));
  $("stepBody").scrollTop = top;
  if (had) ($(had) || $("main")).focus({ preventScroll: true });
  if (sel !== null && $("typed")) $("typed").setSelectionRange(sel, sel);
}

// What the user did elsewhere (installed Claude Code, started Tailscale) is seen when they come back. Not while there
// is something of theirs on the page: a change that is not saved, typed text or a message.
addEventListener("focus", async () => {
  if (!data) return run(look);
  const theirs = () => busy || said || typed || JSON.stringify(draft) !== JSON.stringify(draftOf(data));
  if (theirs()) return;
  let now;
  try { now = await ask(); } catch { return; }
  // drawn anew only when something changed, so that nothing moves for nothing
  if (theirs() || JSON.stringify(now) === JSON.stringify(data)) return;
  [data, draft] = [now, draftOf(now)];
  draw();
});

// Enter in a field that has no button of its own
addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.defaultPrevented && e.target.type?.match(/radio|checkbox/)) { e.preventDefault(); main(); } });
been.visited.add(step());
draw();
run(look);
