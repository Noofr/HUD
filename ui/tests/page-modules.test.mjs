import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";
import { createHub } from "../dashboard/hub.js";
import { createPageModules } from "../dashboard/page-modules.js";

const TODO = { id: "todo", name: "Timeline", kind: "page", source: "builtin", url: "/modules/todo/module.js", style: "/modules/todo/module.css" };
const tick = () => new Promise((r) => setImmediate(r));
function setup(load) {
  const hub = createHub(), failed = [], styles = [];
  const mods = createPageModules({ hub, base: { act: () => {}, toast: () => {} }, load, addStyle: async (u) => { styles.push(u); }, failed: (id, e) => failed.push([id, String(e.message)]) });
  return { hub, mods, failed, styles };
}
const tile = (id = "todo", opts = { range: "week" }) => ({ id, manifest: TODO, opts, el: { id: "el" }, tile: {} });

test("a_module_gets_its_box_and_hears_what_it_asked_for", async () => {
  const seen = [];
  const { hub, mods, styles } = setup(async () => ({ mount(el, hud) {
    seen.push(["mount", el.id, hud.opts.range]);
    hud.on("projects", (v) => seen.push(["projects", v]));
    return { opts: (o) => seen.push(["opts", o.range, hud.opts.range]), pause: (on) => seen.push(["pause", on]), unmount: () => seen.push(["unmount"]) };
  } }));
  mods.attach(tile());
  await tick();
  hub.hear("projects", 1);
  mods.setOpts("todo", { range: "month" });
  mods.pause(true);
  mods.detach("todo");
  hub.hear("projects", 2);
  assert.deepStrictEqual(seen, [["mount", "el", "week"], ["projects", 1], ["opts", "month", "month"], ["pause", true], ["unmount"]]);
  assert.deepStrictEqual([hub.topics(), styles], [[], ["/modules/todo/module.css"]]);
});

test("brain_loads_nothing_while_nobody_can_see_it", async () => {
  const { mount } = await import("../modules/brain/module.js");
  let src = null, folded = false;
  const frame = { addEventListener() {}, getAttribute: () => src, set src(v) { src = v; } }, el = { querySelector: () => frame }, heard = new Set();
  Object.assign(globalThis, { document: { body: { classList: { contains: () => folded } } }, location: { hash: "#t" }, addEventListener: (_, f) => heard.add(f), removeEventListener: (_, f) => heard.delete(f) });
  const fold = (on) => { for (const f of heard) f({ detail: on }); };
  const covered = mount(el, { paused: true, log() {} });
  assert.strictEqual(src, null);
  covered.pause(false);
  assert.strictEqual(src, "brain.html?embed=1#t");
  covered.pause(true);
  assert.strictEqual(src, "brain.html?embed=1#t", "it only rests");
  fold(true);
  assert.strictEqual(src, "about:blank");
  covered.pause(false);
  assert.strictEqual(src, "about:blank", "the tiles have not landed");
  fold(false);
  assert.strictEqual(src, "brain.html?embed=1#t");
  covered.unmount();
  assert.strictEqual(heard.size, 0);
  src = null; folded = true;
  mount(el, { paused: false, log() {} });
  assert.strictEqual(src, null);
});

test("a_module_can_ask_whether_the_page_rests", async () => {
  const seen = [], { mods } = setup(async () => ({ mount(el, hud) { seen.push(hud.paused, hud); } }));
  mods.pause(true);
  mods.attach(tile()); await tick();
  mods.pause(false);
  assert.deepStrictEqual([seen[0], seen[1].paused], [true, false]);
});

test("a_tile_removed_while_its_script_loads_stays_away", async () => {
  let arrive, mounts = 0;
  const { mods } = setup(() => new Promise((r) => { arrive = r; }));
  mods.attach(tile());
  await tick();
  mods.detach("todo");
  arrive({ mount() { mounts++; } });
  await tick();
  assert.strictEqual(mounts, 0);
});

