// The keyboard belongs to the HUD only while the user types in one of its text boxes, and only their own click starts that.
import test from "node:test";
import assert from "node:assert";
import vm from "node:vm";
import { readFileSync } from "node:fs";
import { watchTyping } from "../typing.js";

const text = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

/** A stand-in for a window: `after(ms)` lets time pass, `click` is the user's own, `told` what the app heard about the
    keyboard (`calls`: all it heard). While `doc.keys` is set the page is marked `data-keys`. */
function stand() {
  const heard = {}, timers = [], told = [], calls = [], body = { tagName: "BODY", blur() {}, closest: () => (doc.keys ? body : null), contains: () => true, focus: () => leave() };
  let time = 0, n = 0;
  const doc = { activeElement: body, keyboard: false, frames: [], hasFocus: () => doc.keyboard, querySelectorAll: () => doc.frames };
  const later = (f, ms = 0, every) => { timers.push({ id: ++n, f, at: time + ms, every }); return n; };
  const el = (tagName, type, more) => ({
    tagName, type, left: 0, focus() { if (doc.activeElement !== this) { leave(); doc.activeElement = this; } },
    blur() { if (doc.activeElement === this) { this.left++; leave(); } }, matches: () => false, closest: body.closest, ...more,
  });
  const say = (name, e = {}) => (heard[name] || []).forEach((f) => f({ isTrusted: true, target: doc.activeElement, ...e }));
  const leave = () => { const was = doc.activeElement; doc.activeElement = body; if (was !== body) say("focusout"); };
  const win = {
    document: doc, parent: { document: { hasFocus: () => doc.keyboard || !!doc.elsewhere } }, performance: { now: () => time }, addEventListener: (name, f) => (heard[name] ??= []).push(f),
    setTimeout: later, setInterval: (f, ms) => later(f, ms, ms), clearInterval: (id) => { const i = timers.findIndex((t) => t.id === id); if (i >= 0) timers.splice(i, 1); },
    pywebview: { api: { typing: (on) => { calls.push(on); if (on !== undefined && on !== told.at(-1)) told.push(on); } } },
  };
  const after = (ms) => {
    const end = time + ms;
    for (;;) {
      const t = timers.filter((x) => x.at <= end).sort((a, b) => a.at - b.at)[0];
      if (!t) break;
      time = Math.max(time, t.at);
      if (t.every) t.at += t.every; else timers.splice(timers.indexOf(t), 1);
      t.f();
    }
    time = end;
  };
  /** `keeps`: the page does not let this click move the focus. */
  const click = (on, { keeps, ...more } = {}) => {
    say("pointerdown", { target: on || body, ...more });
    if (!keeps) { (on || body).focus?.(); if (!on || on.tagName === "BUTTON") leave(); }
    say("click", { target: on || body, ...more }); after(0);
  };
  const frame = (over = true) => { const f = el("IFRAME", undefined, { matches: (s) => s === ":hover" && f.over, over, got: [], contentWindow: { postMessage: (m) => f.got.push(m) } }); doc.frames.push(f); return f; };
  /** A module's own word, with or without what Chromium adds to it. */
  const from = (f, on, pressed) => { say("message", { source: f.contentWindow, data: { hud: 1, type: "typing", on }, userActivation: typeof pressed === "boolean" ? { isActive: pressed } : pressed }); };
  return { win, doc, el, told, calls, say, after, click, frame, from, body };
}
const page = () => { const s = stand(); watchTyping(s.win); return s; };
const box = (s) => s.el("TEXTAREA", "textarea"), line = (s) => s.el("INPUT", "text");

test("a click into a text box asks for the keyboard once, any other click does not", () => {
  const s = page(), b = box(s);
  s.click(s.el("BUTTON", "button"));
  for (const type of ["checkbox", "range", "file"]) s.click(s.el("INPUT", type));
  assert.deepStrictEqual(s.told, []);
  s.click(b); s.doc.keyboard = true; s.after(60000);
  assert.deepStrictEqual([s.told, s.doc.activeElement], [[true], b]);
});

test("the app hears every second that the user is still typing, and only a click asks for the keyboard again", () => {
  const s = page(), b = box(s);
  s.click(b); s.doc.keyboard = true; s.calls.length = 0;
  s.after(3000);
  assert.deepStrictEqual(s.calls, [undefined, undefined, undefined]);
  s.doc.keyboard = false; s.say("focusout"); s.after(500);   // the user clicked into another program
  assert.strictEqual(s.calls.length, 3);
  s.click(b); s.doc.keyboard = true; s.after(900);   // and comes back
  assert.deepStrictEqual([s.calls[3], s.calls.includes(false), s.doc.activeElement], [true, false, b]);
});

