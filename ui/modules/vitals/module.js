// System and usage: processor, memory, graphics temperature, and agent usage meters.
import { meters } from "../../agents.js";

const resetIn = (iso) => {
  const s = (Date.parse(iso) - Date.now()) / 1000;
  return !(s > 0) ? "" : "resets in " + (s < 3600 ? `${Math.ceil(s / 60)}m` : s < 86400 ? `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m` : `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`);
};

function scoreMeter(m) {
  const tier = m.real && m.pct > 0 ? 3 : m.pct > 0 ? 2 : m.real ? 1 : 0;
  return tier * 1000 + Math.min(999, m.pct || 0);
}

/** Which meters a tile has room for, beside processor, memory and graphics, in how many columns, and whether two rows fit
 *  only without their last line. */
export function arrange(list, width, height, gpuShown) {
  const sys = gpuShown && width > 560 ? 3 : 2, narrow = width <= 300;   // a narrow tile has no last line
  const wide = list.some((m) => m.who !== list[0].who) ? 128 : 104;     // the window stands beside the number
  const most = Math.max(2, Math.floor((width - 8) / wide));
  const rows = Math.min(2, Math.max(1, Math.floor(height / (narrow ? 60 : 66))));
  const cap = width ? Math.max(1, most * rows - sys) : list.length;
  const best = new Set(list.map((m, i) => [scoreMeter(m), i]).sort((a, b) => b[0] - a[0] || a[1] - b[1]).slice(0, cap).map(([, i]) => i));
  const shown = list.length <= 2 ? list : list.filter((_, i) => best.has(i));
  const all = sys + shown.length, cols = all <= most ? all : Math.max(2, Math.ceil(all / rows));
  return { shown, cols, short: !narrow && all > cols && height < 164 };
}

const SYSTEM = 3;   // processor, memory and graphics come first

