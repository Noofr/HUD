// Music: a record player for whatever plays on this machine or a paired one. It presses the player's own buttons, so there
// is no login. The cover's colours tint the whole page while something plays.
import * as THEME from "../../theme.js";
import { pickSource, nextPin } from "../../music-source.js";

const FROM = "media?from=", PEERS = 16;   // the live line takes 40 topics
const HTML = `<button class="msrc" hidden></button>
  <div class="mwash"><img class="m-wash" alt=""></div>
  <div class="deck">
    <div class="vinyl"><div class="plate"><div class="disc"><span class="lbl"></span><img class="m-art" alt=""></div></div></div>
    <div class="sleeve"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 17.5a2.5 2.5 0 1 1-2-2.45V5.8l11-2.3v11.5a2.5 2.5 0 1 1-2-2.45V7.1l-7 1.46z"/></svg><img class="m-sleeve" alt=""></div>
  </div>
  <div class="tune">
    <b class="m-title">Nothing playing</b><small class="m-artist">Play something to see it here</small>
    <div class="prog"><span class="m-pos">0:00</span><i><u class="m-bar"></u></i><span class="m-dur">0:00</span></div>
    <div class="keys">
      <button class="mb" data-media="prev" title="Previous" aria-label="Previous"><svg viewBox="0 0 24 24"><path d="M6 5h2v14H6zM20 5.5v13L9.5 12z"/></svg></button>
      <button class="mb main" data-media="toggle" title="Play / pause" aria-label="Play or pause"><svg class="ic-play" viewBox="0 0 24 24"><path d="M8 5v14l11-7z"/></svg><svg class="ic-pause" viewBox="0 0 24 24"><path d="M7 5h4v14H7zM13 5h4v14h-4z"/></svg></button>
      <button class="mb" data-media="next" title="Next" aria-label="Next"><svg viewBox="0 0 24 24"><path d="M16 5h2v14h-2zM4 5.5v13L14.5 12z"/></svg></button>
    </div>
  </div>`;
const clock = (t) => `${Math.floor(t / 60)}:${String(Math.floor(t % 60)).padStart(2, "0")}`;

