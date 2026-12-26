/* The colour scheme shared by the dashboard and the widget.
   The background gradient always takes 8 colours from the playing album cover (allocated by prominence with up to 2
   niche highlights, or 8 neutral greys for a B&W cover), capped for readability under white text. BASE.acc is the
   default UI accent when nothing is playing or the cover has no chromatic colour; BASE.g is never painted into the gradient. */
export const BASE = {
  g: [[98, 44, 28], [22, 28, 66], [15, 56, 48], [68, 28, 52], [116, 72, 34], [18, 16, 30]],
  acc: [224, 127, 95],
};
export const hsl = ([r, g, b]) => { r /= 255; g /= 255; b /= 255; const mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2, d = mx - mn; if (!d) return [0, 0, l];
  const sat = d / (1 - Math.abs(2 * l - 1)), h = mx === r ? ((g - b) / d + 6) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4; return [h * 60, sat, l]; };
export const rgb = (h, sat, l) => { const f = (n) => { const k = (n + h / 30) % 12, a = sat * Math.min(l, 1 - l); return Math.round(255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1)))); }; return [f(0), f(8), f(4)]; };
export const hex = (c) => "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");
const AL = hsl(BASE.acc), MIN_L = 0.06, MAX_L = 0.41, MAX_S = 0.75, N = 8, STOP = { g: null, acc: BASE.acc };
const capL = (l) => (l <= 0.30 ? Math.max(MIN_L, l) : 0.30 + (MAX_L - 0.30) * ((l - 0.30) / 0.70));
const clampL = (l) => Math.max(MIN_L, Math.min(MAX_L, l));
const chroma = (c) => (Math.max(...c) - Math.min(...c)) / 255;
const gap = (a, b) => Math.abs(((a - b + 540) % 360) - 180);
export function fromCover(img) {
  const cv = document.createElement("canvas"); cv.width = cv.height = 40; const cx = cv.getContext("2d", { willReadFrequently: true }); cx.drawImage(img, 0, 0, 40, 40);
  const px = cx.getImageData(0, 0, 40, 40).data, bins = new Map();
  let seen = 0, total = 0; for (let i = 3; i < px.length; i += 4) seen += px[i];
  if (!seen) throw new Error("cover not drawable yet");   // WebKit (the Mac) fires onload before the image is decoded: it draws as nothing
  for (let i = 0; i < px.length; i += 4) {
    if (!px[i + 3]) continue;
    const r = px[i], g = px[i + 1], b = px[i + 2], key = (r >> 4) << 8 | (g >> 4) << 4 | (b >> 4);
    const bin = bins.get(key) || bins.set(key, [0, 0, 0, 0]).get(key);
    bin[0] += r; bin[1] += g; bin[2] += b; bin[3]++; total++;
  }
  // Group pixels into chromatic hue families + a real neutral family (greys/blacks/whites), tracking exact pixel area.
  const rad = Math.PI / 180, raw = new Map();
  const neut = { neut: true, area: 0, l: 0, bins: [] };
  for (const v of bins.values()) {
    const n = v[3], c = [v[0] / n, v[1] / n, v[2] / n], [h, sat, l] = hsl(c), ch = chroma(c);
    if (ch < 0.06 || l <= 0.04 || l >= 0.96) { neut.area += n; neut.l += l * n; neut.bins.push({ c, l, h: 0, sat: 0, n }); continue; }
    const key = Math.round(h / 30) % 12, w = n * (0.15 + ch), f = raw.get(key) || raw.set(key, { area: 0, x: 0, y: 0, sat: 0, ch: 0, l: 0, bins: [] }).get(key);
    f.area += n; f.x += Math.cos(h * rad) * w; f.y += Math.sin(h * rad) * w; f.sat += sat * n; f.ch += ch * n; f.l += l * n;
    f.bins.push({ c, l, h, sat, n });
  }
  const merged = [];
  for (const f of [...raw.values()].sort((a, b) => b.area - a.area)) {
    const fh = (Math.atan2(f.y, f.x) / rad + 360) % 360, m = merged.find((p) => gap(p.h, fh) < 25);
    if (m) { m.area += f.area; m.x += f.x; m.y += f.y; m.sat += f.sat; m.ch += f.ch; m.l += f.l; m.bins.push(...f.bins); m.h = (Math.atan2(m.y, m.x) / rad + 360) % 360; }
    else merged.push({ ...f, h: fh });
  }
  const chrom = merged.map((f) => ({ neut: false, area: f.area, share: f.area / total, h: f.h, sat: f.sat / f.area, ch: f.ch / f.area, l: f.l / f.area, bins: f.bins }))
    .filter((f) => f.share >= 0.015 || (f.share >= 0.004 && f.ch >= 0.12));
  const quantileL = (sorted, area, q) => {
    let acc = 0, want = area * q;
    for (const b of sorted) { acc += b.n; if (acc >= want) return capL(b.l); }
    return capL(sorted[sorted.length - 1].l);
  };
  const tones = (f, k, isHi = false) => {
    const sorted = f.bins.slice().sort((a, b) => a.l - b.l);
    let lo = quantileL(sorted, f.area, 0.05), hi = quantileL(sorted, f.area, 0.95);
    const mid = capL(f.l);
    if (k === 1) {
      if (f.neut) return [rgb(0, 0, clampL(mid))];
      return [rgb(f.h, Math.min(f.sat, MAX_S), clampL(isHi ? Math.max(mid, quantileL(sorted, f.area, 0.75)) : mid))];
    }
    const flat = hi - lo < 0.06;
    if (flat) {
      if (f.neut) { lo = Math.max(MIN_L, mid - 0.08); hi = Math.min(MAX_L, Math.max(lo + 0.06, mid + 0.05)); }
      else { lo = Math.max(MIN_L, mid * 0.52); hi = Math.min(MAX_L, Math.max(mid + 0.05, mid * 1.18)); }
    }
    const list = [];
    for (let i = 0; i < k; i++) {
      const tl = clampL(lo + (hi - lo) * (i / (k - 1)));
      if (f.neut) { list.push(rgb(0, 0, tl)); continue; }
      if (flat) { list.push(rgb(f.h, Math.min(f.sat, MAX_S), tl)); continue; }
      let best = sorted[0], bd = Infinity;
      for (const b of sorted) { const d = Math.abs(capL(b.l) - tl); if (d < bd) { bd = d; best = b; } }
      list.push(rgb(best.h, Math.min(best.sat, MAX_S), tl));
    }
    const out = [], half = Math.ceil(k / 2);
    for (let i = 0; i < half; i++) { out.push(list[i]); if (i + half < k) out.push(list[i + half]); }
    return out;
  };
  // Pure B&W or near-greyscale cover: 8 neutral greys from the cover's own tonal range, default UI accent.
  if (!chrom.length) {
    const allB = [...bins.values()].map((v) => ({ l: hsl([v[0] / v[3], v[1] / v[3], v[2] / v[3]])[2], n: v[3] }));
    const bw = { neut: true, area: total, l: allB.reduce((a, b) => a + b.l * b.n, 0) / total, bins: allB };
    return { g: tones(bw, N), acc: BASE.acc.slice() };
  }
  // Allocate N slots by area-weighted prominence (Hamilton method), then guarantee up to 2 niche chromatic highlights.
  const fams = [...chrom];
  if (neut.area / total >= 0.05) fams.push({ neut: true, area: neut.area, share: neut.area / total, h: 0, sat: 0, ch: 0, l: neut.l / neut.area, bins: neut.bins });
  for (const f of fams) f.score = f.area * (1 + 0.5 * f.ch);
  fams.sort((a, b) => b.score - a.score);
  const totalScore = fams.reduce((a, f) => a + f.score, 0);
  let used = 0;
  for (const f of fams) { f.exact = (f.score / totalScore) * N; f.slots = Math.floor(f.exact); f.rem = f.exact - f.slots; used += f.slots; }
  for (const f of fams.slice().sort((a, b) => b.rem - a.rem || b.score - a.score)) { if (used >= N) break; f.slots++; used++; }
  const domChrom = fams.filter((f) => !f.neut && f.slots >= 2);
  const niche = fams.filter((f) => !f.neut && f.slots === 0 && (f.ch >= 0.18 || !domChrom.length || domChrom.every((d) => gap(d.h, f.h) >= 45)))
    .sort((a, b) => b.ch * Math.sqrt(b.share) - a.ch * Math.sqrt(a.share));
  for (const f of niche.slice(0, 2)) {
    const donor = fams.filter((d) => d.slots >= 2).sort((a, b) => b.slots - a.slots || (b.slots - b.exact) - (a.slots - a.exact))[0];
    if (!donor) break;
    donor.slots--; f.slots = 1; f.highlight = true;
  }
  // Interleave slots: place up to 2 highlights far apart ([3] or [2, 6]), then spread dominant-to-secondary evenly.
  const active = fams.filter((f) => f.slots > 0);
  const hiFams = active.filter((f) => !f.neut && f.slots === 1).sort((a, b) => (b.highlight ? 1 : 0) - (a.highlight ? 1 : 0) || b.ch - a.ch).slice(0, 2);
  const hiSet = new Set(hiFams), rest = active.filter((f) => !hiSet.has(f)).sort((a, b) => b.slots - a.slots || b.score - a.score);
  const g = Array(N).fill(null), hiPos = hiFams.length === 1 ? [3] : hiFams.length === 2 ? [2, 6] : [];
  hiFams.forEach((f, i) => { g[hiPos[i]] = tones(f, 1, true)[0]; });
  let free = []; for (let i = 0; i < N; i++) if (!g[i]) free.push(i);
  for (const f of rest) {
    const cols = tones(f, f.slots), M = free.length, k = cols.length, take = new Set();
    for (let j = 0; j < k; j++) { const idx = Math.floor((j * M + (k >> 1)) / k); g[free[idx]] = cols[j]; take.add(idx); }
    free = free.filter((_, idx) => !take.has(idx));
  }
  // Accent: the cover's most vivid chromatic main colour.
  const byVivid = chrom.slice().sort((a, b) => b.area * (0.15 + b.ch) - a.area * (0.15 + a.ch));
  const topV = byVivid[0].area * (0.15 + byVivid[0].ch), main = [];
  for (const f of byVivid) { if (main.length >= 3) break; if (f.area * (0.15 + f.ch) >= topV * 0.08 && main.every((m) => gap(m.h, f.h) >= 40)) main.push(f); }
  const a = main.reduce((x, y) => (y.ch > x.ch ? y : x));
  return { g, acc: rgb(a.h, Math.max(0.45, Math.min(a.sat, 0.75)), AL[2]) };
}
/* Fades between cover schemes over 2.6 s; starts directly at the first cover (never BASE.g).
   A target with g: null fades only acc while keeping the last cover's gradient colours. */
