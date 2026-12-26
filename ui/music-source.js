/* Which machine's player the dashboard shows. Pure: the caller fetches the /api/media answers. */
const open = (m) => !!(m && m.ok && m.open && m.title);
const playing = (m) => open(m) && !!m.playing;
const byName = (a, b) => String(a.machine).localeCompare(String(b.machine));

export function pickSource({ local, peers, pinned }) {
  const ps = (peers || []).filter(Boolean).slice().sort(byName);
  const openPeers = ps.filter(open);
  let state;
  const pin = pinned && (pinned === (local && local.machine) ? (open(local) ? local : null) : openPeers.find((p) => p.machine === pinned));
  if (pin) state = pin;
  else if (playing(local)) state = local;
  else state = ps.find(playing) || (open(local) ? local : null) || openPeers[0] || local;
  return { machine: state ? state.machine : local && local.machine, state, both: open(local) && openPeers.length > 0 };
}

export function nextPin({ pick, local, peers }) {
  if (!pick.both) return null;
  if (local && pick.machine !== local.machine) return local.machine;
  const p = (peers || []).filter(open).sort(byName)[0];
  return p ? p.machine : null;
}
