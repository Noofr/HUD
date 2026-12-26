/* Helpers for multi-agent state: agent names, whether more than one agent is active, and plan usage meters. */

export const nameOf = (row) => (row && row.agent_name) || "Claude";

const agentId = (row) => (row && row.agent) || "claude";

export function several(state) {
  if (!state) return false;
  const seen = new Set();
  for (const list of [state.sessions, state.permissions, state.plans]) {
    if (!Array.isArray(list)) continue;
    for (const row of list) {
      if (!row) continue;
      seen.add(agentId(row));
      if (seen.size > 1) return true;
    }
  }
  return false;
}

export function windowLabel(minutes) {
  if (minutes === 300) return "5 hours";
  if (minutes === 10080) return "this week";
  if (minutes >= 2880 && minutes % 1440 === 0) return `${minutes / 1440} days`;
  if (minutes >= 60 && minutes % 60 === 0) return `${minutes / 60} ${minutes === 60 ? "hour" : "hours"}`;
  return `${minutes} min`;
}

function claudeMeters(st) {
  const byM = st.usage_by_machine || (st.usage && st.machine ? { [st.machine]: st.usage } : {});
  const out = [];
  for (const [key, label] of [["five_hour", "5 hours"], ["week", "this week"]]) {
    const budget = (st.budgets || {})[key] || 0;
    const real = (st.limits || {})[key] || null;
    let parts = Object.entries(byM).map(([name, u]) => [name, budget ? ((u && u[key] && u[key].weighted) || 0) / budget * 100 : 0]);
    const est = parts.reduce((a, p) => a + p[1], 0);
    // Anthropic's real figure when known, shared out between machines by their local token counts
    if (real) parts = est > 0 ? parts.map(([n, p]) => [n, (p / est) * real.pct]) : st.machine ? [[st.machine, real.pct]] : [];
    out.push({
      key,
      who: "Claude",
      label,
      pct: real ? real.pct : est,
      resets_at: real ? real.resets_at || null : null,
      real: !!real,
      parts,
    });
  }
  return out;
}

function claudeUsedWeek(st) {
  const byM = st.usage_by_machine || (st.usage ? { local: st.usage } : {});
  return Object.values(byM).some((u) => ((u && u.week && u.week.weighted) || 0) > 0);
}

export function meters(state) {
  if (!state) return [];
  const otherPlans = (Array.isArray(state.plans) ? state.plans : [])
    .filter((p) => p && agentId(p) !== "claude");
  const hasLimits = !!(state.limits && (state.limits.five_hour || state.limits.week));
  const hideClaude = !hasLimits && !claudeUsedWeek(state) && otherPlans.length > 0;

  const list = hideClaude ? [] : claudeMeters(state);
  for (const p of otherPlans) {
    const agent = agentId(p);
    const agentName = p.name || p.agent || "Agent";
    const who = p.of ? `${agentName} · ${p.of}` : agentName;
    const windows = [...(Array.isArray(p.windows) ? p.windows : [])]
      .sort((a, b) => (a.minutes || 0) - (b.minutes || 0));
    for (const w of windows) {
      list.push({
        key: `${agent}:${p.of ? p.of + ":" : ""}${w.minutes}`,
        who,
        label: windowLabel(w.minutes),
        pct: w.pct ?? 0,
        resets_at: w.resets_at ?? null,
        real: true,
        parts: [],
      });
    }
  }
  return list;
}
