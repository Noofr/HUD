// Small helpers every module of the page may use.
export const esc = (v) => String(v ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));

/** How long ago, in words. */
export const ago = (ts, now) => { const d = Math.max(0, now - ts); if (d < 90) return "now"; if (d < 3600) return Math.round(d / 60) + " min ago"; if (d < 86400) return Math.round(d / 3600) + " h ago"; if (d < 172800) return "yesterday";
  const t = new Date(ts * 1000); return d < 6 * 86400 ? t.toLocaleDateString([], { weekday: "short" }) : t.toLocaleDateString([], { day: "numeric", month: "short" }); };

/** Fills a list only when it changed, so nothing flickers and nothing under the pointer is replaced. */
export const setRows = (box, html) => { if (box._sig !== html) { box._sig = html; box.innerHTML = html; [...box.children].forEach((r, i) => r.style.setProperty("--i", i)); } };

/** Today here, as YYYY-MM-DD. */
export const todayISO = () => { const d = new Date(); return new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10); };
export const fmtDue = (iso) => new Date(iso + "T00:00:00").toLocaleDateString([], { day: "numeric", month: "short" });