test("a text box that a click on a button opens counts too", () => {
  const s = page(), b = box(s);
  s.say("pointerdown"); b.focus(); s.say("click"); s.after(0);   // "Deny with a reason…"
  assert.deepStrictEqual(s.told, [true]);
});

test("a text box that nobody clicked does not get the keyboard", () => {
  const s = page();
  box(s).focus(); s.after(5000);
  s.click(s.el("BUTTON", "button"), { keeps: true });
  s.click(box(s), { isTrusted: false });   // a script's click
  assert.deepStrictEqual(s.told, []);
});

test("the keyboard goes back when the box is left", () => {
  const s = page(), b = line(s), other = box(s);
  s.click(b); s.doc.keyboard = true;
  other.focus(); s.after(500);   // from one box to the next: still typing
  assert.deepStrictEqual(s.told, [true]);
  s.click(s.el("BUTTON", "button")); s.after(100);
  assert.deepStrictEqual(s.told, [true, false]);
});

test("Escape leaves any box and Enter a box of one line, but not while a word is being composed", () => {
  for (const [key, make, more, left] of [["Escape", box, {}, true], ["Escape", line, {}, true], ["Enter", line, {}, true], ["Enter", box, {}, false],
    ["Enter", line, { isComposing: true }, false], ["Enter", line, { keyCode: 229 }, false], ["a", line, {}, false]]) {
    const s = page(), b = make(s);
    s.click(b); s.doc.keyboard = true;
    s.say("keydown", { key, ...more }); s.after(100);
    assert.deepStrictEqual([s.told, s.doc.activeElement === b], left ? [[true, false], false] : [[true], true], `${key} in ${b.tagName} ${JSON.stringify(more)}`);
  }
});

test("a box without the keyboard is left, so that it never looks ready", () => {
  const s = page(), b = box(s);
  s.click(b); s.after(1000);   // this system cannot give it, or did not want to
  assert.deepStrictEqual([s.told, b.left], [[true, false], 1]);
  s.click(b); s.doc.keyboard = true; s.after(3000);
  s.doc.keyboard = false; s.after(1000);   // the user clicked into another program
  assert.deepStrictEqual([s.told, b.left], [[true, false, true, false], 2]);
});

test("a box that is drawn away gives the keyboard back", () => {
  const s = page();
  s.click(box(s)); s.doc.keyboard = true;
  s.doc.activeElement = s.body; s.after(1000);   // browsers send no event for it
  assert.deepStrictEqual(s.told, [true, false]);
});

test("a module's box gets the keyboard when the user has just pressed in that module, and is told to leave otherwise", () => {
  const no = [{ hud: 1, type: "typing", on: false }];
  for (const [name, over, pressed, ours, yes] of [
    ["Chromium: a press in the frame", false, true, false, true],
    ["Chromium: focus() alone", true, false, false, false],
    ["Chromium: focus() alone, and the browser was not asked", true, null, false, false],
    ["WebKit: the pointer is on the frame", true, undefined, false, true],
    ["WebKit: the pointer is elsewhere", false, undefined, false, false],
    ["WebKit: the last press was on the page", true, undefined, true, false],
  ]) {
    const s = page(), f = s.frame(over);
    s.click(); s.after(ours ? 500 : 2000);
    f.focus(); s.from(f, true, pressed); s.after(0);
    assert.deepStrictEqual([s.told, f.got], yes ? [[true], []] : [[], no], name);
  }
  const s = page(), f = s.frame();
  s.click(box(s)); s.doc.keyboard = true;
  s.from(f, true, true); s.after(200);   // said before the page's focus is there
  assert.deepStrictEqual([s.told, f.got, s.doc.activeElement], [[true], [], f]);
});

test("a module's box ends as the page's own do", () => {
  const start = () => { const s = page(), f = s.frame(); s.after(2000); f.focus(); s.from(f, true); s.doc.keyboard = true; s.after(3000); assert.deepStrictEqual([s.told, f.got], [[true], []]); return [s, f]; };
  let [s, f] = start();
  s.from(f, false); s.after(0);
  assert.deepStrictEqual([s.told, f.got], [[true, false], []]);
  [s, f] = start();
  s.click(); s.after(100);   // elsewhere: the module may not have noticed
  assert.deepStrictEqual([s.told, f.got.length], [[true, false], 1]);
  [s, f] = start();
  s.doc.keyboard = false; s.after(1000);
  assert.deepStrictEqual([s.told, f.got.length], [[true, false], 1]);
  [s, f] = start();
  const b = box(s);
  s.click(b); s.after(100);   // straight into a box of the page: the keyboard stays
  assert.deepStrictEqual([s.told, f.got.length], [[true], 1]);
});

