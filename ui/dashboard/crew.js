/* Little caretakers that look after the modules. No ropes, no gear, no physics: they simply walk around the OUTLINE
   of a module (top, sides and underside, feet always on the edge, body in the gap) and hop across the gap to the
   next module. Modules are solid to them: nothing of theirs is ever drawn over a module.
   They come in from beyond the screen edge and leave the same way as helpers start and finish.
   How they look is in crew-figure.js. */
import { createRest } from "../crew-rest.js";
import { GAP, crewOf, drawFigure } from "../crew-figure.js";

const RAD = 18;
const NORMAL = { top: [0, -1], right: [1, 0], bottom: [0, 1], left: [-1, 0] };
const FACING = { top: "bottom", bottom: "top", left: "right", right: "left" };

const rnd = (a, b) => a + Math.random() * (b - a);
const pick = (a) => a[(Math.random() * a.length) | 0];
const clampN = (v, a, b) => Math.max(a, Math.min(b, v));

/* a module's outline as one loop, clockwise from the left end of its top edge; a position on it is a distance along the loop */
export const loopLen = (b) => 2 * (b.w - 2 * b.r) + 2 * (b.h - 2 * b.r) + 2 * Math.PI * b.r;
export function onLoop(b, s) {
  const Ln = loopLen(b), q = (Math.PI * b.r) / 2, a = b.w - 2 * b.r, c = b.h - 2 * b.r; s = ((s % Ln) + Ln) % Ln;
  const arc = (ox, oy, t0, u) => { const t = t0 + (u / q) * (Math.PI / 2); return { x: ox + b.r * Math.cos(t), y: oy + b.r * Math.sin(t), nx: Math.cos(t), ny: Math.sin(t) }; };
  if (s < a) return { x: b.x + b.r + s, y: b.y, nx: 0, ny: -1 }; s -= a;
  if (s < q) return arc(b.x + b.w - b.r, b.y + b.r, -Math.PI / 2, s); s -= q;
  if (s < c) return { x: b.x + b.w, y: b.y + b.r + s, nx: 1, ny: 0 }; s -= c;
  if (s < q) return arc(b.x + b.w - b.r, b.y + b.h - b.r, 0, s); s -= q;
  if (s < a) return { x: b.x + b.w - b.r - s, y: b.y + b.h, nx: 0, ny: 1 }; s -= a;
  if (s < q) return arc(b.x + b.r, b.y + b.h - b.r, Math.PI / 2, s); s -= q;
  if (s < c) return { x: b.x, y: b.y + b.h - b.r - s, nx: -1, ny: 0 }; s -= c;
  return arc(b.x + b.r, b.y + b.r, Math.PI, s);
}
// the loop distance of a spot on one side (v is the x for top/bottom, the y for left/right)
export function loopAt(b, side, v) {
  const q = (Math.PI * b.r) / 2, a = b.w - 2 * b.r, c = b.h - 2 * b.r;
  return side === "top" ? v - (b.x + b.r) : side === "right" ? a + q + v - (b.y + b.r) : side === "bottom" ? a + 2 * q + c + (b.x + b.w - b.r - v) : 2 * a + 3 * q + c + (b.y + b.h - b.r - v);
}

