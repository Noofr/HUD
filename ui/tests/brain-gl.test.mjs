import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";
import {
  NODE_TEX_W,
  SEG_STRIDE,
  BEAD_STRIDE,
  nodeTexHeight,
  packNodePos,
  packNodeState,
  packEdges,
  fibreColorRgba,
  labelsChanged,
  createBrainGL,
} from "../brain-gl.js";

test("nodeTexHeight_rounds_up_to_texture_rows", () => {
  assert.strictEqual(nodeTexHeight(0), 1);
  assert.strictEqual(nodeTexHeight(1), 1);
  assert.strictEqual(nodeTexHeight(NODE_TEX_W), 1);
  assert.strictEqual(nodeTexHeight(NODE_TEX_W + 1), 2);
  assert.strictEqual(nodeTexHeight(5200), Math.ceil(5200 / NODE_TEX_W));
});

test("packNodePos_and_packNodeState_encode_fields", () => {
  const nodes = [
    { x: 10, y: -20, z: 30, r: 4.5, grow: 0.75, vis: true, dead: false, dying: false, heat: 0.6, flash: 0.2, kind: "project" },
    { x: -5, y: 8, z: 12, r: 1.2, grow: 0.5, vis: false, dead: false, dying: true, heat: 0.1, flash: 0, kind: "file" },
    { x: 0, y: 0, z: 0, r: 0, grow: 1, vis: true, dead: true, dying: false, heat: 0, flash: 0, kind: "joint" },
  ];
  const pos = packNodePos(nodes);
  assert.strictEqual(pos.length, NODE_TEX_W * 4);
  assert.deepStrictEqual(Array.from(pos.slice(0, 4)), [10, -20, 30, 4.5]);
  assert.deepStrictEqual(Array.from(pos.slice(4, 8)), [-5, 8, 12, Math.fround(1.2)]);

  const st = packNodeState(nodes);
  assert.strictEqual(st[0], 0.75);
  assert.ok(Math.abs(st[1] - 0.6) < 1e-6);
  assert.ok(Math.abs(st[2] - 0.2) < 1e-6);
  assert.strictEqual(st[3], 0); // project

  assert.strictEqual(st[4], -1); // hidden
  assert.strictEqual(st[7], 2 + 4); // file + dying

  assert.strictEqual(st[8], -1); // dead
  assert.strictEqual(st[11], 3); // joint
});

test("packEdges_groups_by_project_and_width_bucket_and_selects_beads", () => {
  const off0 = new Float32Array(18);
  off0[3] = 0.01; off0[4] = 0.02; off0[5] = 0.03;
  const off1 = new Float32Array(18);
  const edges = [
    [0, 1, 0, 0, 0, 0, 0, 0, off0], // pi=0, wb=0, k=0 (even -> bead for pi=0)
    [0, 2, 0, 0, 0, 0, 0, 0, off1], // pi=0, wb=0, k=1 (odd -> no bead for pi=0)
    [1, 3, 1, 0, 0, 0, 0, 2, off1], // pi=1, wb=2, k=2 (wb>1 -> no bead)
  ];
  const packed = packEdges(edges, 2);
  assert.strictEqual(packed.groupCounts[0], 14); // 2 edges * 7 segments
  assert.strictEqual(packed.groupCounts[4 + 2], 7); // pi=1, wb=2
  assert.strictEqual(packed.segData.length, 21 * SEG_STRIDE);

  assert.strictEqual(packed.beadCounts[0], 1);
  assert.strictEqual(packed.beadCounts[1], 0);
  assert.strictEqual(packed.beadData.length, BEAD_STRIDE);
  assert.strictEqual(packed.beadData[0], 0);
  assert.strictEqual(packed.beadData[1], 1);
  assert.ok(Math.abs(packed.beadData[2] - 2 / 7) < 1e-6);
  assert.ok(Math.abs(packed.beadData[3] - 0.01) < 1e-6);
});

test("fibreColorRgba_matches_palette_depth_and_focus_dimming", () => {
  const full = fibreColorRgba([217, 119, 87], 3, 0, false);
  const dim = fibreColorRgba([217, 119, 87], 3, 0, true);
  assert.ok(Math.abs(full[0] - 217 / 255) < 1e-6);
  assert.ok(Math.abs(full[3] - 0.42) < 1e-6);
  assert.ok(Math.abs(dim[3] - 0.42 * 0.3) < 1e-6);
});

