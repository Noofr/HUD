/* ============================ liquid-metal logo ============================ */
export async function createLogo(page) {
  let draw = null, off = false, shine = false;
  try {
    const React = (await import("/vendor/esm/react.mjs")).default;
    const { createRoot } = await import("/vendor/esm/react-dom-client.mjs");
    const ps = await import("/vendor/esm/paper-shaders.mjs");
    // the logo is plain and turns to liquid metal only while the pointer is on it and the page can be seen
    const logoEl = document.getElementById("logo");
    const logoRoot = createRoot(logoEl);
    draw = () => logoRoot.render(off || !shine || page.calm || page.paused ? null : React.createElement(ps.LiquidMetal, {
      style: { width: "100%", height: "100%" }, shape: "none", colorBack: "#5FC4B3", colorTint: "#5FC4B3",
      repetition: 1.5, softness: 0.4, shiftRed: 0.3, shiftBlue: 0.3, distortion: 0.07, contour: 0.4, angle: 70,
      speed: 0.6, scale: 0.9,
    }));
    logoEl.addEventListener("pointerenter", () => { shine = true; draw(); });
    logoEl.addEventListener("pointerleave", () => { shine = false; draw(); });
    draw();
  } catch (e) { console.error("liquid metal failed to load", e); }
  return { pause: (on) => { off = on; draw?.(); }, rest: () => { if (shine) draw?.(); } };
}