test("an add-on that calls focus() does not get what the user types elsewhere", () => {
  const s = page(), b = box(s), f = s.frame(false);
  s.click(b); s.doc.keyboard = true;
  f.focus(); s.from(f, true, false); s.after(1);
  assert.deepStrictEqual([s.doc.activeElement, s.told], [b, [true]]);
  f.over = true;   // the user's own click into that module leaves the box
  f.focus(); s.after(100);
  assert.deepStrictEqual([s.doc.activeElement, s.told], [f, [true, false]]);
});

test("nor what they type in another module, which gets its box back", () => {
  const s = page(), f = s.frame(), thief = s.frame(false);
  s.after(2000); f.focus(); s.from(f, true); s.doc.keyboard = true;
  thief.focus(); s.from(f, false); s.after(0);   // the module only sees that its box is left
  assert.deepStrictEqual([s.doc.activeElement === f, s.told, f.got], [true, [true], [{ hud: 1, type: "typing", on: true }]]);
});

test("nor does an add-on in the folded dashboard get what the user types in the widget", () => {
  const s = page(), b = box(s);
  let back = 0;
  s.click(b); s.doc.keyboard = true;
  b.focus = () => { back++; s.doc.keyboard = true; };
  s.doc.keyboard = false; s.doc.elsewhere = true; s.say("focusout"); s.after(5000);
  assert.deepStrictEqual([back, s.told, s.doc.activeElement], [1, [true], b]);
  s.doc.keyboard = s.doc.elsewhere = false; s.say("focusout"); s.after(500);   // another program: nothing to take back
  assert.strictEqual(back, 1);
});

test("strangers' messages change nothing", () => {
  const s = page(), f = s.frame();
  s.after(2000);
  s.say("message", { source: {}, data: { hud: 1, type: "typing", on: true } });
  for (const data of [null, "typing", { type: "typing", on: true }, { hud: 1, type: "typing", on: 1 }]) s.say("message", { source: f.contentWindow, data });
  assert.deepStrictEqual([s.told, f.got], [[], []]);
});

test("where the page has a use for keys, as in edit mode, a click brings the keyboard until that ends", () => {
  const s = page();
  s.say("pointerdown"); s.doc.keys = true; s.say("click"); s.after(0);   // on the pencil
  s.doc.keyboard = true; s.after(3000);
  s.click(s.el("BUTTON", "button")); s.after(3000);
  assert.deepStrictEqual([s.told, s.calls.at(-1)], [[true], undefined]);
  s.doc.keys = false; s.say("keydown", { key: "Escape" }); s.after(0);
  assert.deepStrictEqual(s.told, [true, false]);
  s.doc.keys = true; s.after(5000);   // without a click there is nothing
  assert.deepStrictEqual(s.told, [true, false]);
});

test("a text box that is done with there leaves the keys to the page", () => {
  for (const key of ["Enter", "Escape"]) {
    const s = page(), b = line(s);
    s.doc.keys = true;
    s.click(b); s.doc.keyboard = true;
    s.say("keydown", { key }); s.after(3000);
    assert.deepStrictEqual([s.told, s.doc.activeElement], [[true], s.body], key);
  }
});

test("an add-on that calls focus() there does not end it, and gets no keys", () => {
  const s = page(), f = s.frame(false);
  s.doc.keys = true; s.click(); s.doc.keyboard = true;
  f.focus(); s.say("focusout"); s.from(f, true, false); s.after(1000);
  assert.deepStrictEqual([s.told, s.doc.activeElement], [[true], s.body]);
});

/** The kit for modules, run in a stand-in for a module's frame; `told` is what the dashboard hears. */
function moduleFrame() {
  const s = stand(), told = [];
  s.win.parent = { postMessage: (m, to) => { if (m.type === "typing") told.push([m.on, { ...to }]); } };
  vm.runInContext(text("../modules/sdk.js"), vm.createContext({ ...s.win, window: {} }));
  return { ...s, told, page: (m) => s.say("message", { source: s.win.parent, data: { hud: 1, ...m } }) };
}

