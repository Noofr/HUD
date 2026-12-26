// Command centre page logic (no DOM): saved-layout migration, which project a session belongs to,
// and the milestone timeline. Projects come from /api/projects, sessions from /api/history.

export const STAGES = ["planning", "designing", "development", "refining", "live"];
export const STAGE_SHORT = { planning: "PLAN", designing: "DESIGN", development: "DEV", refining: "REFINE", live: "LIVE" };

// Running now was folded into the Timeline module (id "todo"): a saved layout gives its space to it.
export function migrateLayout(L) {
  for (const col of L?.cols || []) {
    const i = col.mods.findIndex((m) => m[0] === "now");
    if (i < 0) continue;
    const [[, share]] = col.mods.splice(i, 1), todo = col.mods.find((m) => m[0] === "todo");
    if (todo) todo[1] += share;
    else col.mods.forEach((m) => (m[1] += share / col.mods.length));
  }
  return L;
}

const norm = (p) => String(p || "").replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();

// Local sessions match by path (a worktree inside the project counts); the other machine's paths differ, so by folder name.
export function matchProject(row, projects, localMachine) {
  const cwd = norm(row.cwd);
  if (row.machine === localMachine) return projects.find((p) => { const r = norm(p.root); return cwd === r || cwd.startsWith(r + "/"); }) || null;
  const segs = cwd.split("/");
  return projects.find((p) => segs.includes(p.name.toLowerCase())) || null;
}

export function latestByProject(rows, projects, localMachine) {
  const out = new Map();
  for (const row of rows) {
    const p = matchProject(row, projects, localMachine);
    if (p && (!out.has(p.name) || row.last_ts > out.get(p.name).last_ts)) out.set(p.name, row);
  }
  return out;
}

/** Whether the user has hidden this project: `ui.hidden` holds `p:<computer>|<project>`. The Brain leaves it out too (`hide` in graph.rs). */
export const isHidden = (hidden, name) => hidden.some((h) => h.startsWith("p:") && h.slice(h.indexOf("|") + 1) === name);

const addDays = (iso, n) => { const d = new Date(iso + "T00:00:00Z"); d.setUTCDate(d.getUTCDate() + n); return d.toISOString().slice(0, 10); };

/** The open, dated milestones: overdue, in this `range` ("week" or "month", from today on), and later. */
export function timelineGroups(projects, todayISO, range = "week") {
  const items = [];
  for (const p of projects) (p.status?.milestones || []).forEach((m, index) => { if (m.due && !m.done) items.push({ project: p.name, index, text: m.text, due: m.due }); });
  items.sort((a, b) => a.due.localeCompare(b.due) || a.project.localeCompare(b.project));
  const month = range === "month", end = addDays(todayISO, month ? 29 : 6);
  const groups = [["Overdue", (d) => d < todayISO], [month ? "This month" : "This week", (d) => d <= end], ["Later", () => true]];
  const out = groups.map(([label]) => ({ label, items: [] }));
  for (const it of items) out[groups.findIndex(([, test]) => test(it.due))].items.push(it);
  return out.filter((g) => g.items.length);
}

/** Changes a project's status file; true when that worked. `hud`: what a page module gets. */
export async function setStatus(hud, name, edit, active = () => true) {
  try {
    const r = await hud.act("/api/projects/status", { name, ...edit });
    if (!active()) return false;
    if (!r.ok) hud.toast(r.error || "Could not save");
    await hud.refresh("projects");
    return !!r.ok;
  } catch (e) { if (active()) hud.toast("The HUD did not respond"); return false; }
}
