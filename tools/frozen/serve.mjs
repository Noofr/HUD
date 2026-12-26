// Serves the dashboard with made-up answers and a clock that stands still, so two versions of it can be compared
// picture by picture: `node tools/frozen/serve.mjs [port] [ui folder]`, then open /dashboard.html#<scene>.
// The scene's name takes the place of the token. `GET /asked?scene=<scene>` lists what the page has sent.
// The README's pictures are /twice#/dashboard.html#main in a window of 2940×1912, /twice#/index.html#widget (848×1424), /twice#/brain.html#brain (2400×1560) and
// /twice#/setup.html#setup-set at "Agents" (1800×1280), made small by ffmpeg -vf "split[a][b];[a]palettegen[p];[b][p]paletteuse=floyd_steinberg" -pred none
import http from "node:http";
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { NOW, scenes, usual } from "./scenes.mjs";

const port = Number(process.argv[2] || 47899), ui = path.resolve(process.argv[3] || fileURLToPath(new URL("../../ui", import.meta.url)));
const TYPES = { html: "text/html", js: "text/javascript", mjs: "text/javascript", css: "text/css", json: "application/json", png: "image/png", svg: "image/svg+xml", wasm: "application/wasm", woff2: "font/woff2" };
const TOPICS = [["state", "state", 1500], ["system", "system", 3000], ["activity", "activity", 5000], ["usage_series", "usage/series", 60000], ["git", "git", 30000], ["feed", "feed", 30000]].map(([name, p, every]) => ({ name, path: p, every }));
const asked = {}, dropped = {}, pictures = Object.keys(scenes).filter((s) => scenes[s].picture);

const modules = () => readdirSync(path.join(ui, "modules"), { withFileTypes: true }).filter((d) => d.isDirectory() && existsSync(path.join(ui, "modules", d.name, "module.json")))
  .map((d) => { const m = JSON.parse(readFileSync(path.join(ui, "modules", d.name, "module.json"), "utf8")); return { ...m, kind: m.kind === "page" ? "page" : "frame", source: "builtin", url: `/modules/${m.id}/${m.entry}`, ...(m.style ? { style: `/modules/${m.id}/${m.style}` } : {}) }; });

// Runs before the page's own scripts.
const still = (now) => `{ const RealDate = Date; window.Date = class extends RealDate { constructor(...a) { super(...(a.length ? a : [${now * 1000}])); } static now() { return ${now * 1000}; } }; }`;
const freeze = (now) => `<script>(() => {
  ${still(now)}
  const picture = ${JSON.stringify(pictures)}.includes(location.hash.slice(1)); document.documentElement.classList.toggle("picture", picture);
  let seed = 7; Math.random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  Object.defineProperty(document, "hidden", { get: () => false }); Object.defineProperty(document, "visibilityState", { get: () => "visible" });
  // Frames come from a worker's clock: a window nobody sees gets none of its own, and its timers are slowed to one a second.
  const beat = new Worker(URL.createObjectURL(new Blob(["setInterval(() => postMessage(0), 16)"]))), due = new Map(); let frames = 0;
  beat.onmessage = () => { const now = [...due.values()]; due.clear(); for (const f of now) try { f(performance.now()); } catch (e) { window.failed.push(String(e)); } };
  window.requestAnimationFrame = (f) => { due.set(++frames, f); return frames; }; window.cancelAnimationFrame = (n) => due.delete(n);
  const moving = location.hash === "#moving", real = window.matchMedia.bind(window); if (!moving) window.matchMedia = (q) => (/reduced-motion/.test(q) ? { matches: /reduce\\)/.test(q) !== picture, addEventListener() {}, addListener() {} } : real(q));
  window.pywebview = { api: new Proxy({}, { get: (_, name) => async () => (name === "get_settings" ? (await fetch("/settings", { headers: { "X-HUD-Token": location.hash.slice(1) } })).json() : name === "has_dashboard" || null) }) };   // the app around the page: it left the dashboard open
  window.failed = []; addEventListener("error", (e) => window.failed.push(String(e.message))); addEventListener("unhandledrejection", (e) => window.failed.push(String(e.reason)));
  addEventListener("DOMContentLoaded", async () => {
    const rest = (ms) => new Promise((r) => setTimeout(r, ms));
    dispatchEvent(new Event("pywebviewready"));   // the widget waits for it
    while (!window.hudBooted && !document.querySelector("#main .card, #leg-rows .row")) await rest(50);   // the widget and the Brain say nothing, they show something
    await rest(picture ? 4200 : 1200);   // the music's glow takes its time to come
    for (const s of (await (await fetch("/clicks" , { headers: { "X-HUD-Token": location.hash.slice(1) } })).json())) { const e = document.querySelector(s); if (e) e.click(); else window.failed.push("nothing to click at " + s); await rest(500); }
    await rest(800);
    if (moving) {   // nothing to look at: errors in what moves, and whether it does
      const crew = document.getElementById("crew"), drawn = () => crew.getContext("2d").getImageData(0, 0, crew.width, crew.height).data.reduce((h, v, i) => (v ? (h * 31 + i) % 1e9 : h), 0);
      await rest(1500); const before = drawn(); await rest(1500);
      if (!before || drawn() === before) window.failed.push("the crew stands still");
      await window.hudMorph("widget"); await rest(400); await window.hudMorph("dash"); await rest(900);
      if (window.hudMode() !== "dash" || document.body.className) window.failed.push("not open again: " + document.body.className);
    }
    for (const e of document.querySelectorAll("#mods > *")) { const r = e.getBoundingClientRect(); if (r.bottom > innerHeight || r.right > innerWidth) window.failed.push("outside the window: " + e.className); }
    dispatchEvent(new Event("resize")); await rest(200);   // the glow is copied into the tiles again, now that it is drawn
    window.frozen = true; document.documentElement.dataset.frozen = JSON.stringify(window.failed);
  });
})();</script>
<style>*, *::before, *::after { transition: none !important; animation: none !important; caret-color: transparent !important; } html:not(.picture) :is(#crew, #logo) { visibility: hidden !important; } #mods > * { opacity: 1 !important; } html:not(.embed) { background: #20242c !important; } html.picture:not(.embed) { background: #1d212c !important; }</style>`;

