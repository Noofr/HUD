/* How the music lava lamp suits what shows through the see-through dashboard. Pure.
   luma: the wallpaper's brightness 0..1 from /api/state (null = unknown); dash: the modules' glass fill 0..1.
   The modules sit straight on the desktop (the dashboard page has no backdrop of its own, and the widget's
   bg_opacity does not reach it), so what shows behind the glow is the wallpaper dimmed by the glass fill.
   Dark backdrop: a light that glows (screen, brighter gradient). Bright backdrop: rich colour laid on top
   (normal blend, darker gradient keeps the colours saturated). In between it eases from one to the other; the blend
   itself has hysteresis (pass `prev`, the blend now showing) so a backdrop near the middle never flips it back and forth.
   An unknown wallpaper counts as dark: the full glow, as on a dark desktop. */
const DARK = { opacity: 0.7, brightness: 1.1 }, BRIGHT = { opacity: 0.6, brightness: 0.7 };
const LO = 0.03, HI = 0.12;   // backdrop at which the tone is fully dark / fully bright (a mid wallpaper under the default fill is ~0.14)
const TO_NORMAL = 0.6, TO_SCREEN = 0.4;   // blend switches past these points of the eased ramp
const UNKNOWN = 0;

const clamp01 = (v) => (Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : null);

export function glowTone({ luma, dash, prev }) {
  const l = typeof luma === "number" ? clamp01(luma) : null, d = clamp01(typeof dash === "number" ? dash : NaN) ?? 0.64;
  const backdrop = l == null ? UNKNOWN : l * (1 - d);
  const k = Math.min(1, Math.max(0, (backdrop - LO) / (HI - LO))), e = k * k * (3 - 2 * k);
  return {
    opacity: DARK.opacity + (BRIGHT.opacity - DARK.opacity) * e,
    brightness: DARK.brightness + (BRIGHT.brightness - DARK.brightness) * e,
    blend: e > TO_NORMAL ? "normal" : e < TO_SCREEN ? "screen" : prev === "normal" || prev === "screen" ? prev : e >= 0.5 ? "normal" : "screen",
    backdrop,
  };
}

export const toneLine = (luma, t) =>
  `glow tone: luma ${typeof luma === "number" ? luma.toFixed(2) : "unknown"}, backdrop ${t.backdrop.toFixed(2)}, blend ${t.blend}, opacity ${t.opacity.toFixed(2)}`;