export function createCrew(page) {
  const { el, calm, GAP, PAD, hudLog, settingsWatch } = page;
  const crew = document.getElementById("crew"), cx = crew.getContext("2d"), crewBtn = document.getElementById("crewBtn");
  function sizeCrew() { const d = devicePixelRatio || 1; crew.width = innerWidth * d; crew.height = innerHeight * d; cx.setTransform(d, 0, 0, d, 0, 0); }
  addEventListener("resize", sizeCrew); crew.addEventListener("contextrestored", () => { hudLog("crew canvas context restored"); sizeCrew(); }); sizeCrew();

  const box = (id) => { const s = el[id].style, w = parseFloat(s.width), h = parseFloat(s.height); return { id, x: parseFloat(s.left), y: parseFloat(s.top), w, h, r: Math.min(RAD, w / 2, h / 2) }; };
  const needOpen = () => { const c = el.need?.classList; return !!c && !c.contains("clear") && !c.contains("idle"); };   // a request is waiting (not just sessions running)

  // where two modules face each other across a gap, a caretaker can hop over
  function links(id) {
    const A = box(id), out = [], near = (v) => Math.abs(v - GAP) < 3;
    for (const o of Object.keys(el)) { if (o === id) continue; const B = box(o), m = Math.max(A.r, B.r) + 12;
      const ylo = Math.max(A.y, B.y) + m, yhi = Math.min(A.y + A.h, B.y + B.h) - m, xlo = Math.max(A.x, B.x) + m, xhi = Math.min(A.x + A.w, B.x + B.w) - m;
      if (near(B.x - (A.x + A.w)) && yhi > ylo) out.push({ to: o, side: "right", lo: ylo, hi: yhi });
      if (near(A.x - (B.x + B.w)) && yhi > ylo) out.push({ to: o, side: "left", lo: ylo, hi: yhi });
      if (near(B.y - (A.y + A.h)) && xhi > xlo) out.push({ to: o, side: "bottom", lo: xlo, hi: xhi });
      if (near(A.y - (B.y + B.h)) && xhi > xlo) out.push({ to: o, side: "top", lo: xlo, hi: xhi }); }
    return out;
  }
  // sides of a module that face the edge of the screen: the way in and out
  function exits(id) {
    const b = box(id), m = b.r + 12, out = [];
    if (b.x <= PAD + 2 && b.h > 2 * m) out.push({ side: "left", lo: b.y + m, hi: b.y + b.h - m });
    if (b.x + b.w >= innerWidth - PAD - 2 && b.h > 2 * m) out.push({ side: "right", lo: b.y + m, hi: b.y + b.h - m });
    if (b.y <= PAD + 2 && b.w > 2 * m) out.push({ side: "top", lo: b.x + m, hi: b.x + b.w - m });
    if (b.y + b.h >= innerHeight - PAD - 2 && b.w > 2 * m) out.push({ side: "bottom", lo: b.x + m, hi: b.x + b.w - m });
    return out;
  }
  // first hop of the shortest route from one module to the nearest one that passes the test
  function routeTo(from, ok) {
    const seen = new Set([from]), queue = links(from).map((l) => [l, l.to]);
    while (queue.length) { const [first, at] = queue.shift(); if (seen.has(at)) continue; seen.add(at); if (ok(at)) return first; for (const l of links(at)) if (!seen.has(l.to)) queue.push([first, l.to]); }
    return null;
  }

  const bits = [];
  const puff = (x, y, nx, ny, col, n) => { for (let i = 0; i < n; i++) bits.push({ x, y, vx: nx * rnd(6, 22) + rnd(-12, 12), vy: ny * rnd(6, 22) + rnd(-12, 12), life: 1, col, size: rnd(1, 2.2) }); };

  /* Dust: specks settle on module outlines over time. Cleaning them up is the crew's day job, and a module with
     none left is a reason to move on to a dirtier one. */
  const specks = [];
  const dustOn = (id) => specks.filter((d) => d.id === id);
  function settleDust(n = 1) { for (let i = 0; i < n && specks.length < 30; i++) specks.push({ id: pick(Object.keys(el)), u: Math.random(), kind: Math.random() < 0.5 ? "sweep" : "wipe" }); }

  class Mate {
    constructor(agent, o = {}) {
      Object.assign(this, { at: null, s: 0, agent: agent || "claude", P: 1.5, guard: false, dir: 1, job: null, dest: null, wait: rnd(0.3, 1.2), step: 0, blink: 0, look: 0, hop: 0, hopV: 0, clock: rnd(0, 9), fly: null, gone: false, leaving: false, think: null,
        pace: rnd(0.8, 1.25), energy: rnd(0.45, 1), tire: rnd(0.011, 0.02), lonely: rnd(0, 0.6), miss: rnd(0.018, 0.032), bed: pick(Object.keys(el)) }, o);
      this.hw = 7 * this.P; this.h = 9 * this.P; this.arrive();
    }
    spot() {
      if (this.fly) { const f = this.fly, e = f.k * f.k * (3 - 2 * f.k), ang = f.a0 + f.turn * e, h2 = this.h / 2, mx = f.x0 + (f.x1 - f.x0) * e, my = f.y0 + (f.y1 - f.y0) * e;   // the body's middle travels straight across while it rotates about it
        let tuck = 1; if (f.turn) { const d = h2 + (f.span - this.h) * e, room = Math.min(d, f.span - d) - 0.6, reach = this.hw * Math.abs(Math.sin(f.turn * e)) + h2 * Math.abs(Math.cos(f.turn * e)); tuck = Math.min(1, room / reach); }
        return { x: mx - Math.sin(ang) * h2, y: my + Math.cos(ang) * h2, ang, nx: 0, ny: 0, mx, my, tuck }; }
      const p = onLoop(box(this.at), this.s); p.ang = Math.atan2(p.nx, -p.ny); return p;
    }
    // walk round the outline to a spot, the short way; true once there
    walkTo(target, speed, dt) {
      const Ln = loopLen(box(this.at)); let d = (((target - this.s) % Ln) + Ln) % Ln; if (d > Ln / 2) d -= Ln; const st = speed * this.pace * dt; this.step += speed * dt;
      if (Math.abs(d) <= st) { this.s = target; return true; } this.dir = Math.sign(d); this.s += this.dir * st; return false;
    }
    gapTo(target) { const Ln = loopLen(box(this.at)); let d = (((target - this.s) % Ln) + Ln) % Ln; if (d > Ln / 2) d -= Ln; return d; }
    // a jump to a spot whose outward direction is n: the body turns in the air so the feet come round to land first
    leap(x1, y1, n, turn, dur, then) { const p = this.spot(), h2 = this.h / 2; this.fly = { x0: p.x + p.nx * h2, y0: p.y + p.ny * h2, x1: x1 + n[0] * h2, y1: y1 + n[1] * h2, a0: p.ang, turn, span: Math.hypot(x1 - p.x, y1 - p.y), k: 0, dur, then }; }
    arrive() {
      const ways = Object.keys(el).flatMap((id) => exits(id).map((e) => ({ id, ...e })));
      if (!ways.length) { this.at = null; this.gone = true; return; }
      const w = pick(ways), b = box(w.id), v = rnd(w.lo, w.hi), n = NORMAL[w.side], sp = loopAt(b, w.side, v), q = onLoop(b, sp), h2 = this.h / 2;
      this.at = w.id; this.s = sp; this.dir = Math.random() < 0.5 ? 1 : -1;
      this.fly = { x0: q.x + n[0] * (70 + h2), y0: q.y + n[1] * (70 + h2), x1: q.x + n[0] * h2, y1: q.y + n[1] * h2, a0: Math.atan2(n[0], -n[1]), turn: 0, k: 0, dur: 0.45, then: () => { this.hopV = 40; puff(q.x, q.y, n[0], n[1], "#8d8880", 3); } };
    }
    leave() { this.leaving = true; this.job = null; this.dest = null; this.wait = 0; }
    say(txt, t = 1.5) { this.think = { txt, t }; }
    hopVia(link) { this.job = { type: "go", link, v: rnd(link.lo, link.hi) }; }
    headFor(id, then, why) { if (why) this.say(why); this.dest = { id, then }; const l = routeTo(this.at, (m) => m === id); if (l) this.hopVia(l); else this.dest = null; }
    free() { return !this.fly && !this.leaving && !this.dest && (!this.job || ["clean", "rest", "stretch"].includes(this.job.type)); }

    /* ---- what to do next, and why ---- */
    choose() {
      if (this.leaving) { const out = exits(this.at);
        if (out.length && this.hide) { const b = box(this.at), q = this.spot();   // sent away: the closest spot on an outer edge
          const best = out.map((e) => { const v = clampN(e.side === "top" || e.side === "bottom" ? q.x : q.y, e.lo, e.hi); return { side: e.side, v, far: Math.abs(this.gapTo(loopAt(b, e.side, v))) }; }).sort((a1, a2) => a1.far - a2.far)[0];
          this.job = { type: "exit", side: best.side, v: best.v }; return; }
        if (out.length) { const e = pick(out); this.job = { type: "exit", side: e.side, v: rnd(e.lo, e.hi) }; return; }
        const l = routeTo(this.at, (id) => exits(id).length > 0); if (l) return this.hopVia(l); this.gone = true; return; }
      if (this.guard && needOpen()) { this.dest = null; if (this.at !== "need") return this.headFor("need", null, "!"); this.job = { type: "post" }; return; }   // someone has to flag the request
      if (this.dest) { if (this.at === this.dest.id) { const then = this.dest.then; this.dest = null; if (then) { this.job = then; return; } } else { const l = routeTo(this.at, (m) => m === this.dest.id); if (l) return this.hopVia(l); this.dest = null; } }
      if (this.energy < 0.18 || crewRest.drowsy()) {                                               // tired, or nothing going on: go and nap on the favourite module
        if (!el[this.bed]) this.bed = pick(Object.keys(el));
        const nap = () => { const b = box(this.bed); return { type: "sleep", t: rnd(8, 13), s: loopAt(b, "top", rnd(b.x + b.r + 12, b.x + b.w - b.r - 12)) }; };
        if (this.at !== this.bed) return this.headFor(this.bed, nap(), "z"); this.job = nap(); return; }
      if (this.lonely > 1) {                                                                       // fancy a chat: go and find someone
        const who = pick(mates.filter((m) => m !== this && m.at && m.free())); this.lonely = 0.5;
        if (who) { this.say("…"); this.job = { type: "visit", who, t: 0 }; return; } }
      const here = dustOn(this.at);
      if (here.length) { const Ln = loopLen(box(this.at)); here.sort((p1, p2) => Math.abs(this.gapTo(p1.u * Ln)) - Math.abs(this.gapTo(p2.u * Ln))); this.job = { type: "clean", speck: here[0], t: rnd(0.8, 1.6) }; return; }   // dust here: deal with the nearest speck
      const dirty = Object.keys(el).map((id) => [id, dustOn(id).length]).filter((q) => q[1] > 0).sort((p1, p2) => p2[1] - p1[1]);
      if (dirty.length && Math.random() < 0.8) return this.headFor(dirty[0][0], null, "✓");        // this one is spotless: move on to the dustiest
      if (Math.random() < 0.6) this.job = { type: "rest", t: rnd(2, 5) }; else { this.job = { type: "stretch", t: rnd(0.8, 1.6) }; this.hopV = 55; }
    }
    update(dt) {
      if (this.gone) return;
      this.clock += dt; this.blink -= dt; if (this.blink < -rnd(2.5, 5)) this.blink = 0.12;
      if (this.think && (this.think.t -= dt) <= 0) this.think = null;
      if (this.hopV || this.hop > 0) { this.hop += this.hopV * dt; this.hopV -= 380 * dt; if (this.hop <= 0) { this.hop = 0; this.hopV = 0; } }
      if (this.fly) { const f = this.fly; f.k = Math.min(1, f.k + dt / f.dur); if (f.k >= 1) { this.fly = null; f.then(); } return; }
      const j = this.job, asleep = j && j.type === "sleep" && j.down;
      if (!asleep) { this.energy = Math.max(0, this.energy - this.tire * dt); this.lonely += this.miss * dt; }
      if (!j) { this.wait -= dt; if (Math.random() < dt) this.look = pick([-1, 0, 1]); if (this.wait <= 0) this.choose(); return; }
      if ((this.leaving && !["go", "exit"].includes(j.type)) || (!this.leaving && this.guard && needOpen() && !["go", "post"].includes(j.type))) { this.job = null; this.wait = 0; return; }
      const done = (w) => { this.job = null; this.wait = w ?? rnd(0.4, 1.8); this.look = 0; }, p = this.spot(), A = box(this.at);
      if (j.type === "clean") {
        if (!specks.includes(j.speck)) return done(0.2);                                           // someone else got to it
        if (!j.there) { j.there = this.walkTo(j.speck.u * loopLen(A), 46, dt); return; }
        j.t -= dt; if (j.speck.kind === "sweep" && Math.random() < dt * 10) puff(p.x + p.nx * 2, p.y + p.ny * 2, p.nx, p.ny, "#8d8880", 1);
        if (j.t <= 0) { specks.splice(specks.indexOf(j.speck), 1); if (j.speck.kind === "wipe") puff(p.x + p.nx * 4, p.y + p.ny * 4, p.nx, p.ny, "#FFE9B0", 4); done(rnd(0.2, 1)); } }
      else if (j.type === "rest" || j.type === "stretch") { j.t -= dt; if (j.t <= 0) done(0.3); }
      else if (j.type === "sleep") {
        if (!j.down) { if (this.at !== this.bed || this.walkTo(j.s, 40, dt)) { j.down = true; j.z = 0.4; } return; }
        j.t -= dt; j.z -= dt; if (j.z <= 0 && !crewRest.drowsy()) { j.z = rnd(1, 1.6); bits.push({ x: p.x + p.nx * (this.h + 2) - 3, y: p.y + p.ny * (this.h + 2) + 3, vx: -p.ny * 7 + rnd(-2, 2), vy: p.nx * 7 + rnd(-2, 2), life: 1, slow: true, txt: "z", size: rnd(7, 9) }); }
        if (j.t <= 0 && !crewRest.drowsy()) { this.energy = 1; this.bed = Math.random() < 0.3 ? pick(Object.keys(el)) : this.bed; this.hopV = 55; done(0.6); } }
      else if (j.type === "post") { if (!needOpen()) return done(0.4); const nb = box("need"); if (this.walkTo(loopAt(nb, "top", nb.x + Math.max(nb.r, nb.w * 0.82 - 40 * mates.filter((m) => m.guard).indexOf(this))), 110, dt)) { j.there = true; if (Math.random() < dt * 1.8 && this.hop <= 0.01) this.hopV = 58; } }
      else if (j.type === "visit") {                                                               // go to wherever they are now, walk up, and say hello
        const w = j.who; j.t += dt; if (w.gone || w.leaving || !w.at || j.t > 40) return done(0.3);
        if (w.at !== this.at) { if (w.fly) return; const l = routeTo(this.at, (m) => m === w.at); if (!l) return done(0.3); const keep = j; this.hopVia(l); this.job.back = keep; return; }
        const side = this.gapTo(w.s) > 0 ? -1 : 1, near = w.s + side * (this.hw + w.hw + 5);
        if (this.walkTo(near, 70, dt)) { if (!w.free()) return done(0.3); const t = rnd(3.5, 6); this.dir = -side; w.dir = side; this.job = { type: "chat", t, lead: true }; w.job = { type: "chat", t, lead: false }; this.lonely = 0; w.lonely = Math.min(w.lonely, 0.2); } }
      else if (j.type === "chat") { j.t -= dt; const mine = Math.floor(this.clock / 0.9) % 2 === (j.lead ? 0 : 1); if (mine && !this.think) { this.say(pick(["…", "?", "!", "♪"]), 0.8); if (this.hop <= 0.01) this.hopV = 34; } if (j.t <= 0) done(0.5); }
      else if (j.type === "go") {                                                                 // jog round to where the next module faces this one, then jump across
        if (!el[j.link.to] || !links(this.at).some((l) => l.to === j.link.to && l.side === j.link.side && j.v >= l.lo && j.v <= l.hi)) return done(0.2);   // the layout changed: think again
        if (this.walkTo(loopAt(A, j.link.side, j.v), this.hide ? 190 : 115, dt)) { const B = box(j.link.to), s2 = loopAt(B, FACING[j.link.side], j.v), q = onLoop(B, s2), back = j.back;
          this.leap(q.x, q.y, [q.nx, q.ny], Math.PI * (this.dir > 0 ? 1 : -1), 0.36, () => { if (!el[j.link.to]) { this.job = null; return this.arrive(); }   // removed while they were in the air
            this.at = j.link.to; this.s = s2; this.hopV = 26; this.job = back || null; this.wait = back ? 0 : rnd(0.05, 0.3); }); } }
      else if (j.type === "exit") { if (this.walkTo(loopAt(A, j.side, j.v), this.hide ? 190 : 115, dt)) { const n = NORMAL[j.side], q = this.spot(); this.leap(q.x + n[0] * 70, q.y + n[1] * 70, n, 0, 0.4, () => (this.gone = true)); } }
    }
    draw() {
      if (this.gone) return;
      const p = this.spot(), P = this.P, j = this.job || {}, flying = !!this.fly, hop = flying ? 0 : Math.min(this.hop, Math.max(0, GAP - this.h)), asleep = j.type === "sleep" && j.down, low = asleep || j.type === "rest";
      const scrub = j.type === "clean" && j.there, breathe = asleep ? Math.sin(this.clock * 2.2) * 0.04 : 0;
      cx.save(); if (flying) { cx.translate(p.mx, p.my); cx.rotate(p.ang); cx.scale((this.dir < 0 ? -1 : 1) * p.tuck, p.tuck); cx.translate(0, this.h / 2); }
      else { cx.translate(p.x + p.nx * hop, p.y + p.ny * hop); cx.rotate(p.ang); cx.scale((this.dir < 0 ? -1 : 1) * (1 + breathe), 1 - breathe); }
      const moving = (j.type === "clean" && !j.there) || j.type === "go" || j.type === "exit" || j.type === "visit" || (j.type === "post" && !j.there) || (j.type === "sleep" && !j.down);
      const lift = !!(moving && Math.floor(this.step / 5) % 2);
      const wide = (j.type === "post" && j.there) || flying;
      const eyes = wide ? "wide" : asleep ? "shut" : this.blink > 0 ? "blink" : "open";
      drawFigure(cx, this.agent, P, { flying, low, moving, lift, look: j.type === "chat" ? 1 : this.look * this.dir, eyes });
      const ox = -7 * P, oy = -9 * P + (low ? P : 0), px = (x, y, col, w = 1, h = 1) => { cx.fillStyle = col; cx.fillRect(ox + x * P, oy + y * P, w * P + 0.15, h * P + 0.15); };
      if (scrub && j.speck.kind === "sweep") { const sw = Math.round(Math.sin(this.clock * 9)); px(14, 3, "#b89466"); px(14, 4, "#b89466"); px(15 + sw, 5, "#b89466"); px(15 + sw, 6, "#b89466"); px(14 + sw, 7, "#E3B64F", 3, 2); }   // a short broom
      if (scrub && j.speck.kind === "wipe") { const sw = Math.round(Math.sin(this.clock * 11) * 1.5); px(14, 5, "#a8a29e"); px(14 + (sw > 0 ? 1 : 0), 6, "#a8a29e"); px(14 + sw, 7, "#f3f1ed", 3, 2); }                                // a cloth
      cx.restore();
      const note = j.type === "post" && j.there ? "!" : this.think && !flying ? this.think.txt : null;   // a tiny thought, kept inside the gap
      if (note) { const d = this.h + 4.5, beside = d + 4 > GAP;
        const out = beside ? Math.min(this.h - 4 + hop, GAP - 4.5) : d + hop, along = beside ? (this.hw + 6) * (this.dir < 0 ? -1 : 1) : 0;
        const bx = p.x + p.nx * out - p.ny * along, by = p.y + p.ny * out + p.nx * along, hot = note === "!";
        cx.fillStyle = hot ? (page.accent || "#E07F5F") : "rgba(243,241,237,.92)"; cx.beginPath(); cx.roundRect(bx - 4.5, by - 4, 9, 8, 2.5); cx.fill();
        cx.fillStyle = "#1c0d07"; cx.font = "bold 7px Segoe UI"; cx.textAlign = "center"; cx.textBaseline = "middle"; cx.fillText(note, bx, by + (note === "…" ? -1.5 : 0.5)); cx.textBaseline = "alphabetic"; }
    }
  }

  /* Who is out says crewOf in crew-figure.js: one per open session, a smaller one per helper at work. Helpers come and go: when one starts, its caretaker
     hops in from beyond the screen edge; when it finishes, it walks to an outer edge and hops out. */
  const mates = [], bench = [], coming = new Map();   // bench: caretakers waiting off-screen while the crew is switched off
  let crewOn = true;   // the HUD's "buddies" setting, shared with the widget
  const hire = (agent, o) => (crewOn ? mates.push(new Mate(agent, o)) : bench.push({ agent, o }));
  function setCrew(on, quiet) {
    hudLog(`crew ${on ? "on" : "off"} (was ${crewOn ? "on" : "off"}), out ${mates.length}, waiting ${bench.length}`);
    if (crewOn === on) return;
    crewOn = on; if (!quiet) { settingsWatch.editing(); try { page.py() && page.py().save_settings({ buddies: on }); } catch (e) {} }
    crewBtn.textContent = on ? "Hide crew" : "Show crew";
    if (!on) for (const m of mates) { if (!m.leaving) { m.hide = true; m.leave(); } else if (!m.ended) m.hide = true; }
    else {
      const list = bench.splice(0), step = list.length > 1 ? Math.min(240, Math.floor(2850 / (list.length - 1))) : 0;
      list.forEach((b, i) => { coming.set(b.o.key, b); setTimeout(() => { const cur = coming.get(b.o.key); coming.delete(b.o.key); if (!cur) return; if (crewOn && !mates.some((m) => m.key === cur.o.key && !m.ended)) hire(cur.agent, cur.o); else if (!crewOn) bench.push(cur); }, 150 + i * step); });
    }
  }
  let crewPress = 0;
  crewBtn.onclick = () => { const t = performance.now(); if (t - crewPress < 350) return; crewPress = t; setCrew(!crewOn); }; crewBtn.textContent = crewOn ? "Hide crew" : "Show crew";

  function repairCrew() {
    const ids = Object.keys(el);
    if (!ids.length) return;
    for (let i = specks.length - 1; i >= 0; i--) if (!el[specks[i].id]) specks.splice(i, 1);
    for (const m of mates) {
      if (m.bed && !el[m.bed]) m.bed = pick(ids);
      if (m.dest && !el[m.dest.id]) m.dest = null;
      if (m.at && !el[m.at]) {
        m.fly = null; m.job = null; m.dest = null;
        m.arrive();
      }
    }
  }

  function syncCrew(st) {
    if (calm) return;
    crewRest.seen(st);
    const want = crewOf(st);
    for (const m of mates) {
      const w = want.get(m.key);
      if (w) { m.guard = w.guard; m.agent = w.agent; if (m.P !== w.P) { m.P = w.P; m.hw = 7 * w.P; m.h = 9 * w.P; } }
      else if (!m.ended) { m.ended = true; m.hide = false; if (!m.leaving) m.leave(); }
    }
    for (let i = bench.length - 1; i >= 0; i--) {
      const w = want.get(bench[i].o.key);
      if (!w) bench.splice(i, 1);
      else { bench[i].agent = w.agent; bench[i].o.P = w.P; bench[i].o.guard = w.guard; }
    }
    for (const [key, b] of coming) {
      const w = want.get(key);
      if (!w) coming.delete(key);
      else { b.agent = w.agent; b.o.P = w.P; b.o.guard = w.guard; }
    }
    const have = new Set([...mates.filter((m) => !m.ended).map((m) => m.key), ...bench.map((b) => b.o.key), ...coming.keys()]);
    for (const [key, w] of want) if (!have.has(key)) hire(w.agent, { key, P: w.P, guard: w.guard });
  }

  let crewT = performance.now(), dustT = 1, crewDirty = true, crewAsleep = false, crewDoze = 0, crewShown = false;
  let dusted = false;
  function crewFrame(now) {
    if (page.paused) { crewAsleep = true; return; }   // folded away or covered: the loop stops with its last picture until it wakes
    if (now - crewT < 30) { requestAnimationFrame(crewFrame); return; }   // ~30 fps is plenty for pixel buddies
    const dt = Math.min(0.033, Math.max(0.001, (now - crewT) / 1000)); crewT = now;
    // Set the scale every frame: a lost-and-restored 2D context (GPU/display reset after hours) resets it to 1, and the
    // crew would then draw at 2/3 size and leave trails past 2/3 of the screen that are never cleared.
    cx.setTransform(1, 0, 0, 1, 0, 0); cx.clearRect(0, 0, crew.width, crew.height);
    const k = crew.width / Math.max(1, innerWidth); cx.setTransform(k, 0, 0, k, 0, 0);
    if (page.mode === "dash" && !page.flying && !page.drag && !page.paused && !page.editing) {
      const about = crewOn || mates.length > 0;
      if (!dusted) { dusted = true; settleDust(18); }   // now that the tiles have their places
      dustT -= dt; if (dustT <= 0) { dustT = rnd(2.6, 5); if (about) settleDust(); }
      for (let i = specks.length - 1; about && i >= 0; i--) { const d = specks[i]; if (!el[d.id]) { specks.splice(i, 1); continue; } const b = box(d.id), q = onLoop(b, d.u * loopLen(b)); cx.fillStyle = d.kind === "wipe" ? "rgba(190,205,215,.5)" : "rgba(205,190,160,.55)"; cx.fillRect(q.x + q.nx * 2.2 - 0.9, q.y + q.ny * 2.2 - 0.9, 1.8, 1.8); }
      for (const m of mates) m.update(dt); for (let i = mates.length - 1; i >= 0; i--) if (mates[i].gone) { const m = mates.splice(i, 1)[0]; if (m.hide && !m.ended) hire(m.agent, { P: m.P, guard: m.guard, key: m.key }); }   // sent away, not finished: waits off-screen (or comes straight back if the crew is on again)
      for (const m of mates) m.draw();
      for (let i = bits.length - 1; i >= 0; i--) { const q = bits[i]; q.life -= dt * (q.slow ? 0.6 : 1.7); if (q.life <= 0) { bits.splice(i, 1); continue; } q.x += q.vx * dt; q.y += q.vy * dt; cx.globalAlpha = Math.min(1, q.life * 1.4);
        if (q.txt) { cx.fillStyle = "rgba(243,241,237,.8)"; cx.font = `600 ${q.size}px Segoe UI`; cx.fillText(q.txt, q.x, q.y); } else { cx.fillStyle = q.col; cx.fillRect(q.x, q.y, q.size, q.size); } }
      cx.globalAlpha = 1;
    }
    // nothing moving (everyone asleep, or the crew not shown): stop drawing and only look again now and then
    crewDirty = false; crewShown = page.mode === "dash" && !page.flying && !page.drag && !page.editing;
    if (!crewShown || crewStill()) { crewAsleep = true; crewDoze = setTimeout(crewCheck, 400); return; }
    requestAnimationFrame(crewFrame);
  }
  const crewRest = createRest();
  for (const ev of ["pointermove", "pointerdown", "wheel", "keydown"]) addEventListener(ev, () => crewRest.stir(), { passive: true, capture: true });
  const crewStill = () => !bits.length && !(crewOn && bench.length) && !coming.size && (!mates.length || crewRest.drowsy()) && mates.every((m) => !m.fly && !m.leaving && !m.hop && m.job && m.job.type === "sleep" && m.job.down);
  function crewCheck() {
    crewDoze = 0; if (page.paused || !crewAsleep) return;
    const shown = page.mode === "dash" && !page.flying && !page.drag && !page.editing;
    if (crewDirty || shown !== crewShown || (shown && !crewStill())) { crewAsleep = false; requestAnimationFrame((t) => { crewT = t - 40; crewFrame(t); }); }
    else crewDoze = setTimeout(crewCheck, 400);
  }
  function wake() {
    if (crewAsleep && !calm) { clearTimeout(crewDoze); crewDoze = 0; crewAsleep = false; requestAnimationFrame((t) => { crewT = t; crewFrame(t); }); }
  }
  if (!calm) requestAnimationFrame((t) => { crewT = t; crewFrame(t); });

  return { sync: syncCrew, repair: repairCrew, wake, setEnabled: setCrew, dirty: () => { crewDirty = true; } };
}
