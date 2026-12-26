/* Selectable music backgrounds shared by the dashboard and the small widget.
   Colours come from the playing album cover (ui/theme.js); every shader keeps preserveDrawingBuffer so the
   dashboard can slice it into each module's glow canvas, and every style runs grain-free at half-4K cap. */
import { hsl, rgb, hex } from "./theme.js";
export const DEFAULT_BACKGROUND = "mesh";
export const BACKGROUNDS = [
  { id: "mesh", label: "Mesh gradient" },
  { id: "blob", label: "Soft blob" },
  { id: "cover", label: "Blurred cover" },
];
const IDS = new Set(BACKGROUNDS.map((b) => b.id));
export const MAX_PIXEL_COUNT = 1920 * 1080;   // ~half device resolution on 4K, full native on 1080p and the widget
export const MIN_PIXEL_RATIO = 1;
export const COVER_FADE_MS = 2600;
export const BG_FPS = 18;
export const BG_INTERVAL_MS = Math.round(1000 / BG_FPS);

/* Drives Paper Shaders at 18 fps by keeping speed: 0 on the mount and advancing frame by dt * speed.
   Calls onFrame() right after each frame so dashboard glow copies stay in lockstep with drawn frames. */
export function createBackdropDriver({ getMount, onFrame, now = () => performance.now(), setInterval: setInt = globalThis.setInterval, clearInterval: clearInt = globalThis.clearInterval, fps = BG_FPS }) {
  let speed = 0, frame = 0, lastStyle = null, last = 0, timer = null;
  const intervalMs = Math.round(1000 / fps);
  const stopTimer = () => { if (timer !== null) { clearInt(timer); timer = null; } };
  const step = () => {
    const t = now();
    const dt = last ? Math.min(250, Math.max(0, t - last)) : intervalMs;
    last = t;
    if (speed > 0) frame += dt * speed;
    const mount = getMount?.();
    if (mount && typeof mount.setFrame === "function") {
      mount.setFrame(frame);
      onFrame?.();
    }
  };
  return {
    sync({ id, speed: nextSpeed = 0, baseFrame = 0, active = false }) {
      if (id !== lastStyle) { lastStyle = id; frame = baseFrame; }
      speed = nextSpeed > 0 ? nextSpeed : 0;
      if (active && speed > 0) {
        if (timer === null) { last = now(); timer = setInt(step, intervalMs); }
      } else {
        stopTimer();
        last = 0;
      }
      return frame;
    },
    frame: () => frame,
    stop: () => { stopTimer(); last = 0; },
    step,
  };
}
const BLOB_CONTRAST = 0.65;                   // pulls blob colours toward colorBack so it reads as a soft wash
const FILL_STYLE = { position: "absolute", inset: 0 };
const GL_OPTS = { preserveDrawingBuffer: true };

export const normalizeBackground = (id) => (typeof id === "string" && IDS.has(id) ? id : DEFAULT_BACKGROUND);