export function mount(el, hud) {
  el.innerHTML = `
    <div class="stat"><div class="l">Processor</div><div class="v num"><span class="cpu-v">0</span><small>%</small></div><div class="meter"><i class="cpu-b"></i></div><div class="s num t-c">–</div></div>
    <div class="stat"><div class="l">Memory</div><div class="v num"><span class="ram-v">0</span><small>%</small></div><div class="meter"><i class="ram-b"></i></div><div class="s num ram-g">–</div></div>
    <div class="stat x gpu-tile" style="display:none"><div class="l">Graphics</div><div class="v num"><span class="t-g">0</span><small>°C</small></div><div class="meter"><i class="gpu-b"></i></div><div class="s">temperature</div></div>`;

  const q = (cls) => el.querySelector("." + cls);
  const cpuV = q("cpu-v"), cpuB = q("cpu-b"), tC = q("t-c");
  const ramV = q("ram-v"), ramB = q("ram-b"), ramG = q("ram-g");
  const gpuTile = q("gpu-tile"), tG = q("t-g"), gpuB = q("gpu-b");
  const usageNodes = new Map();

  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const was = {}, gen = {};
  let dead = false, paused = false, lastState = null, gpuShown = false;

  function num(key, node, v) {   // numbers glide to their new value instead of jumping
    v = Number.isFinite(v) ? v : 0;
    const id = (gen[key] = (gen[key] || 0) + 1), from = was[key] ?? v, t0 = performance.now();
    was[key] = v;
    if (calm || Math.round(from) === Math.round(v)) { node.textContent = Math.round(v); return; }
    let shown = null;
    (function step(now) {
      if (dead || gen[key] !== id) return;
      const k = Math.min(1, (now - t0) / 700), r = Math.round(from + (v - from) * k);
      if (r !== shown) { shown = r; node.textContent = r; }
      if (k < 1) requestAnimationFrame(step);
    })(t0);
  }

  function makeUsageStat(m) {
    const stat = document.createElement("div");
    stat.className = "stat u";
    stat.innerHTML = `<div class="l"><span class="who"></span><span class="lbl"></span></div><div class="v num"><span class="uv">0</span><small>%</small><small class="win"></small></div><div class="meter um"></div><div class="s us"></div>`;
    return { stat, l: stat.querySelector(".l"), who: stat.querySelector(".who"), lbl: stat.querySelector(".lbl"), win: stat.querySelector(".win"), v: stat.querySelector(".uv"), m: stat.querySelector(".um"), s: stat.querySelector(".us") };
  }

  function showSystem(y) {
    if (!y) return;
    try {
      const ram = y.mem_total ? (y.mem_used / y.mem_total) * 100 : 0, gb = (b) => (b / 1073741824).toFixed(1);
      num("cpuV", cpuV, y.cpu); num("ramV", ramV, ram);
      cpuB.style.width = y.cpu + "%"; ramB.style.width = ram + "%";
      tC.title = tC.textContent = y.cpu_temp != null ? Math.round(y.cpu_temp) + " °C" : "";
      ramG.title = ramG.textContent = `${gb(y.mem_used)} of ${Math.round(y.mem_total / 1073741824)} GB`;
      const nextGpu = y.gpu_temp != null;
      gpuTile.style.display = nextGpu ? "" : "none";
      if (nextGpu) { num("tG", tG, y.gpu_temp); gpuB.style.width = Math.min(100, y.gpu_temp) + "%"; }
      if (nextGpu !== gpuShown) { gpuShown = nextGpu; if (lastState) showUsage(lastState); }
    } catch (e) {}
  }

  function showUsage(st) {
    if (!st) return;
    lastState = st;
    const all = meters(st);
    const multi = all.some((m) => m.who !== all[0].who);   // the name on the first line, the window beside the number
    el.classList.toggle("multi", multi);
    el.classList.toggle("many", all.length > 2);
    const { shown, cols, short } = arrange(all, el.clientWidth, el.clientHeight, gpuShown);
    el.classList.toggle("short", short);
    el.style.setProperty("--cols", cols);
    const keep = new Set(shown.map((m) => m.key));
    for (const [key, nodes] of usageNodes) {
      if (!keep.has(key)) { nodes.stat.remove(); usageNodes.delete(key); delete was[key]; }
    }
    for (const [i, m] of shown.entries()) {
      let nodes = usageNodes.get(m.key);
      if (!nodes) { nodes = makeUsageStat(m); usageNodes.set(m.key, nodes); }
      if (el.children[SYSTEM + i] !== nodes.stat) el.insertBefore(nodes.stat, el.children[SYSTEM + i] ?? null);
      nodes.l.title = `What ${m.who} used in ${m.label}`;
      nodes.who.textContent = multi ? m.who : `${m.who} · `;
      nodes.lbl.textContent = multi ? "" : m.label;
      nodes.win.textContent = multi ? m.label : "";
      num(m.key, nodes.v, Math.min(999, m.pct));
      const bars = m.parts.length ? m.parts : [[m.who, m.pct]];
      nodes.m.innerHTML = bars.map((p) => `<i style="width:${Math.min(100, p[1])}%"></i>`).join("");
      nodes.s.title = nodes.s.textContent = m.parts.length > 1
        ? m.parts.map((p) => `${p[0]} ${Math.round(p[1])}%`).join(" · ")
        : m.real ? resetIn(m.resets_at) : "estimate";
    }
  }

  hud.on("system", showSystem);
  hud.on("state", showUsage);
  const timer = setInterval(() => { if (!paused && lastState) showUsage(lastState); }, 15000);   // keeps "resets in …" honest
  const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => { if (!paused && lastState) showUsage(lastState); }) : null;
  ro?.observe(el);

  return {
    pause(on) { paused = on; if (!on && lastState) showUsage(lastState); },
    unmount() { dead = true; clearInterval(timer); ro?.disconnect(); },
  };
}
