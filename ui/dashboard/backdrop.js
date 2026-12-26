import * as THEME from "../theme.js";
import { createGlowGate } from "../glow.js";
import { glowTone, toneLine } from "../glow-tone.js";
import { BACKGROUNDS, DEFAULT_BACKGROUND, normalizeBackground, resolveBackground, copyGlow, createBackdropDriver } from "../backgrounds.js";
import { esc } from "./dom.js";

export async function createBackdrop(page) {
  const { el, calm, hudLog, py, settingsWatch } = page;
  const bg = document.getElementById("bg"), dashOp = document.getElementById("dashOp"), bgStyleEl = document.getElementById("bgStyle");

  let paintGrad = null, gradFold = null, gradBright = null, setShaderStyle = null, bgStyle = DEFAULT_BACKGROUND;
  let gate = null, source = null, coverChanged = null;   // source: the module that knows the music (glow.from)

  const doCopyGlow = () => {   // copy each module's piece of the live background into it at smooth half-res
    const src = bg.querySelector("canvas");
    if (page.paused || !gate || gate.state() === "off" || !src || !src.width || document.hidden || document.body.classList.contains("as-widget")) return;
    copyGlow(src, Object.values(el), innerWidth, innerHeight);
  };

  try {
    const React = (await import("/vendor/esm/react.mjs")).default;
    const { createRoot } = await import("/vendor/esm/react-dom-client.mjs");
    const ps = await import("/vendor/esm/paper-shaders.mjs");
    const gradRoot = createRoot(bg), GRAD_STYLE = { position: "absolute", inset: 0 };
    const scaleCol = (c, b) => THEME.hex(c.map((v) => Math.max(0, Math.min(255, Math.round(v * b)))));
    let mountedGrad = false, folded = false, bright = 0.85, cols = null;
    const bgDriver = createBackdropDriver({
      getMount: () => bg.querySelector("[data-paper-shader]")?.paperShaderMount,
      onFrame: () => doCopyGlow(),
    });
    paintGrad = (colors = cols, b = bright) => {
      cols = colors; bright = b;
      if (!colors || !mountedGrad || folded) { bgDriver.stop(); return; }
      const { id, component, props } = resolveBackground(bgStyle, ps, colors.map((c) => scaleCol(c, b)), calm || page.paused, { React, style: GRAD_STYLE, coverImg: source?.cover(), brightness: b, onDraw: () => doCopyGlow() });
      const shader = id !== "cover";
      const frame = shader ? bgDriver.sync({ id, speed: props.speed, baseFrame: props.frame ?? 0, active: !page.paused }) : (bgDriver.stop(), undefined);
      gradRoot.render(React.createElement(component, shader ? { ...props, speed: 0, frame } : props));
      if (shader) requestAnimationFrame(() => doCopyGlow());
    };
    gate = createGlowGate({
      mount: (s) => { mountedGrad = true; paintGrad(s.g); },
      unmount: () => { mountedGrad = false; cols = null; bgDriver.stop(); source?.drop(); gradRoot.render(null); for (const c of document.querySelectorAll("canvas.glow")) c.getContext("2d").clearRect(0, 0, c.width, c.height); },
      level: (k) => document.documentElement.style.setProperty("--glow", k), calm,
    });
    gradFold = (on) => { folded = on; gate.paused(on); if (on) bgDriver.stop(); };
    // the gradient's own brightness follows the wallpaper; re-rendered only for a change that shows
    gradBright = (b) => { if (Math.abs(b - bright) <= 0.05) return; bright = b; if (cols) paintGrad(cols, b); };
    setShaderStyle = (id) => { const next = normalizeBackground(id); if (next === bgStyle) return; bgStyle = next; if (cols && mountedGrad && !folded) paintGrad(cols, bright); };
    coverChanged = () => { if (bgStyle === "cover" && cols && mountedGrad && !folded) paintGrad(cols, bright); };
  } catch (e) { console.error("gradient failed to load", e); }

  /* The lava lamp suits the wallpaper behind the see-through modules: a glow over a dark desktop, rich colour over a bright one. */
  let wallLuma = null, toneBlend = null, toneLogged = "", toneLogTimer = 0;
  function applyTone() {
    const dash = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--dash")), t = glowTone({ luma: wallLuma, dash, prev: toneBlend }); toneBlend = t.blend;
    document.documentElement.style.setProperty("--glow-op", t.opacity.toFixed(3)); document.documentElement.style.setProperty("--glow-blend", t.blend);
    gradBright?.(t.brightness);
    clearTimeout(toneLogTimer); toneLogTimer = setTimeout(() => { const line = toneLine(wallLuma, t); if (line !== toneLogged) { toneLogged = line; hudLog(line); } }, 1000);   // once per settled change, not per slider step
  }
  function onWallpaper(l) { l = typeof l === "number" ? l : null; if (l !== wallLuma) { wallLuma = l; applyTone(); } }
  applyTone();

  /* The modules' fill, clear to solid: the dashboard's twin of the widget's Background slider (ui.dash_opacity).
     Mouse only: it is out of the tab order, and a press hands focus straight back to whatever had it. */
  let dashTimer;
  const setDash = (v) => { document.documentElement.style.setProperty("--dash", v); dashOp.value = Math.round(v * 100); applyTone(); };
  dashOp.oninput = (e) => { const v = e.target.value / 100; document.documentElement.style.setProperty("--dash", v); applyTone(); settingsWatch.editing(); clearTimeout(dashTimer); dashTimer = setTimeout(() => { try { py() && py().save_settings({ dash_opacity: v }); } catch (er) {} }, 250); };
  dashOp.addEventListener("pointerdown", () => {
    const was = document.activeElement;
    addEventListener("pointerup", () => { if (document.activeElement !== dashOp) return; if (was && was !== dashOp && was !== document.body && was.focus) was.focus({ preventScroll: true }); else dashOp.blur(); }, { once: true, capture: true });
  });

  bgStyleEl.innerHTML = BACKGROUNDS.map((b) => `<option value="${b.id}">${esc(b.label)}</option>`).join("");
  bgStyleEl.value = DEFAULT_BACKGROUND;
  function setBgStyle(v, quiet) {
    const next = normalizeBackground(v);
    if (bgStyleEl.value !== next) bgStyleEl.value = next;
    setShaderStyle?.(next);
    if (!quiet) { settingsWatch.editing(); try { py() && py().save_settings({ background: next }); } catch (e) {} }
  }
  bgStyleEl.addEventListener("change", (e) => { setBgStyle(e.target.value, false); e.target.blur(); });

  return {
    paint: (...args) => paintGrad?.(...args),
    copyGlow: doCopyGlow,
    /** For the module that plays: the page takes the colours of its cover while something plays. */
    glow: {
      tint(t) {   // the gradient takes the colours only while it is mounted (paintGrad checks)
        const a = t.acc.map(Math.round), root = document.documentElement.style;
        page.accent = `rgb(${a})`;
        root.setProperty("--accent", page.accent); root.setProperty("--acc-rgb", a.join(" "));
        if (t.g) paintGrad?.(t.g);
      },
      music: (playing, colours) => gate?.music(playing, colours),
      coverChanged: () => coverChanged?.(),
      from(module) { source = module; },
      known: () => !!source?.known(),
    },
    fold: (on) => gradFold?.(on),
    onWallpaper,
    setDash,
    setBgStyle,
  };
}
