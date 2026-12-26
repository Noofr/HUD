// Loads brain.html's own script with a stand-in page, once per renderer, and looks at what it draws.
import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";

const html = readFileSync(new URL("../brain.html", import.meta.url), "utf8");
const script = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1]
  .replace(/from "\.\/([\w-]+\.js)"/g, (_, file) => `from "${new URL("../" + file, import.meta.url)}"`);
const FILES = [1, 2, 3, 4].map((i) => ({ path: `src/f${i}.rs`, size: 900 * i, r: 0, w: 0 }));
const GRAPH = { projects: [{ name: "alpha", root: "/w/alpha", files: FILES, active: false }], touches: [] };
const later = setTimeout, clock = performance.now.bind(performance);
const wait = (ms) => new Promise((done) => later(done, ms));
/** Looks again until it holds. The limit is far from what a busy computer needs. */
async function until(holds, what) {
  for (const end = clock() + 30000; !holds(); await wait(10)) assert.ok(clock() < end, what);
}
let loads = 0;

/** What a drawing context does, as far as the page can tell; `words` collects the text it writes. */
function pen(words, answers = {}) {
  return new Proxy({}, {
    get: (own, key) => key in own ? own[key] : key in answers ? answers[key]
      : key === "fillText" ? (text) => words.push(text)
      : key === "clearRect" ? () => { words.length = 0; }
      : () => ({ width: 10, addColorStop() {} }),
  });
}

/** Opens the page. `gl`: "works", "missing" (no WebGL2) or "broken" (its shaders do not compile). `speed`: of its clock. */
async function open(gl, speed = 1, reply) {
  const page = { words: [], frames: 0, byId: new Map(), graph: GRAPH };
  performance.now = () => clock() * speed;
  globalThis.setTimeout = (f, ms) => later(f, reply && ms === 2500 ? 25 : ms).unref();   // a page that fails to load must not keep the test running
  const element = (id = "") => {
    let kind = null;                                  // like a real canvas: the first kind of context is the only one
    const heard = {};
    return {
      id, heard, style: { setProperty() {} }, dataset: {}, childElementCount: 0, value: "", textContent: "",
      classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
      addEventListener: (name, f) => { heard[name] = f; }, setAttribute() {}, insertAdjacentHTML() {}, append() {}, appendChild() {},
      querySelector: () => element(), querySelectorAll: () => [], closest: () => null,
      getBoundingClientRect: () => ({ left: 0, top: 0, width: 0, height: 0 }),
      cloneNode: () => element(id), replaceWith: (next) => page.byId.set(id, next),
      getContext(want) {
        if (want === "webgl2" && gl === "missing") return null;
        if (kind && kind !== want) return null;
        kind = want;
        return want === "webgl2" ? pen([], { getShaderParameter: () => gl === "works", getProgramParameter: () => true, getExtension: () => null }) : pen(id ? page.words : []);
      },
    };
  };
  const get = (id) => { if (!page.byId.has(id)) page.byId.set(id, element(id)); return page.byId.get(id); };
  Object.assign(globalThis, {
    window: globalThis, location: { hash: "#t", search: "" }, innerWidth: 900, innerHeight: 600, devicePixelRatio: 1,
    document: { hidden: false, body: element(), documentElement: element(), getElementById: get, createElement: () => element(), addEventListener() {}, querySelectorAll: () => [] },
    addEventListener() {}, matchMedia: () => ({ matches: false, addEventListener() {} }),
    requestAnimationFrame: (f) => { page.frames++; return setTimeout(() => f(performance.now()), 4); }, cancelAnimationFrame: clearTimeout,
    fetch: async (path) => (path.startsWith("/api/graph") && reply ? reply() : { ok: true, json: async () => structuredClone(page.graph) }),
  });
  await import("data:text/javascript," + encodeURIComponent(`${script}\n// ${++loads}`));
  return page;
}

test("Brain retries failed or malformed replies and hides the empty message when projects arrive", async () => {
  let reads = 0, healthy = false, badAgain = false;
  const page = await open("missing", 30, () => {
    reads++;
    if (reads === 1 || badAgain) return { ok: false, status: 503, json: async () => ({ projects: [], touches: [] }) };
    return { ok: true, json: async () => healthy ? GRAPH : { projects: [{ root: "/broken" }], touches: [] } };
  });
  try {
    const empty = page.byId.get("brainEmpty");
    assert.strictEqual(empty.hidden, false);
    await until(() => reads >= 3, "it asks again after an error and after a malformed reply");
    assert.strictEqual(empty.hidden, false);
    healthy = true;
    await until(() => empty.hidden, "the empty message goes");
    await until(() => page.words.join() === "alpha", "the new files' names fade");
    badAgain = true;
    const before = reads;
    await until(() => reads >= before + 2, "it goes on asking");
    assert.deepStrictEqual(page.words, ["alpha"]);
  } finally { window.hudPause?.(true); }
});

test("a pause that comes before the first graph holds", async () => {
  delete globalThis.hudPause;   // the page before left its own
  let arrive, reads = 0;
  const first = new Promise((done) => { arrive = done; });
  const opening = open("works", 1, async () => { reads++; await first; return { ok: true, json: async () => structuredClone(GRAPH) }; });
  await until(() => reads === 1, "the page asks for its graph");
  window.hudPause?.(true);
  arrive();
  const page = await opening;
  try {
    await wait(150);
    assert.deepStrictEqual([page.frames, reads], [0, 1], "it neither draws nor asks again");
    window.hudPause(false);
    await until(() => String(page.words) === "alpha", "it draws after waking");
  } finally { window.hudPause?.(true); }
});

for (const gl of ["works", "missing", "broken"]) {
  test(`the page draws when WebGL2 is ${gl}, and stops while paused`, async () => {
    const page = await open(gl);
    try {
      await until(() => String(page.words) === "alpha", "the project's name is not drawn");
      window.hudPause(true);
      const frames = page.frames;
      await wait(120);
      assert.strictEqual(page.frames, frames);
      window.hudPause(false);
      await until(() => page.frames > frames, "no frame after waking");
    } finally { window.hudPause?.(true); }
  });

  test(`a deleted project takes its name with it when WebGL2 is ${gl}`, async () => {
    const page = await open(gl, 30);
    try {
      await until(() => String(page.words) === "alpha", "the project's name is not drawn");
      page.graph = { projects: [], touches: [] };
      window.hudPause(true); window.hudPause(false);   // waking asks the server at once
      await until(() => page.words.length === 0, "the name is still drawn");
    } finally { window.hudPause?.(true); }
  });
}