test("the kit tells the page about a module's text boxes, and leaves them when the page says so", () => {
  const s = moduleFrame(), b = box(s), press = { targetOrigin: "*", includeUserActivation: true };
  b.focus(); s.after(3000);
  s.click(s.el("BUTTON", "button"));
  assert.deepStrictEqual(s.told, []);
  s.click(b); s.after(3000);
  assert.deepStrictEqual(new Set(s.told.map(([on]) => on)), new Set([true]));
  assert.deepStrictEqual(s.told[0][1], press);
  s.told.length = 0;
  s.click(s.el("BUTTON", "button")); s.after(100);
  assert.deepStrictEqual(s.told, [[false, press]]);
  s.click(b); s.told.length = 0;
  s.page({ type: "typing", on: false }); s.after(100);
  assert.deepStrictEqual([b.left, s.told.length], [1, 1]);
  s.click(b); s.told.length = 0;
  s.say("keydown", { key: "Escape", defaultPrevented: true }); s.after(100);   // the module has a use of its own for it
  assert.deepStrictEqual([b.left, s.told], [1, []]);
  s.say("keydown", { key: "Escape" }); s.after(100);
  assert.deepStrictEqual([b.left, s.told.map(([on]) => on)], [2, [false]]);
  s.click(b); s.told.length = 0;
  s.doc.activeElement = s.body; s.after(1000);
  assert.deepStrictEqual(s.told.map(([on]) => on), [false]);
  s.told.length = 0;
  s.page({ type: "typing", on: true });   // another module took the focus, not the user
  assert.deepStrictEqual([s.doc.activeElement, s.told.map(([on]) => on)], [b, [true]]);
  s.click(); s.after(100);
  const chart = s.el("DIV");   // whatever else has the focus is the module's own affair
  chart.focus(); s.say("keydown", { key: "Escape" }); s.page({ type: "typing", on: false }); s.after(100);
  assert.strictEqual(chart.left, 0);
});

test("Enter leaves a module's box of one line, unless the module has a use of its own for it", () => {
  for (const [make, more, left] of [[line, {}, 1], [line, { defaultPrevented: true }, 0], [line, { isComposing: true }, 0], [line, { keyCode: 229 }, 0], [box, {}, 0]]) {
    const s = moduleFrame(), b = make(s);
    s.click(b); s.told.length = 0;
    s.say("keydown", { key: "Enter", ...more }); s.after(100);
    assert.deepStrictEqual([b.left, s.told.map(([on]) => on)], left ? [1, [false]] : [0, []], `${b.tagName} ${JSON.stringify(more)}`);
  }
});

test("a part of a module that has a use for keys gets them after a click in it", () => {
  const s = moduleFrame(), chart = s.el("DIV", undefined, { closest: () => chart });
  chart.focus(); s.after(3000);
  assert.deepStrictEqual(s.told, []);
  s.click(chart); s.after(3000);
  s.say("keydown", { key: "Escape", defaultPrevented: true }); s.after(100);
  assert.deepStrictEqual(new Set(s.told.map(([on]) => on)), new Set([true]));
  s.told.length = 0;
  s.say("keydown", { key: "Escape" }); s.after(100);
  assert.deepStrictEqual([s.told.map(([on]) => on), chart.left], [[false], 1]);
});

test("edit mode, a flight in the Brain and the usage chart have a use for keys", () => {
  assert.match(text("../dashboard/editor.js"), /document\.body\.toggleAttribute\("data-keys", on\)/);
  assert.match(text("../brain.html"), /document\.body\.toggleAttribute\("data-keys", !!n\)/);
  assert.match(text("../brain.html"), /<script src="\/modules\/sdk\.js"><\/script>/);
  assert.match(text("../modules/usage-chart/index.html"), /<div class="plot" tabindex="0" data-keys /);
});

test("a box with rich text in a module counts as a text box", () => {
  const s = moduleFrame();
  s.click(s.el("DIV", undefined, { isContentEditable: true }));
  assert.strictEqual(s.told[0]?.[0], true);
});

test("the widget and the dashboard both watch their boxes", () => {
  assert.match(text("../index.html"), /import \{ watchTyping \} from "\/typing\.js"/);
  assert.match(text("../dashboard/main.js"), /import \{ watchTyping \} from "\.\.\/typing\.js"/);
  for (const page of ["../index.html", "../dashboard/main.js"]) assert.match(text(page), /^watchTyping\(\);$/m);
});

test("the box for a command of one's own waits for a click: a choice in a list brings no keyboard", () => {
  assert.doesNotMatch(text("../index.html"), /#l-custom"\)\.focus/);
});
