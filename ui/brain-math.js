// World-space shift of the orbit target so the point under the cursor stays put while zooming.
export function zoomShift({ dx, dy, dist, newDist, fov, yaw, pitch }) {
  const k = (1 - newDist / dist) * dist / fov;
  const X1 = dx * k, Y1 = dy * k;
  const cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);
  const y = cp * Y1, z1 = -sp * Y1;
  return [cy * X1 + sy * z1, y, -sy * X1 + cy * z1];
}

// Effective FOV and projection centre so the brain fits small frames and avoids the right-side legend.
export function fitCamera({ width, height, baseFov = 780, embed = false, legendWidth = 0, refSize = 840 }) {
  const w = Math.max(0, Number(width) || 0);
  const h = Math.max(0, Number(height) || 0);
  // Reserve the legend's width on the right when visible, clamping so narrow frames keep usable room.
  const reserved = Math.max(0, Math.min(w * 0.6, Number(legendWidth) || 0));
  const availW = Math.max(0, w - reserved);
  const cx = availW / 2;
  const cy = h / 2;
  if (!embed) return { fov: baseFov, cx, cy, availW };
  const span = Math.min(availW, h);
  const fov = Math.max(1, baseFov * Math.min(1, span / refSize));
  return { fov, cx, cy, availW };
}

// Minimum seconds between frames: 50 fps while active, 12 fps during the slow idle spin (or reduced motion).
export function frameGap({ busy = false, calm = false } = {}) {
  return busy && !calm ? 1 / 50 : 1 / 12;
}

// The server sends a project that did not change as { root, same: true }: put in what the page has of it.
// Null when the page has nothing for one, and must ask for everything.
export function mergeGraph(kept, g) {
  const have = new Map((kept?.projects ?? []).map((p) => [p.root, p]));
  if (g.projects.some((p) => p.same && !have.has(p.root))) return null;
  return { ...g, projects: g.projects.map((p) => (p.same ? { ...have.get(p.root), same: true } : p)) };
}