http.createServer((req, res) => {
  const url = new URL(req.url, "http://x"), name = req.headers["x-hud-token"] || url.searchParams.get("scene") || url.searchParams.get("t") || "usual", scene = scenes[name] || {};
  const json = (v, code = 200) => { res.writeHead(code, { "Content-Type": "application/json", "Cache-Control": "no-store" }); res.end(JSON.stringify(v)); };
  const answers = { ...usual.answers, ...scene.answers };
  if (req.method === "POST") {
    let body = "";
    req.on("data", (d) => { body += d; }).on("end", () => { if (url.pathname !== "/api/log") (asked[name] ??= []).push([url.pathname, body ? JSON.parse(body) : null]); if (scene.replies && url.pathname in scene.replies) return json(scene.replies[url.pathname]); json(scene.refuse ? { ok: false } : { ok: true, rev: 2, was: 1, ...(url.pathname === "/api/setup/code" ? { code: "claude-hud|desk|100.64.0.1|47822|demo-secret-key-0123456789|new" } : {}), ...(url.pathname.startsWith("/api/media/") ? { state: { ...answers.media, playing: !answers.media.playing } } : {}) }); });
    return;
  }
  if (url.pathname === "/asked") return json(asked[name] || []);
  if (url.pathname === "/clicks") return json(scene.click || []);
  if (url.pathname === "/settings") return json({ view: "dashboard", ...scene.settings });
  if (url.pathname === "/api/media/art" && scene.cover) { res.writeHead(200, { "Content-Type": "image/svg+xml" }); return res.end(scene.cover); }
  if (url.pathname === "/api/live") {
    if (dropped[name]) return json({ error: "gone" }, 503);
    res.writeHead(200, { "Content-Type": "application/x-ndjson", "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff" });
    for (const t of url.searchParams.getAll("topic")) res.write(JSON.stringify(t in answers ? { t, v: answers[t] } : { t, s: 503, v: null }) + "\n");
    if (scene.drop) setTimeout(() => { dropped[name] = true; res.destroy(); }, 900);
    if (scene.later) setTimeout(() => { for (const [t, v] of Object.entries(scene.later)) res.write(JSON.stringify({ t, v }) + "\n"); }, 900);
    return;
  }
  if (url.pathname === "/api/modules") return json({ modules: modules(), topics: TOPICS });
  if (url.pathname === "/api/layout") return json({ layout: scene.layout || usual.layout, sync: true, widget_sections: [], rev: 1, waiting: [] });
  if (url.pathname.startsWith("/api/")) { const t = url.pathname.slice(5) + (url.searchParams.has("have") ? "" : url.search); return t in answers ? json(answers[t]) : json({ error: "not found" }, 404); }
  if (url.pathname === "/brain.html" && !url.searchParams.has("real")) { res.writeHead(200, { "Content-Type": "text/html" }); return res.end(`<body style='background:#345'><script>if (${JSON.stringify(pictures)}.includes(location.hash.slice(1))) location.replace("?real&" + location.search.slice(1) + location.hash)</script>`); }
  if (url.pathname === "/twice") { res.writeHead(200, { "Content-Type": "text/html" }); return res.end(`<body style="margin:0"><iframe style="width:50vw;height:50vh;border:0;transform:scale(2);transform-origin:0 0"></iframe><script>document.querySelector("iframe").src = decodeURIComponent(location.hash.slice(1))</script>`); }
  const file = path.join(ui, path.normalize(url.pathname));
  if (!file.startsWith(ui + path.sep) || !existsSync(file)) return json({ error: "not found" }, 404);
  let body = readFileSync(file);
  if (["/dashboard.html", "/index.html", "/brain.html"].includes(url.pathname)) body = String(body).replace("<head>", "<head>" + freeze(NOW));
  else if (file.endsWith(".html")) body = `<script>${still(NOW)}</script>` + body;
  res.writeHead(200, { "Content-Type": TYPES[path.extname(file).slice(1)] || "application/octet-stream", "Cache-Control": "no-store", ...(url.pathname.startsWith("/modules/") ? { "Access-Control-Allow-Origin": "*" } : {}) });
  res.end(body);
}).listen(port, "127.0.0.1", () => console.log(`http://127.0.0.1:${port}/dashboard.html#${Object.keys(scenes).join(" #")}`));
