// Brain: interactive memory and project graph, embedded in an iframe that unloads when folded.
export function mount(el, hud) {
  el.innerHTML = `<h2>Brain</h2><iframe title="Brain"></iframe>`;
  const iframe = el.querySelector("iframe");
  const want = "brain.html?embed=1#" + location.hash.slice(1);
  let paused = hud.paused, folded = document.body.classList.contains("as-widget"), loads = 0;

  const setSrc = (src) => { if (iframe.getAttribute("src") !== src) iframe.src = src; };

  const show = () => { if (folded) setSrc("about:blank"); else if (!paused) setSrc(want); };   // nobody sees it: it loads later

  iframe.addEventListener("load", () => {
    const w = iframe.contentWindow;
    if (!w || w.location.href === "about:blank") return;
    window.hudGlWatch?.(w, "brain");
    if (paused && !folded) try { w.hudPause?.(true); } catch (e) {}
    if (loads++ < 3) hud.log("brain frame loaded, " + w.document.querySelectorAll("canvas").length + " canvases");
  });

  const onFold = (e) => {
    folded = !!e.detail;
    show();
  };
  addEventListener("hud:fold", onFold);
  if (!folded) show();

  return {
    pause(on) {
      paused = on;
      try { iframe.contentWindow?.hudPause?.(paused); } catch (e) {}
      if (!folded) show();
    },
    unmount() {
      removeEventListener("hud:fold", onFold);
      setSrc("about:blank");
    },
  };
}