test("added_again_it_starts_afresh_once", async () => {
  let mounts = 0;
  const heard = [], { hub, mods } = setup(async () => ({ mount(el, hud) { mounts++; hud.on("state", (v) => heard.push(v)); } }));
  mods.attach(tile()); await tick();
  mods.detach("todo");
  mods.attach(tile()); await tick();
  hub.hear("state", 1);
  assert.deepStrictEqual([mounts, heard], [2, [1]]);
});

test("one_that_cannot_start_says_so_and_leaves_no_listener", async () => {
  let n = 0;
  const { hub, mods, failed } = setup(async () => { if (n++ === 0) throw new Error("no such file"); return { mount(el, hud) { hud.on("state", () => {}); throw new Error("broken"); } }; });
  mods.attach(tile()); await tick();
  mods.attach(tile()); await tick();
  assert.deepStrictEqual([failed, hub.topics()], [[["todo", "no such file"], ["todo", "broken"]], []]);
});

test("a_module_that_starts_while_the_page_rests_is_told", async () => {
  const seen = [], { mods } = setup(async () => ({ mount: () => ({ pause: (on) => seen.push(on) }) }));
  mods.pause(true);
  mods.attach(tile()); await tick();
  mods.pause(false);
  assert.deepStrictEqual(seen, [true, false]);
});

test("only_the_huds_own_scripts_are_loaded", async () => {
  const asked = [], { mods, failed } = setup(async (u) => { asked.push(u); return { mount() {} }; });
  for (const change of [{ source: "custom" }, { kind: "frame" }, { url: "https://example.com/x.js" }, { url: "/modules/custom/x/module.js" }, { url: "/modules/../x.js" }]) mods.attach({ ...tile(), manifest: { ...TODO, ...change } });
  await tick();
  assert.deepStrictEqual([asked, failed.length], [[], 5]);
});

test("a failed link shows Reload and the tile requests its stylesheet again", async (t) => {
  const url = new URL("../dashboard/tiles.js", import.meta.url);
  const script = readFileSync(url, "utf8")
    .replace('import { createPageModules } from "./page-modules.js";',
      'import { createPageModules as modules } from "./page-modules.js";\n' +
      'const createPageModules = (opts) => modules({ ...opts, load: async () => ({ mount(el) { el.textContent = "Ready"; } }) });')
    .replace(/from "(\.[^"]+)"/g, (_, file) => 'from "' + new URL(file, url) + '"');
  const { createTiles } = await import("data:text/javascript," + encodeURIComponent(script));
  const links = [];
  const node = () => {
    const el = {
      style: {}, dataset: {}, children: [], listeners: {}, append(...nodes) { this.children.push(...nodes); },
      addEventListener(k, fn) { this.listeners[k] = fn; }, querySelector: (sel) => sel === "button" ? el.reload : el.removeButton,
      remove() { el.removed = true; },
    };
    el.reload = { addEventListener(k, fn) { el.listeners["reload"] = fn; } };
    el.removeButton = {};
    return el;
  };
  const mods = node();
  const previous = { document: globalThis.document, addEventListener: globalThis.addEventListener };
  Object.assign(globalThis, {
    document: { createElement: node, getElementById: () => mods, querySelector: () => null, head: { append: (link) => links.push(link) } },
    addEventListener() {},
  });
  t.after(() => Object.assign(globalThis, previous));
  const page = {
    L: { cols: [{ mods: [{ type: "todo", id: "todo" }] }] }, registry: new Map([["todo", TODO]]),
    el: {}, backdrop: {}, data: { hub: createHub(), want() {} }, crew: { repair() {} }, hudLog() {},
  };
  createTiles(page).sync();
  const inner = mods.children[0].children.at(-1);
  assert.equal(links[0].href, TODO.style);
  links[0].onerror();
  await tick();
  assert.equal(links[0].removed, true);
  assert.match(inner.innerHTML, /Module stopped.*Reload/);
  inner.listeners.reload();
  assert.equal(links[1].href, TODO.style + "?again=1");
  links[1].onload();
  await tick();
  assert.equal(inner.textContent, "Ready");
});
