// The setup window's logic, without the page: what each step shows, sends and takes back (ui/tests/setup.test.mjs).
import { TERMINALS } from "../launch-ui.js";

export const STEPS = [
  { id: "agents", title: "Agents" },
  { id: "plan_limits", title: "Plan limits" },
  { id: "folders", title: "Projects" },
  { id: "music", title: "Music" },
  { id: "terminal", title: "Terminal" },
  { id: "look", title: "Look" },
  { id: "login", title: "Start" },
  { id: "pairing", title: "Another computer" },
  { id: "done", title: "All set" },
];

export const PLAN_LIMITS_TEXT = "Asks Anthropic how much of Claude's plan is used. For this the HUD reads Claude Code's sign-in and sends it to Anthropic, and nowhere else. Without it the meters show an estimate from the logs on this computer.";

const PLAYERS = { auto: "Whatever plays", spotify: "Spotify", music: "Music", none: "None" };
const LOOKS = { through: { dash_opacity: 0.64, bg_opacity: 0.82 }, solid: { dash_opacity: 1, bg_opacity: 1 } };
const player = (id) => PLAYERS[id] || id;
const terminal = (id) => TERMINALS.find((t) => t.value === id)?.label || id;
export const count = (n, one) => `${n} ${n === 1 ? one : one + "s"}`;

/** What the user has set on the page, not saved yet. */
export function draftOf(data) {
  const { dash_opacity, bg_opacity, buddies } = data.look;
  const look = Object.keys(LOOKS).find((k) => LOOKS[k].dash_opacity === dash_opacity && LOOKS[k].bg_opacity === bg_opacity) || "own";
  return { plan_limits: data.plan_limits, folders: [...data.folders.chosen], player: data.music.player, terminal: data.terminal.chosen, look, own: { dash_opacity, bg_opacity }, buddies, login: data.login };
}

// Per step: the address, the body for a draft, and what is said once it is saved.
const SAVES = {
  plan_limits: ["save", (d) => ({ plan_limits: d.plan_limits }), (d) => `The meter is ${d.plan_limits ? "on" : "off"}.`],
  folders: ["save", (d) => ({ folders: d.folders }), (d) => (d.folders.length ? `Projects come from ${count(d.folders.length, "folder")}.` : "No projects folder is set.")],
  music: ["save", (d) => ({ player: d.player }), (d) => `Music: ${player(d.player)}.`],
  terminal: ["save", (d) => ({ terminal: d.terminal }), (d) => `Terminal: ${terminal(d.terminal)}.`],
  look: ["save", (d) => ({ look: { ...(LOOKS[d.look] || d.own), buddies: d.buddies } }), () => "The look is saved."],
  login: ["login", (d) => ({ on: d.login }), (d) => (d.login ? "The HUD starts when you sign in." : "The HUD no longer starts when you sign in.")],
};

export const toggleAgent = (agent) => ({
  what: "save",
  body: { agents: { [agent.id]: !agent.on } },
  undo: { agents: { [agent.id]: agent.on } },
  done: agent.on ? `${agent.name} is hidden.` : `${agent.name} is shown.`,
  undone: agent.on ? `${agent.name} is shown again.` : `${agent.name} is hidden again.`,
});

export function addHookFor(agent) {
  const done = `The hook is in for ${agent.name}. Restart open sessions so that they use it.` + (agent.hint ? ` ${agent.hint}` : "");
  // the other HUD's entry is only in the backup, so there is no undo to offer when taking over
  const undo = agent.hook?.state === "off" ? { agent: agent.id, on: false } : undefined;
  return { what: "hook", body: { agent: agent.id, on: true }, done, ...(undo ? { undo, undone: `The hook is out again for ${agent.name}.` } : {}) };
}

export const removeHookFor = (agent) => ({
  what: "hook",
  body: { agent: agent.id, on: false },
  undo: { agent: agent.id, on: true },
  done: `The hook is out for ${agent.name}.`,
  undone: `The hook is back in for ${agent.name}.`,
});

const foundAgents = (data) => (data.agents || []).filter((a) => a.found);

/** The step's main button: its label, and what it sends (`send`), or that it asks the HUD again (`again`). Neither: go on. */
export function primary(id, data, draft) {
  if (id === "done") {
    return data.restart && data.can_restart
      ? { label: "Finish and restart the HUD", send: { what: "restart", body: {} } }
      : { label: "Finish", send: { what: "window", body: { on: false } } };
  }
  if (id === "agents") {
    const active = foundAgents(data).filter((a) => a.on && a.hook);
    const next = active.find((a) => a.hook.state === "off" || a.hook.state === "other");
    if (next) return { label: next.hook.state === "off" ? `Add the hook for ${next.name}` : `Use this HUD for ${next.name}`, send: addHookFor(next) };
    if (active.some((a) => a.hook.state === "broken")) return { label: "Look again", again: true };
    return { label: "Next" };
  }
  if (!SAVES[id]) return { label: "Next" };
  const [what, body, done] = SAVES[id], before = draftOf(data), undo = body(before);
  if (JSON.stringify(body(draft)) === JSON.stringify(undo)) return { label: "Next" };
  return { label: "Save", send: { what, body: body(draft), undo, done: done(draft), undone: `As before. ${done(before)}` } };
}

