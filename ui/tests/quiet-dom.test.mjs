import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const SRC = readFileSync(new URL("../quiet-dom.js", import.meta.url), "utf8");

// A tiny DOM: the native setters count every swap of children, which is what WebKit keeps.
function rig() {
  const log = { swaps: 0 };
  class Node {
    constructor(type) { this.nodeType = type; this.childNodes = []; }
    get firstChild() { return this.childNodes[0] || null; }
    get nextSibling() { const p = this.parent; return p ? p.childNodes[p.childNodes.indexOf(this) + 1] || null : null; }
  }
  Object.defineProperty(Node.prototype, "textContent", { configurable: true,
    get() { return this.nodeType === 3 ? this.data : this.childNodes.map((c) => c.textContent).join(""); },
    set(v) { log.swaps++; const s = v == null ? "" : String(v); this.childNodes = s ? [text(s, this)] : []; } });
  class Element extends Node { constructor() { super(1); } }
  Object.defineProperty(Element.prototype, "innerHTML", { configurable: true,
    get() { return this.childNodes.map((c) => (c.nodeType === 3 ? c.data : `<${c.tag}>${c.textContent}</${c.tag}>`)).join(""); },
    set(v) { log.swaps++; const s = String(v), m = s.match(/^<(\w+)>(.*)<\/\1>$/); this.childNodes = m ? [el(m[1], m[2], this)] : s ? [text(s, this)] : []; } });
  const text = (s, parent) => Object.assign(new Node(3), { data: s, parent });
  const el = (tag, s, parent) => { const e = new Element(); e.tag = tag; e.parent = parent; e.childNodes = s ? [text(s, e)] : []; return e; };
  const ctx = { Node, Element };
  vm.runInNewContext(SRC, ctx);
  return { log, make: () => new Element(), text };
}

test("text changes edit the lone text node instead of swapping it", () => {
  const { log, make } = rig();
  const e = make();
  e.textContent = "1"; const node = e.firstChild;
  for (let i = 2; i < 200; i++) e.textContent = i;   // a number gliding every frame
  assert.strictEqual(log.swaps, 1);
  assert.strictEqual(e.firstChild, node);
  assert.strictEqual(e.textContent, "199");
});

test("unchanged text writes nothing", () => {
  const { make } = rig();
  const e = make(); e.textContent = "42"; const node = e.firstChild;
  node.data = "42"; let writes = 0;
  Object.defineProperty(node, "data", { get: () => "42", set: () => writes++ });
  e.textContent = "42";
  assert.strictEqual(writes, 0);
});

test("anything but a lone text child goes through the real setter", () => {
  const { log, make, text } = rig();
  const e = make();
  e.textContent = "a"; e.textContent = "";              // emptied for real (CSS :empty must match)
  assert.strictEqual(e.childNodes.length, 0);
  e.innerHTML = "<b>x</b>"; e.textContent = "y";       // element child: replaced
  assert.strictEqual(e.childNodes[0].nodeType, 3);
  e.childNodes.push(text("z", e)); e.textContent = "w"; // two text nodes: replaced
  assert.strictEqual(e.childNodes.length, 1);
  assert.strictEqual(log.swaps, 5);
});

test("the same markup again is skipped, different markup is written", () => {
  const { log, make } = rig();
  const e = make();
  e.innerHTML = "<b>3</b>"; const kid = e.firstChild;
  e.innerHTML = "<b>3</b>";
  assert.strictEqual(log.swaps, 1);
  assert.strictEqual(e.firstChild, kid);
  e.innerHTML = "<b>4</b>";
  assert.strictEqual(log.swaps, 2);
});

test("the same markup is written again when the children changed since", () => {
  const { log, make } = rig();
  const e = make();
  e.innerHTML = "<b>3</b>";
  e.firstChild.textContent = "edited";                 // someone changed the rows in between (an in-place edit)
  e.innerHTML = "<b>3</b>";
  assert.strictEqual(e.innerHTML, "<b>3</b>");
  assert.strictEqual(log.swaps, 2);
});

test("applying twice wraps once", () => {
  const { log, make } = rig();
  const ctxSrc = SRC;
  const e = make();
  vm.runInNewContext(ctxSrc, { Node: Object.getPrototypeOf(Object.getPrototypeOf(e)).constructor, Element: Object.getPrototypeOf(e).constructor });
  e.textContent = "1"; e.textContent = "2";
  assert.strictEqual(log.swaps, 1);
});