test("labelsChanged_only_triggers_at_half_pixel_or_content_change", () => {
  const a = [{ text: "proj", x: 100, y: 50, alpha: 0.9, align: "center", delta: "", deltaColor: "" }];
  const bSmall = [{ text: "proj", x: 100.4, y: 50.49, alpha: 0.904, align: "center", delta: "", deltaColor: "" }];
  const bMoved = [{ text: "proj", x: 100.5, y: 50, alpha: 0.9, align: "center", delta: "", deltaColor: "" }];
  const bText = [{ text: "other", x: 100, y: 50, alpha: 0.9, align: "center", delta: "", deltaColor: "" }];

  assert.strictEqual(labelsChanged(null, a), true);
  assert.strictEqual(labelsChanged(a, bSmall), false);
  assert.strictEqual(labelsChanged(a, bMoved), true);
  assert.strictEqual(labelsChanged(a, bText), true);
});

test("createBrainGL_returns_null_when_webgl2_unavailable", () => {
  const fakeCanvas = { getContext: () => null };
  assert.strictEqual(createBrainGL(fakeCanvas), null);
});

test("shaders_that_share_whole_numbers_agree_on_their_precision", () => {
  // `int` is highp in a vertex shader and mediump in a fragment shader unless they say so, and then they do not link
  const source = readFileSync(new URL("../brain-gl.js", import.meta.url), "utf8");
  const shaders = [...source.matchAll(/`(#version 300 es[\s\S]*?)`/g)].map((m) => m[1]);
  assert.ok(shaders.length >= 7);
  for (const s of shaders) if (/uniform int /.test(s)) assert.match(s, /precision highp int;/, s.slice(0, 200));
});

test("restore recreates orderVbo when order length is unchanged", () => {
  let nextId = 1, lastBoundBuf = null;
  const gl = {
    VERTEX_SHADER: 1, FRAGMENT_SHADER: 2, COMPILE_STATUS: 3, LINK_STATUS: 4,
    ARRAY_BUFFER: 5, STATIC_DRAW: 6, DYNAMIC_DRAW: 7, TEXTURE_2D: 8, TEXTURE0: 9, TEXTURE1: 10, TEXTURE2: 11,
    TEXTURE_MIN_FILTER: 12, TEXTURE_MAG_FILTER: 13, TEXTURE_WRAP_S: 14, TEXTURE_WRAP_T: 15, NEAREST: 16, CLAMP_TO_EDGE: 17,
    RGBA32F: 18, RGBA: 19, FLOAT: 20, COLOR_BUFFER_BIT: 21, STENCIL_BUFFER_BIT: 22, BLEND: 23, ONE: 24, ONE_MINUS_SRC_ALPHA: 25,
    STENCIL_TEST: 26, KEEP: 27, REPLACE: 28, NOTEQUAL: 29, TRIANGLE_STRIP: 30,
    createShader: () => ({}), shaderSource() {}, compileShader() {}, getShaderParameter: () => true, deleteShader() {},
    createProgram: () => ({}), attachShader() {}, linkProgram() {}, getProgramParameter: () => true, getUniformLocation: () => ({}),
    createBuffer: () => ({ id: nextId++ }), deleteBuffer() {}, createVertexArray: () => ({}), bindVertexArray() {},
    bindBuffer(_, buf) { lastBoundBuf = buf; }, bufferData(target, data) { if (data instanceof Float32Array && data.length === 1) assert.ok(lastBoundBuf, "orderVbo must not be null"); },
    enableVertexAttribArray() {}, vertexAttribPointer() {}, vertexAttribDivisor() {},
    createTexture: () => ({}), deleteTexture() {}, bindTexture() {}, texParameteri() {}, texImage2D() {}, texSubImage2D() {},
    activeTexture() {}, uniform1i() {}, uniform1f() {}, uniform2f() {}, uniform3f() {}, uniform4f() {},
    viewport() {}, clearColor() {}, clearStencil() {}, clear() {}, enable() {}, disable() {}, blendFunc() {}, stencilOp() {}, stencilFunc() {},
    useProgram() {}, drawArraysInstanced() {}, drawArrays() {},
  };
  const r = createBrainGL({ width: 200, height: 200, getContext: () => gl });
  const frame = {
    nodes: [{ x: 0, y: 0, z: 0, r: 1, vis: true, kind: "project", pi: 0 }],
    edges: [], projects: [{ color: [255, 0, 0] }], order: [0], pulses: [],
    cam: { tx: 0, ty: 0, tz: 0, dist: 100 }, tr: [1, 0, 1, 0], fov: 500, screenX: 100, screenY: 100, W: 200, H: 200, dpr: 1,
    focusIdx: -1, hoverIdx: -1, focusPi: -1, fogBase: 0, fogInv: 0.001,
  };
  r.draw(frame);
  r.lost = true;
  r.restore();
  r.draw(frame);
});