export function mount(el, hud) {
  el.innerHTML = HTML;
  const $ = (s) => el.querySelector(s), flag = (cls, on) => hud.tile.classList.toggle(cls, on), has = (cls) => hud.tile.classList.contains(cls);
  const btns = [...el.querySelectorAll("[data-media]")], art = $(".m-art"), sleeve = $(".m-sleeve"), wash = $(".m-wash"), plate = $(".plate"), deck = $(".deck"), srcBtn = $(".msrc");
  const title = $(".m-title"), artist = $(".m-artist"), bar = $(".m-bar"), pos = $(".m-pos"), dur = $(".m-dur");
  let here = "", peers = [], paused = false, gone = false;
  let M = null, cur = "", pinned = null, answers = null, local = null, gotAt = 0, song = "", latest = "", artTry = 0, busy = false, swapping = false, artUrl = "";   // song: the one on the sleeve; latest: the one the player reports
  let want = null, wantUntil = 0;   // after a play/pause press: the state the user asked for, held until the player agrees (or 3 s pass)
  const timers = new Map(), urls = new Set();
  const later = (f, ms, cancel) => {
    if (gone) { cancel?.(); return; }
    const t = setTimeout(() => { timers.delete(t); f(); }, ms); timers.set(t, cancel);
    return t;
  };
  const wait = (ms) => ms && new Promise((done) => later(done, ms, done));
  const revoke = (url) => { if (urls.delete(url)) URL.revokeObjectURL(url); };

  /* ---- colour scheme from the album cover ---- */
  const { BASE, readCover, fader } = THEME, STOP = { g: null, acc: BASE.acc };
  let cover = null, coverOf = "";
  const fade = fader(hud.glow.tint, hud.calm);
  hud.glow.from({ cover: () => (art.classList.contains("on") && art.naturalWidth ? art : null), drop: () => fade.drop(), known: () => !!local });
  const recolour = () => {
    const live = !!(M && M.ok && M.open && M.title && M.playing), c = live && cover && coverOf === song ? cover : null;
    if (!live) fade.to(STOP); else if (c) fade.to(c);
    hud.glow.music(live, c);
  };

  /* ---- the cover: fetched once per song and shared by the sleeve, the record's label and the colour wash ---- */
  const home = () => { const v = plate.parentElement, out = parseFloat(getComputedStyle(v.parentElement).getPropertyValue("--out")) || 50;
    return `translateX(${Math.round(v.offsetWidth * (0.14 - out / 100))}px)`; };   // from "out of the sleeve" back to "tucked in" (keyframes cannot read CSS variables)
  const fetchArt = async () => {   // the cover as a blob URL, or "" when there is none yet
    if (gone) return "";
    const blob = await hud.blob("/api/media/art?v=" + Date.now() + (cur && cur !== here ? "&from=" + encodeURIComponent(cur) : ""));
    if (!blob || gone) return "";
    const url = URL.createObjectURL(blob); urls.add(url); return url;
  };
  async function putArt(url) {   // one cover for the sleeve, the record's label and the wash; resolves once it is ready to show
    revoke(artUrl); artUrl = url;
    await Promise.race([Promise.all([art, sleeve, wash].map((i) => { i.src = url; return i.decode().catch(() => {}); })), wait(1600)]);
  }
  async function loadArt() {
    const k = song; [art, sleeve, wash].forEach((i) => i.classList.remove("on"));
    const url = await fetchArt();
    if (gone || song !== k || swapping) { revoke(url); return; }   // the song moved on while this cover downloaded
    if (!url) { if (artTry++ < 3) later(() => { if (song && !swapping) loadArt(); }, 900); else { cover = null; coverOf = ""; fade.to(STOP); } return; }   // the cover can arrive a moment after the title
    await putArt(url);
  }
  const fetchSoon = async () => (await fetchArt()) || (await wait(700), fetchArt());   // the cover can lag the title
  const capped = (p) => new Promise((done) => {   // the sleeve is already away: wait at most 1.2 s for the cover, then come in plain ("" = no cover yet; loadArt retries)
    let late = false; const end = () => { late = true; done(""); }, t = later(end, 1200, end);
    p.then((url) => { if (!late) { clearTimeout(t); timers.delete(t); done(url); } else revoke(url); }); });
  const tune = (m) => { title.textContent = title.title = m.title; artist.textContent = m.artist || m.album || ""; artist.title = ""; artist.classList.remove("why"); };
  /* A song change swaps the whole sleeve: the record tucks in, the sleeve leaves to the left, a sleeve already wearing
     the new cover comes in from behind on the right, and a playing record slides back out. */
  async function newRecord(first) {
    artTry = 0;
    if (first || hud.calm) { await loadArt(); return; }   // nothing to swap out, or reduced motion: change in place
    swapping = true; flag("swap", true); const HOME = home(), getting = fetchSoon();   // the cover downloads while the old sleeve leaves
    try {
      if (has("playing")) await plate.animate([{ transform: "none" }, { transform: HOME }], { duration: 380, easing: "cubic-bezier(.55,0,.85,.35)", fill: "forwards" }).finished;
      if (gone) return;
      await deck.animate([{ transform: "none", opacity: 1 }, { transform: "translateX(-45%) rotate(-3deg)", opacity: 0 }], { duration: 380, easing: "cubic-bezier(.55,0,.85,.35)", fill: "forwards" }).finished;
      if (gone) return;
      let k = song, url = await capped(getting);
      while (!gone && latest && latest !== k) { revoke(url); k = song = latest; artTry = 0; url = await capped(fetchSoon()); }   // changed again while the sleeve was away: skip straight to the newest song
      if (gone) return;
      const live = !!latest && latest === k;   // false when the music stopped while the sleeve was away
      if (live && url) { await putArt(url); if (gone) return; [art, sleeve, wash].forEach((i) => i.classList.add("on")); }
      else { revoke(url); [art, sleeve, wash].forEach((i) => i.classList.remove("on")); if (live) { artTry = 1; later(() => { if (song === k && !swapping) loadArt(); }, 900); } }   // no cover yet: the plain sleeve comes in, the cover follows
      if (live && M && M.title) tune(M);   // the words change with the sleeve, as it comes in
      await deck.animate([{ transform: "translateX(30%) scale(.92)", opacity: 0 }, { transform: "translateX(-2%) scale(1)", opacity: 1, offset: 0.78 }, { transform: "none", opacity: 1 }], { duration: 620, easing: "cubic-bezier(.16,1,.3,1)", fill: "forwards" }).finished;
      if (!gone && has("playing") && plate.getAnimations().length) await plate.animate([{ transform: HOME }, { transform: "translateX(3%)", offset: 0.8 }, { transform: "none" }], { duration: 760, easing: "cubic-bezier(.16,1,.3,1)", fill: "forwards" }).finished;
    } catch (e) {}
    if (gone) return;
    deck.getAnimations().forEach((a) => a.cancel()); plate.getAnimations().forEach((a) => a.cancel());   // every swap ends at rest: sleeve in place, record where play/pause puts it
    flag("swap", false); swapping = false;
    if (latest && latest !== song) { song = latest; newRecord(false); }   // changed again mid-swap: one more swap, straight to the newest song
  }
  art.onload = async () => {
    if (gone) return;
    [art, sleeve, wash].forEach((i) => i.classList.add("on"));
    const k = song, src = art.src; let c = null;
    try { c = await readCover(art, undefined, undefined, async (ms) => { await wait(ms); if (gone) throw new Error("Tile removed"); }); } catch (e) { if (!gone) hud.log("cover colours: " + e.message); }   // the Mac draws a just-loaded cover as nothing for a moment
    if (gone || song !== k || art.src !== src) return;
    cover = c; coverOf = c ? song : ""; hud.glow.coverChanged(); recolour();
  };
  sleeve.onload = () => sleeve.classList.add("on");

  function show(m, machine) {
    if (machine !== undefined && machine !== cur) { cur = machine; want = null; }   // another machine's player: drop the pending press
    M = m; gotAt = (m && m.heardAt) || performance.now();
    const on = !!(m && m.ok && m.open && m.title);
    if (want !== null && (!on || m.playing === want || performance.now() > wantUntil)) want = null;   // the player caught up, or gave up waiting
    const playing = on && (want !== null ? want : m.playing);
    flag("playing", playing); flag("live", playing);
    btns.forEach((b) => (b.disabled = !on));
    if (!on) {
      const why = m && !m.ok && typeof m.reason === "string" ? m.reason.split(": ") : null;   // e.g. the Mac refused to let the HUD script Spotify
      title.textContent = why ? why[0] : m && m.ok ? "Nothing playing" : "Music is off";
      artist.textContent = why ? why.slice(1).join(": ") : m && m.ok ? "Play something to see it here" : "The music service is not running";
      title.title = artist.title = why ? m.reason : ""; artist.classList.toggle("why", !!why);
      song = latest = ""; [art, sleeve, wash].forEach((i) => i.classList.remove("on"));
      bar.style.width = "0"; pos.textContent = dur.textContent = "0:00";
      return recolour();
    }
    latest = cur + "|" + m.title + "|" + m.artist;
    if (latest !== song && !swapping) { const first = !song; song = latest; newRecord(first); }
    if (!swapping) tune(m);   // mid-swap the old words stay until the new sleeve comes in
    recolour(); paint();
  }
  function paint() {
    if (!M || !M.open || !(M.duration > 0)) { bar.style.width = "0"; pos.textContent = dur.textContent = "0:00"; return; }
    const raw = (Number(M.position) || 0) + (M.playing && has("playing") ? (Number(M.age) || 0) + Math.max(0, performance.now() - gotAt) / 1000 : 0);
    const t = Math.max(0, Math.min(M.duration, Number.isFinite(raw) ? raw : 0));
    bar.style.width = (t / M.duration) * 100 + "%"; pos.textContent = clock(t); dur.textContent = clock(M.duration);
  }

  /* ---- which machine's player: this one's or a paired one's ---- */
  function render() {   // pick the source from the latest answers and show it
    const pick = pickSource({ ...answers, pinned });
    if (pinned && pick.machine !== pinned) pinned = null;   // the pinned one went away: back to automatic
    srcBtn.hidden = !peers.length; srcBtn.textContent = pick.machine || ""; srcBtn.disabled = !pick.both; srcBtn.classList.toggle("here", pick.machine === here);
    srcBtn.setAttribute("aria-label", pick.both ? `Playing on ${pick.machine}. Switch source` : `Playing on ${pick.machine}`);
    show(pick.state, pick.machine);
  }
  const last = new Map(), said = new Map(), ends = new Map();   // each paired machine's latest answer; what the line said last ("" for this machine); what stops listening to one
  function sources() {   // the machines that are there now, then the player to show
    if (!local) return;     // the local player shows first
    for (const k of [...last.keys()]) if (!peers.includes(k)) last.delete(k);
    answers = { local, peers: peers.map((n) => last.get(n)).filter(Boolean) };
    render();
  }
  function put(from, m) {   // from: a paired machine, or "" for this one; m: null when it did not answer
    const name = from || here, seen = !m || typeof m !== "object" || m.error ? { ok: false, machine: name } : m.heardAt ? m : { ...m, machine: m.machine || name, heardAt: performance.now() };
    if (from) last.set(from, seen); else local = seen;
    sources();
    return seen;
  }
  const asSaid = (from) => { if (said.has(from)) put(from, said.get(from)); else sources(); };   // the line repeats nothing that did not change
  const heard = (from) => (m) => { if (!gone) said.set(from, put(from, m)); };
  hud.on("state", (s) => {
    if (gone) return;
    here = s.machine;
    const now = (s.peers || []).filter((q) => q.online).map((q) => q.name).slice(0, PEERS);
    if (now.join() === peers.join()) return;
    peers = now;
    for (const [n, end] of ends) if (!peers.includes(n)) { end(); ends.delete(n); }
    for (const n of peers) if (!ends.has(n)) ends.set(n, hud.on(FROM + encodeURIComponent(n), heard(n)));
    sources();
  });
  hud.on("media", heard(""));

  /* ---- buttons ---- */
  async function ask(from) {
    const before = said.get(from); let m = null;
    try { m = await hud.act("/api/media" + (from ? "?from=" + encodeURIComponent(from) : ""), undefined, AbortSignal.timeout(1500)); } catch (e) {}
    if (gone || said.get(from) !== before) return;   // the line has spoken meanwhile: this answer may be older
    if (m && !m.error) put(from, m); else asSaid(from);
  }
  srcBtn.addEventListener("click", () => {
    if (gone || !answers || srcBtn.disabled) return;
    pinned = nextPin({ pick: pickSource({ ...answers, pinned }), ...answers }); render();
  });
  el.addEventListener("click", async (e) => {
    const b = e.target.closest("[data-media]"); if (!b || busy || gone) return;
    busy = true;
    if (b.dataset.media === "toggle") { want = !has("playing"); wantUntil = performance.now() + 3000; flag("playing", want); flag("live", want); }   // answer the press straight away and keep it until the player reports the same
    const from = cur && cur !== here ? cur : "", before = said.get(from); let state = null;
    try { state = (await hud.act("/api/media/" + b.dataset.media, from ? { machine: from } : {})).state; } catch (err) {}
    busy = false;
    if (gone) return;
    if (!state) { want = null; asSaid(from); } else if (said.get(from) === before) put(from, state);
    later(() => { if (!paused) ask(from); }, 700);        // a skipped track's name lands a moment later
    if (want !== null) later(sources, 3100);              // the player never did what was asked: stop showing it
    later(() => { if (!paused) asSaid(from); }, 6000);    // answers of our own only bridge the time until the line's next look
  });
  const ticking = setInterval(() => { if (!paused && has("playing")) paint(); }, 500);

  return {
    pause(on) { paused = on; if (on) { local = null; last.clear(); said.clear(); } },   // what played before the rest says nothing about now
    unmount() {
      gone = true; clearInterval(ticking); for (const [t, cancel] of timers) { clearTimeout(t); cancel?.(); } timers.clear();
      deck.getAnimations().forEach((a) => a.cancel()); plate.getAnimations().forEach((a) => a.cancel());
      art.onload = sleeve.onload = null;
      fade.stop(); hud.glow.tint(STOP); hud.glow.music(false, null); hud.glow.from(null);
      for (const url of urls) revoke(url);
    },
  };
}