export function fader(apply, calm) {
  let now = null, goal = null, run = 0, raf = 0;
  const mix = (a, b, k) => a.map((v, i) => v + (b[i] - v) * k);
  return {
    now: () => now,
    goal: () => goal,
    stop() { run++; if (raf) globalThis.cancelAnimationFrame?.(raf); raf = 0; },
    drop() { if (now) now = { g: null, acc: now.acc }; if (goal && goal.g) goal = null; },
    to(t) {
      if (!t || t === goal) return; goal = t;
      if (raf) globalThis.cancelAnimationFrame?.(raf); raf = 0;
      if (!now) { now = { g: t.g ? t.g.map((c) => c.slice()) : null, acc: t.acc.slice() }; run++; apply(now); return; }
      const from = now, t0 = performance.now(), id = ++run, dur = calm ? 1 : 2600; let last = -Infinity;
      const fg = from.g || (t.g ? t.g.map((c) => c.slice()) : null), tg = t.g || from.g;
      if (!from.g && t.g) now = { g: fg, acc: from.acc };
      (function step(ts) {
        if (id !== run) return; raf = 0; const k = Math.max(0, Math.min(1, (ts - t0) / dur)), e = k * k * (3 - 2 * k);
        if (k === 1 || ts - last > 40) { last = ts; const keepG = now && now.g && fg && tg;
          now = { g: keepG ? fg.map((c, i) => mix(c, tg[i], e)) : null, acc: mix(from.acc, t.acc, e) }; apply(now); }
        if (k < 1) raf = requestAnimationFrame(step);
      })(t0);
    },
  };
}