export const pairing = {
  code: { what: "code", body: {} },
  add: (code) => ({ what: "pair", body: { code: code.trim() }, done: "Paired. Paste this computer's code into the other one too." }),
  // `others`: how many are paired now. The last one that goes is shut out at once; the key stays while others do.
  forget: (name, others) => ({
    what: "pair", body: { forget: name }, atOnce: others === 1,
    done: others === 1 ? `${name} is removed.` : `${name} is off the list, but it still knows the common key. To lock it out, remove all computers and pair the others again.`,
  }),
};

/** What is said once `send` is done. The projects folders, the player and pairing are read when the HUD starts. */
export function saidOf({ what, body, done, atOnce }, data) {
  const reads = what === "pair" || "folders" in body || "player" in body;
  return reads && !atOnce && data.restart && data.can_restart ? `${done} It counts once the HUD has started again.` : done;
}

/** What the button beside the step's field sends for what is typed there. The main button does the same. */
export function adding(id, data, draft, typed) {
  const f = typed.trim();
  if (!f) return null;
  if (id === "pairing") return pairing.add(f);
  if (id !== "folders") return null;
  return { what: "save", body: { folders: [...draft.folders.filter((o) => o !== f), f] }, undo: { folders: data.folders.chosen }, done: `${f} is added.`, undone: `${f} is out again.` };
}

/** The chosen folders that are there. */
const there = ({ chosen, missing }) => chosen.filter((f) => !missing.includes(f)).length;

/** Is it on? `null`: this copy cannot do it. A step that only asks for a choice has no answer. */
function isOn(id, data) {
  switch (id) {
    case "agents": {
      const found = foundAgents(data);
      if (!found.length) return false;
      if (!found.some((a) => a.hook)) return undefined;
      return found.some((a) => a.on && a.answers === "yes" && a.hook?.state === "on");
    }
    case "plan_limits": return data.plan_limits;
    case "folders": return there(data.folders) > 0;
    case "music": return data.music.player !== "none";
    case "login": return data.login;
    case "pairing": return data.pairing.on;
  }
}

export function status(id, data, { skipped, visited }) {
  if (id === "done") return "";
  const on = isOn(id, data);
  if (on === null) return "not here";
  if (id === "agents") {
    const found = foundAgents(data);
    if (!found.length) return "not found";
    if (!on && found.some((a) => a.on && (a.hook?.state === "other" || a.hook?.state === "broken"))) return "needs you";
  }
  if (on) return "on";
  if (skipped.has(id)) return "skipped";
  if (!visited.has(id)) return "to do";
  return on === undefined ? "done" : "off";
}

export function folderRows(data, draft) {
  const { found, chosen, missing } = data.folders, rows = found.map((f) => [f.path, count(f.projects, "project")]);
  for (const path of [...chosen, ...draft.folders]) if (!rows.some((r) => r[0] === path)) rows.push([path, missing.includes(path) ? "not there now" : ""]);
  return rows.map(([path, note]) => ({ path, note, on: draft.folders.includes(path) }));
}

const withNow = (ids, now) => (ids.includes(now) ? ids : [...ids, now]);
export const musicRows = (data) => withNow(data.music.choices, data.music.player).map((id) => [id, player(id)]);
export const terminalRows = (data) => withNow(["auto", ...data.terminal.found], data.terminal.chosen).map((id) => [id, terminal(id)]);
export const lookRows = (data) => [["through", "See-through"], ["solid", "Solid"], ...(draftOf(data).look === "own" ? [["own", "As it is"]] : [])];

function agentsSummary(data) {
  const found = foundAgents(data);
  if (!found.length) return "Not found";
  const answering = found.filter((a) => a.on && a.answers === "yes" && a.hook?.state === "on");
  if (answering.length) return `${answering.map((a) => a.name).join(", ")} ${answering.length === 1 ? "answers" : "answer"} here`;
  const active = found.filter((a) => a.on);
  if (!active.length) return "Off";
  if (active.some((a) => a.hook?.state === "broken")) return "Needs you";
  if (active.some((a) => a.hook?.state === "other")) return "Goes to another HUD";
  if (active.some((a) => a.hook)) return "Off";
  return "Shown";
}

/** One line per step for the last page. */
export function summary(data) {
  const text = {
    agents: agentsSummary(data),
    folders: there(data.folders) ? count(there(data.folders), "folder") : "None",
    music: player(data.music.player),
    terminal: terminal(data.terminal.chosen),
    look: `${lookRows(data).find((r) => r[0] === draftOf(data).look)[1]}, ${data.look.buddies ? "with" : "without"} the crew`,
    pairing: data.pairing.others.map((o) => o.name).join(", ") || "None",
  };
  return STEPS.slice(0, -1).map(({ id, title }) => {
    const on = isOn(id, data);
    return { id, title: id === "login" ? "Start at login" : title, on: !!on, text: on === null ? "Not available" : text[id] ?? (on ? "On" : "Off") };
  });
}