const parseHex = (h) => {
  const s = String(h || "").replace(/^#/, "");
  return /^[0-9a-f]{6}$/i.test(s) ? [parseInt(s.slice(0, 2), 16), parseInt(s.slice(2, 4), 16), parseInt(s.slice(4, 6), 16)] : null;
};
const mixHex = (a, b, k) => {
  const pa = parseHex(a), pb = parseHex(b);
  if (!pa || !pb) return b;
  return "#" + pa.map((v, i) => Math.round(v + (pb[i] - v) * k).toString(16).padStart(2, "0")).join("");
};

/* One quiet brightness band for every colour: darks lifted, brights dimmed, their order kept, saturation capped,
   so the background stays subliminal behind the modules. b is the wallpaper-driven brightness (1 = as designed). */
export const BAND = [0.13, 0.27], MAX_SAT = 0.6;
export function level(colors, b = 1) {
  const c = colors.map((h) => hsl(parseHex(h) || [16, 16, 20])), ls = c.map((x) => x[2]), lo = Math.min(...ls), span = Math.max(...ls) - lo;
  return c.map(([h, s, l]) => hex(rgb(h, Math.min(s, MAX_SAT), b * (span > 0.01 ? BAND[0] + ((l - lo) / span) * (BAND[1] - BAND[0]) : (BAND[0] + BAND[1]) / 2))));
}

/* Module glow copy dimensions: half CSS resolution (capped at the source canvas resolution) so soft gradients
   never upscale a tiny 1/6-size buffer into visible blocks. */
export function glowCopySize(width, height, kx, ky) {
  const sx = Math.min(0.5, kx > 0 ? kx : 0.5), sy = Math.min(0.5, ky > 0 ? ky : 0.5);
  return { w: Math.max(2, Math.round(width * sx)), h: Math.max(2, Math.round(height * sy)) };
}

/* Copies each module's slice of #bg canvas into its canvas.glow: reads all rects before resizing to avoid
   layout thrash, caches the canvas/2D context, and keeps high-quality smoothing across resizes. */
export function copyGlow(src, mods, innerW, innerH) {
  if (!src || !src.width || !innerW || !innerH) return;
  const kx = src.width / innerW, ky = src.height / innerH;
  const rects = mods.map((m) => m.getBoundingClientRect());
  for (let i = 0; i < mods.length; i++) {
    const r = rects[i]; if (r.width <= 0 || r.height <= 0) continue;
    const g = mods[i]._glow || (mods[i]._glow = mods[i].querySelector("canvas.glow"));
    if (!g) continue;
    const { w, h } = glowCopySize(r.width, r.height, kx, ky), resized = g.width !== w || g.height !== h;
    if (resized) { g.width = w; g.height = h; }
    const cx = g._cx || (g._cx = g.getContext("2d"));
    if (resized || !g._hq) { cx.imageSmoothingEnabled = true; cx.imageSmoothingQuality = "high"; g._hq = true; }
    cx.clearRect(0, 0, w, h);
    try { cx.drawImage(src, r.left * kx, r.top * ky, r.width * kx, r.height * ky, 0, 0, w, h); } catch (e) {}
  }
}

/* Pure crossfade state for the blurred cover: smoothly dissolves from prev (null on first appearance) to cur
   over COVER_FADE_MS (instant cut when calm). Drawing prev at 1 and cur on top at curAlpha gives an exact
   source-over crossfade with no dark dip at midpoint. */
export function coverCrossfade(state, now) {
  if (!state || !state.cur) return { prev: null, cur: null, prevAlpha: 0, curAlpha: 0, done: true };
  const dur = state.dur > 0 ? state.dur : 0;
  const k = dur > 0 ? Math.max(0, Math.min(1, (now - state.t0) / dur)) : 1;
  const e = k * k * (3 - 2 * k), done = k >= 1;
  return { prev: !done && state.prev ? state.prev : null, cur: state.cur, prevAlpha: !done && state.prev ? 1 : 0, curAlpha: e, done };
}

export function nextCoverFade(prev, cur, now, calm = false) {
  const active = prev ? coverCrossfade(prev, now) : null;
  return { prev: calm ? null : active?.cur || null, cur, t0: now, dur: calm ? 0 : COVER_FADE_MS };
}

function makeBlurBuf() {
  const buf = document.createElement("canvas");
  buf.width = buf.height = 256;
  return buf;
}
function paintBlurBuf(buf, { hasImg, coverImg, colors, colorBack, b }) {
  const bx = buf.getContext("2d");
  bx.save();
  bx.clearRect(0, 0, 256, 256);
  bx.fillStyle = colorBack || "#101014";
  bx.fillRect(0, 0, 256, 256);
  if ("filter" in bx) bx.filter = `blur(22px) saturate(1.2) contrast(0.45) brightness(${(0.5 * b).toFixed(2)})`;   // the cover's range squeezed into the same quiet band as the gradients
  bx.imageSmoothingEnabled = true; bx.imageSmoothingQuality = "high";
  if (hasImg) bx.drawImage(coverImg, -28, -28, 312, 312);   // oversized draw keeps blurred edges away from the frame
  else if (Array.isArray(colors) && colors.length) {
    const g = bx.createLinearGradient(0, 0, 256, 256);
    colors.forEach((c, i) => g.addColorStop(colors.length > 1 ? i / (colors.length - 1) : 0, c));
    bx.fillStyle = g; bx.fillRect(0, 0, 256, 256);
  }
  bx.restore();
}

/* Blurred, saturated, slowly rotating album cover drawn into a 2D canvas inside #bg / #fx so the dashboard's
   copy loop reads it identically to a WebGL shader canvas. Pre-blurs once per song onto alternating 256x256
   buffers and crossfades over COVER_FADE_MS while keeping the rotation continuous. */
function CoverBackdropStub() { return null; }
const coverCache = new WeakMap();
export function coverComponent(React) {
  if (!React) return CoverBackdropStub;
  let Comp = coverCache.get(React);
  if (Comp) return Comp;
  Comp = function CoverBackdrop({ colors, colorBack, coverImg, coverSrc, brightness = 1, speed = 0, calm = false, style, onDraw }) {
    const ref = React.useRef(null);
    const stRef = React.useRef({ angle: 0.35, last: 0, bufA: null, bufB: null, fade: null, hasImg: false, speed: 0, draw: null, onDraw: null });
    const b = Math.max(0.3, Math.min(1.4, Number.isFinite(brightness) ? brightness : 1));
    const hasImg = !!(coverImg && coverImg.complete && coverImg.naturalWidth);
    const artKey = hasImg ? `img:${coverSrc || coverImg.src}:${Math.round(b * 20)}` : `col:${Array.isArray(colors) ? colors.join(",") : ""}`;
    stRef.current.speed = speed;
    stRef.current.onDraw = onDraw;

    React.useEffect(() => {
      const cv = ref.current; if (!cv) return;
      const st = stRef.current;
      const draw = (now) => {
        const r = cv.getBoundingClientRect(), dpr = Math.max(1, window.devicePixelRatio || 1);
        const rw = Math.max(2, Math.round((r.width || window.innerWidth) * Math.max(0.5, dpr * 0.5)));
        const rh = Math.max(2, Math.round((r.height || window.innerHeight) * Math.max(0.5, dpr * 0.5)));
        const cap = Math.min(1, Math.sqrt(MAX_PIXEL_COUNT / Math.max(1, rw * rh)));
        const w = Math.max(2, Math.round(rw * cap)), h = Math.max(2, Math.round(rh * cap));
        if (cv.width !== w || cv.height !== h) { cv.width = w; cv.height = h; }
        const cx = cv.getContext("2d");
        cx.imageSmoothingEnabled = true; cx.imageSmoothingQuality = "high";
        if (st.speed > 0 && st.last) st.angle += Math.min(0.25, Math.max(0, (now - st.last) / 1000)) * st.speed * 0.45;
        st.last = now;
        const cf = coverCrossfade(st.fade, now);
        if (cf.done && st.fade?.prev) st.fade = { ...st.fade, prev: null };
        const diag = Math.hypot(w, h) * 1.18, half = diag / 2;
        const paintBuf = (buf, alpha) => {
          if (!buf || alpha <= 0) return;
          cx.save();
          cx.translate(w / 2, h / 2);
          cx.rotate(st.angle);
          cx.globalAlpha = alpha;
          cx.drawImage(buf, -half, -half, diag, diag);
          cx.rotate(-st.angle * 1.7 + 1.1);
          cx.globalAlpha = alpha * 0.42;
          cx.drawImage(buf, -half * 1.15, -half * 0.9, diag * 1.25, diag * 1.25);
          cx.restore();
        };
        cx.clearRect(0, 0, w, h);
        if (cf.prev) paintBuf(cf.prev, cf.prevAlpha);
        if (cf.cur) paintBuf(cf.cur, cf.curAlpha);
        st.onDraw?.();
      };
      st.draw = draw;
      st.last = performance.now();
      draw(st.last);
      let ro = null;
      if (typeof ResizeObserver !== "undefined") { ro = new ResizeObserver(() => draw(performance.now())); ro.observe(cv); }
      const timer = speed > 0 || !calm ? setInterval(() => {
        if (document.hidden) return;
        const now = performance.now();
        if (st.speed > 0 || (st.fade && !coverCrossfade(st.fade, now).done)) draw(now);
      }, BG_INTERVAL_MS) : 0;
      return () => { if (timer) clearInterval(timer); ro?.disconnect(); st.draw = null; };
    }, [speed, calm]);

    React.useEffect(() => {
      const st = stRef.current;
      if (!hasImg && st.hasImg) return;   // keep the previous blurred cover while the next one loads
      const now = performance.now();
      if (!hasImg && !st.hasImg && st.fade?.cur) {
        paintBlurBuf(st.fade.cur, { hasImg, coverImg, colors, colorBack, b });
        st.draw?.(now);
        return;
      }
      const bufA = st.bufA || (st.bufA = makeBlurBuf()), bufB = st.bufB || (st.bufB = makeBlurBuf());
      const active = st.fade ? coverCrossfade(st.fade, now) : null;
      let target;
      if (!active || !active.cur) {
        target = bufA;
        paintBlurBuf(target, { hasImg, coverImg, colors, colorBack, b });
        st.fade = nextCoverFade(null, target, now, calm);
      } else if (calm || active.done) {
        target = active.cur === bufA ? bufB : bufA;
        paintBlurBuf(target, { hasImg, coverImg, colors, colorBack, b });
        st.fade = nextCoverFade(st.fade, target, now, calm);
      } else {
        // interrupted mid-fade: flatten the current blend into the spare buffer so the next fade starts seamlessly
        const other = active.cur === bufA ? bufB : bufA, ox = other.getContext("2d");
        ox.save();
        if (!active.prev) ox.clearRect(0, 0, 256, 256);
        ox.globalAlpha = active.curAlpha;
        ox.drawImage(active.cur, 0, 0);
        ox.restore();
        target = active.cur;
        paintBlurBuf(target, { hasImg, coverImg, colors, colorBack, b });
        st.fade = { prev: other, cur: target, t0: now, dur: COVER_FADE_MS };
      }
      st.hasImg = hasImg;
      st.draw?.(now);
    }, [artKey, calm]);

    return React.createElement("canvas", { ref, style: { width: "100%", height: "100%", display: "block", ...style } });
  };
  coverCache.set(React, Comp);
  return Comp;
}

export function resolveBackground(id, ps, colors, calm = false, opts = {}) {
  const key = normalizeBackground(id);
  const list = level(Array.isArray(colors) && colors.length ? colors : ["#12101e"], opts.brightness ?? 1);
  const back = list[0];
  const style = opts.style || FILL_STYLE;
  const sp = (v) => (calm ? 0 : v);
  const base = { style, fit: "cover", minPixelRatio: MIN_PIXEL_RATIO, maxPixelCount: MAX_PIXEL_COUNT, webGlContextAttributes: opts.webGlContextAttributes || GL_OPTS };

  if (key === "cover") {
    const props = { style, colors: list, colorBack: back, coverImg: opts.coverImg || null, coverSrc: opts.coverImg?.src || "", brightness: opts.brightness ?? 1, speed: sp(0.12), calm: !!calm };
    if (opts.onDraw) props.onDraw = opts.onDraw;
    return {
      id: key,
      component: coverComponent(opts.React),
      props,
    };
  }
  if (key === "blob") {
    // Fixed slot 0 -> colorBack, slots 1..7 -> colors (fromCover orders slots deterministically) so mid-fade
    // luminance crossovers never reorder the palette; colours are pulled gently toward colorBack for a calm wash.
    const raw = list.length > 1 ? list.slice(1, 8) : [back];
    return {
      id: key,
      component: ps.GrainGradient,
      props: { ...base, colorBack: back, colors: raw.map((c) => mixHex(back, c, BLOB_CONTRAST)), shape: "blob", scale: 1.75, softness: 1, intensity: 0.15, noise: 0, speed: sp(0.1) },
    };
  }
  return { id: "mesh", component: ps.MeshGradient, props: { ...base, colors: list, distortion: 0.85, swirl: 0.65, grainMixer: 0, grainOverlay: 0, frame: 6000, scale: 1, speed: sp(0.22) } };
}