/* The cover's scheme once the image can really be read: waits for decode(), then retries a blank read a few times
   (WebKit can still draw a just-loaded image as transparent). Rejects if it never becomes readable. */
export async function readCover(img, coverOf = fromCover, waits = [0, 150, 400, 900, 2000], wait = (ms) => ms ? new Promise((done) => setTimeout(done, ms)) : undefined) {
  try { await img.decode(); } catch (e) {}
  let err;
  for (const ms of waits) {
    await wait(ms);
    try { return coverOf(img); } catch (e) { err = e; }
  }
  throw err;
}
/* For pages without a record player (the widget): fades to the colours of the cover that is playing. Returns what to call
   with each answer of /api/media (null: none). onMusic(playing, coverOrNull) is called then and when a cover has been read. */
export function followMusic(token, fade, onMusic = () => {}, coverOf = fromCover) {
  const img = new Image(); let song = "", cover = null, playing = false;
  img.onload = async () => { const k = song; let c = null; try { c = await readCover(img, coverOf); } catch (e) {} if (k !== song) return; cover = c; if (playing && cover) fade.to(cover); onMusic(playing, playing ? cover : null); };
  return (m) => {
    playing = !!(m && m.ok && m.open && m.title && m.playing);
    const key = playing ? m.title + "|" + m.artist : "";
    if (key && key !== song) { song = key; cover = null; img.src = "/api/media/art?t=" + token + "&v=" + Date.now(); }
    if (!playing) fade.to(STOP); else if (cover) fade.to(cover);
    onMusic(playing, playing ? cover : null);
  };
}
