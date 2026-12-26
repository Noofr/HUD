// Where everything stands: a top bar, then columns; each column is a stack of tiles. Sizes are shares, so the whole thing
// always fills the screen. The gaps between tiles are grips: dragging one moves space between its two neighbours.
import { mergeTarget } from "../layout.js";
import { esc } from "./dom.js";

const DRAWER_W = 300;
const ring = (x, y, w, h, r) => `M${x + r},${y}H${x + w - r}A${r},${r} 0 0 1 ${x + w},${y + r}V${y + h - r}A${r},${r} 0 0 1 ${x + w - r},${y + h}H${x + r}A${r},${r} 0 0 1 ${x},${y + h - r}V${y + r}A${r},${r} 0 0 1 ${x + r},${y}Z`;

export function createPlace(page) {
  const { PAD, GAP, MIN_H } = page, [bg, gripsBox, editColsBox] = ["bg", "grips", "editCols"].map((id) => document.getElementById(id));
  const minHOfType = (type) => page.registry.get(type)?.min_h || MIN_H;

  return function layout() {
    const { L, el, editing } = page, W = innerWidth, H = innerHeight;
    const rightReserve = editing ? DRAWER_W + GAP : 0;
    const editHeadH = editing ? 28 : 0;
    const top = PAD + L.head + GAP + editHeadH;
    const availW = Math.max(200, W - PAD * 2 - rightReserve - GAP * Math.max(0, L.cols.length - 1));
    const availH = Math.max(120, H - top - PAD);
    let fold = null;
    try { fold = page.room.strip(availH); } catch (e) {}
    const hOf = (m) => (fold && m === fold.a ? fold.aH : fold && m === fold.b ? fold.bH : m.h);
    let path = ""; gripsBox.textContent = ""; editColsBox.textContent = "";
    const put = (id, x, y, w, h) => {
      const node = el[id]; if (!node) return;
      const s = node.style; s.left = x + "px"; s.top = y + "px"; s.width = w + "px"; s.height = h + "px";
      const r = Math.min(18, h / 2, w / 2); path += ring(x, y, w, h, r);
    };
    const grip = (cls, x, y, w, h, data) => { const g = document.createElement("div"); g.className = "grip " + cls; g.style.cssText = `left:${x}px;top:${y}px;width:${w}px;height:${h}px`; Object.assign(g.dataset, data); if (page.drag && page.drag.row === (cls === "row") && page.drag.ci === data.c && (!page.drag.row || page.drag.mi === data.m)) g.classList.add("on"); gripsBox.appendChild(g); };
    put("head", PAD, PAD, W - PAD * 2, L.head);
    let x = PAD;
    const colRects = [];
    L.cols.forEach((c, ci) => {
      const cw = c.w * availW, ah = Math.max(1, availH - GAP * Math.max(0, c.mods.length - 1));
      let y = top;
      const modsRects = [];
      if (editing) {
        const ch = document.createElement("div");
        ch.className = "ecol-head";
        ch.style.cssText = `left:${x}px;top:${PAD + L.head + 12}px;width:${cw}px`;
        let actHtml = "";
        if (L.cols.length > 1) {
          const mt = mergeTarget(L, ci, { availH, gap: GAP, minHOf: minHOfType });
          const label = mt.dir === "remove" ? "Remove" : mt.dir === "left" ? "Merge left" : mt.dir === "right" ? "Merge right" : (ci > 0 ? "Merge left" : "Merge right");
          const tip = mt.dir === "remove" ? "Remove empty column"
            : mt.dir === "left" ? `Merge modules into column ${ci}`
            : mt.dir === "right" ? `Merge modules into column ${ci + 2}`
            : mt.reason === "no_room" ? "Neighbouring columns do not have enough vertical space to merge"
            : "Neighbouring columns are too full to merge";
          actHtml = `<span class="ecol-act${mt.dir ? "" : " off"}" title="${esc(tip)}"><button type="button" data-rm-col="${ci}" aria-label="${esc(label)} column ${ci + 1}"${mt.dir ? "" : " disabled"}>${esc(label)}</button></span>`;
        }
        ch.innerHTML = `<span>Column ${ci + 1}</span>${actHtml}`;
        editColsBox.appendChild(ch);
        if (c.mods.length === 0) {
          const emp = document.createElement("div");
          emp.className = "ecol-empty";
          emp.dataset.emptyCol = ci;
          emp.style.cssText = `left:${x}px;top:${top}px;width:${cw}px;height:${availH}px`;
          emp.innerHTML = "<div>Drop a module here</div><small>Empty columns are removed on Done</small>";
          editColsBox.appendChild(emp);
        }
      }
      c.mods.forEach((m, mi) => {
        const mh = hOf(m) * ah;
        put(m.id, x, y, cw, mh);
        modsRects.push({ id: m.id, x, y, w: cw, h: mh, mi });
        if (mi < c.mods.length - 1 && !(fold?.folded && m === fold.a)) grip("row", x, y + mh, cw, GAP, { c: ci, m: mi });
        y += mh + GAP;
      });
      colRects.push({ ci, x, y: top, w: cw, h: availH, mods: modsRects });
      if (ci < L.cols.length - 1) grip("col", x + cw, top, GAP, availH, { c: ci });
      x += cw + GAP;
    });
    bg.style.clipPath = `path("${path}")`;
    page.crew.dirty();
    page.geo = { availW, availH, colRects };
    page.backdrop.copyGlow();
  };
}
