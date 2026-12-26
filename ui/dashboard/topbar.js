// The top bar: what runs, on which machines, the clock, and the page's own buttons.
import { esc } from "./dom.js";
import { newTile } from "./tiles.js";

const HTML = `<div id="logo"></div><h1>HUD</h1>
  <div class="state st" id="headState"></div>
  <div class="sp"></div>
  <div class="pcs" id="pcs"></div>
  <div class="give date num"><span id="date"></span></div><div class="clock num" id="clock"></div>
  <div class="dashop" title="Clear ↔ solid"><div class="give"><span>Background</span></div><input type="range" id="dashOp" min="0" max="100" value="64" tabindex="-1"></div><select class="bgpick" id="bgStyle" title="Background style" aria-label="Background style"></select><button class="btn quiet" id="crewBtn" title="Send the little caretakers away, or call them back">Hide crew</button><button class="btn quiet icon-btn" id="editBtn" title="Edit layout" aria-label="Edit layout" aria-pressed="false"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z"/></svg></button><button class="btn quiet" id="reset">Reset layout</button><button class="btn" id="toWidget" title="Fold back into the small widget">Back to widget</button>`;

export function createTopbar(page) {
  const tile = page.el.head = newTile(["head"]), inner = document.createElement("div");
  inner.className = "in";
  inner.innerHTML = HTML;
  tile.append(inner);
  const [state, machines, date, clock] = ["headState", "pcs", "date", "clock"].map((id) => document.getElementById(id));
  let shown = "", drawn = "";

  function tick() {
    if (page.paused) return;
    const d = new Date(), time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    if (time === shown) return;
    clock.textContent = shown = time;
    date.textContent = d.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" });
    fit();
  }
  tick();
  setInterval(tick, 2000);

  function fit() {   // a word without room drops out of sight (page.css), and here its room goes with it
    const words = [...inner.querySelectorAll(".give")];
    words.forEach((w) => w.classList.remove("gone"));
    words.filter((w) => w.scrollHeight > w.clientHeight * 1.5).forEach((w) => w.classList.add("gone"));
  }
  const sized = new ResizeObserver(fit);
  sized.observe(inner); sized.observe(document.getElementById("crewBtn"));   // "Show crew" and "Hide crew" differ in width

  function put(text, html = drawn) {
    if (text === state.title && html === drawn) return;
    state.textContent = state.title = text;
    if (html !== drawn) machines.innerHTML = drawn = html;
    fit();
  }

  return {
    tick,
    show(st) {
      const live = st.sessions.filter((x) => x.phase !== "idle"), waiting = st.permissions.length + live.filter((x) => x.phase === "waiting").length;
      put(live.length ? `${live.length} session${live.length > 1 ? "s" : ""} running${waiting ? ` · ${waiting} waiting for you` : ""}` : "Nothing running",
        [{ name: "This machine", online: true }, ...st.peers].map((q) => `<div class="pc${q.online ? "" : " off"}" title="${esc(q.name)}${q.online ? "" : " (not reachable)"}"><i></i><div class="give"><span>${esc(q.name)}</span></div></div>`).join(""));
    },
    lost() { put("The HUD is not answering"); },
  };
}
