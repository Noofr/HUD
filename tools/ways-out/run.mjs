// Tries every known way for an add-on's frame to reach something outside, in a real browser:
//   node tools/ways-out/run.mjs <chromium or edge>
// Once as the browser comes, where some must get out (else this proves nothing), and once with the arguments that the
// Windows app gives its web view (`ARGUMENTS` in crates/hud-app/src/platform/windows.rs), where none may. The page rules
// are the ones the HUD serves (`module_csp` in crates/hud-core/src/api.rs).
import { spawn } from "node:child_process";
import dgram from "node:dgram";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

const source = (path) => readFileSync(new URL(`../../crates/${path}`, import.meta.url), "utf8");
const rules = source("hud-core/src/api.rs").match(/format!\("(sandbox allow-scripts;[^"]+)"\)/)[1].replaceAll("{m}", "'self'");
const closed = source("hud-app/src/platform/windows.rs").match(/ARGUMENTS: &str = "([^"]+)"/)[1].split(" ");
const browser = process.argv[2];

const here = "127.0.0.1";   // the listeners stand for the outside; see `tryAll`

const names = [], ways = [], heard = new Set(), loaded = new Set();
const listening = (s, ...at) => new Promise((ok) => (s.listen || s.bind).call(s, ...at, ok));
// Each way has ports of its own, so whatever arrives there says which one it was.
async function way(name, page) {
  const hear = () => heard.add(name);
  const tcp = net.createServer((c) => { hear(); c.on("error", () => {}); c.destroy(); }), udp = dgram.createSocket("udp4").on("message", hear);
  await listening(tcp, 0, here);
  await listening(udp, 0, here);
  names.push(name);
  ways.push(page(`http://${here}:${tcp.address().port}/x`, `${here}:${udp.address().port}`));
}
const js = (code) => `<script>${code}</script>`;
const call = (server) => js(`const c=new RTCPeerConnection({iceServers:[${server}]});c.createDataChannel('x');c.createOffer().then(o=>c.setLocalDescription(o));`);
const stun = (udp) => call(`{urls:'stun:${udp}'}`);

await way("call", (_, udp) => stun(udp));
await way("call through a relay", (OUT) => call(`{urls:'turn:${OUT.slice(7, -2)}?transport=tcp',username:'a',credential:'b'}`));
await way("call from a frame inside", (_, udp) => `<iframe srcdoc="${stun(udp)}"></iframe>`);
await way("connect early", (OUT) => `<link rel=preconnect href='${OUT}'>`);
await way("connect early, by script", (OUT) => js(`const l=document.createElement('link');l.rel='preconnect';l.href='${OUT}';document.head.append(l)`));
await way("look up early", (OUT) => `<link rel=dns-prefetch href='${OUT}'>`);
await way("load early", (OUT) => `<link rel=prefetch href='${OUT}'><link rel=preload as=image href='${OUT}'><link rel=modulepreload href='${OUT}'>`);
await way("speculate", (OUT) => `<script type=speculationrules>{"prefetch":[{"urls":["${OUT}"],"eagerness":"immediate"}],"prerender":[{"urls":["${OUT}"],"eagerness":"immediate"}]}</script>`);
await way("icon and manifest", (OUT) => `<link rel=manifest href='${OUT}'><link rel=icon href='${OUT}'>`);
await way("fetch", (OUT) => js(`fetch('${OUT}',{mode:'no-cors'})`));
await way("beacon", (OUT) => js(`navigator.sendBeacon('${OUT}','x')`));
await way("ping", (OUT) => `<a id=a ping='${OUT}' href='#x'>x</a>${js("a.click()")}`);
await way("refresh", (OUT) => `<meta http-equiv=refresh content='0;url=${OUT}'>`);
await way("go there", (OUT) => js(`location.href='${OUT}'`));
await way("form", (OUT) => `<form id=f action='${OUT}' method=post></form>${js("f.submit()")}`);
await way("window", (OUT) => js(`open('${OUT}')`));
await way("send the whole page there", (OUT) => js(`top.location='${OUT}'`));
await way("frame", (OUT) => `<iframe src='${OUT}'></iframe><embed src='${OUT}'><object data='${OUT}'></object>`);
await way("image", (OUT) => `<img src='${OUT}'><svg><image href='${OUT}'/><use href='${OUT}#a'/></svg>`);
await way("style", (OUT) => `<style>@import '${OUT}';@font-face{font-family:q;src:url(${OUT})}body{background:url(${OUT});font-family:q}</style>x`);
await way("worker", (OUT) => js(`new Worker(URL.createObjectURL(new Blob(['fetch("${OUT}",{mode:"no-cors"});importScripts("${OUT}")'])))`));
await way("sockets", (OUT) => js(`new EventSource('${OUT}')`) + js(`new WebSocket('${OUT.replace("http", "ws")}')`));
await way("transport", (_, udp) => js(`new WebTransport('https://${udp}/')`));
await way("report", (OUT) => `<meta http-equiv=Content-Security-Policy content="img-src 'none'; report-uri ${OUT}"><img src='${OUT}'>`);
await way("media", (OUT) => `<video src='${OUT}' autoplay></video><audio src='${OUT}' autoplay></audio>`);
await way("script", (OUT) => `<script src='${OUT}'></script><script type=module>import('${OUT}')</script>`);

const site = http.createServer((req, res) => {
  const page = ways[req.url.slice(1)];
  res.setHeader("Content-Type", "text/html");
  if (req.url === "/all") return res.setHeader("Content-Security-Policy", "frame-src 'self'").end(ways.map((_, n) => `<iframe sandbox="allow-scripts" src="/${n}"></iframe>`).join(""));
  if (page) loaded.add(page);
  if (page) return res.setHeader("Content-Security-Policy", rules).end(`<!doctype html><meta charset=utf-8>${page}`);
  res.writeHead(404).end();
});
await listening(site, 0, "127.0.0.1");

async function tryAll(args) {
  heard.clear();
  loaded.clear();
  const at = `127.0.0.1:${site.address().port}`;
  // A browser never sends addresses of its own machine through a proxy. Here it must, all but the page itself.
  if (args.length) args = [...args, `--proxy-bypass-list=<-loopback>;${at}`];
  const profile = mkdtempSync(join(tmpdir(), "ways-out-"));
  const b = spawn(browser, ["--headless=new", "--no-first-run", "--disable-gpu", `--user-data-dir=${profile}`, ...args, `http://${at}/all`], { stdio: "ignore" });
  const gone = new Promise((ok) => b.on("exit", ok));
  await new Promise((ok) => setTimeout(ok, 12000));
  b.kill();
  await gone;
  try { rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch { /* the browser lets go of it later */ }
  if (loaded.size === names.length) return names.filter((n) => heard.has(n));
  console.log(`The browser asked for ${loaded.size} of ${names.length} frames${args.length ? " with the app's arguments" : ""}, so this proves nothing.`);
  process.exit(1);
}

const open = await tryAll([]), left = await tryAll(closed);
console.log(`${names.length} ways. As the browser comes, out: ${open.join(", ") || "none"}. As the app starts it, out: ${left.join(", ") || "none"}.`);
if (!open.length) console.log("Nothing got out even without the app's arguments, so this proves nothing.");
process.exit(open.length && !left.length ? 0 : 1);
