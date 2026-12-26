// WebGL2 renderer for Brain: shaders, GPU buffers, instanced draw calls, and pure packing helpers.

export const WID = [0.55, 0.85, 1.4, 2.2];
export const PALE = [0, 0.12, 0.3, 0.45];
export const ALPHA = [0.42, 0.46, 0.52, 0.6];
export const DEPTH = [0.14, 0.34, 0.66, 1];
export const BEAD_OFF = [8, 9, 12, 13];
export const WITHER = [128, 122, 116];

export const NODE_TEX_W = 256;
export const SEG_STRIDE = 12; // nodeA, nodeB, t0, t1, off0.xyz, off1.xyz, segIdx, segCount
export const BEAD_STRIDE = 6; // nodeA, nodeB, t, off.xyz

export function nodeTexHeight(count, width = NODE_TEX_W) {
  return Math.max(1, Math.ceil(Math.max(1, count) / width));
}

export function packNodePos(nodes, out) {
  const texH = nodeTexHeight(nodes.length);
  const need = texH * NODE_TEX_W * 4;
  const buf = out && out.length >= need ? out : new Float32Array(need);
  for (let i = 0; i < nodes.length; i++) {
    const n = nodes[i], o = i * 4;
    buf[o] = n.x;
    buf[o + 1] = n.y;
    buf[o + 2] = n.z;
    buf[o + 3] = n.r;
  }
  return buf;
}

export function packNodeState(nodes, out) {
  const texH = nodeTexHeight(nodes.length);
  const need = texH * NODE_TEX_W * 4;
  const buf = out && out.length >= need ? out : new Float32Array(need);
  for (let i = 0; i < nodes.length; i++) {
    const n = nodes[i], o = i * 4;
    const grow = n.grow === undefined ? 1 : n.grow;
    const visFlag = n.vis && !n.dead ? 1 : 0;
    const kindCode = n.kind === "project" ? 0 : n.kind === "folder" ? 1 : n.kind === "file" ? 2 : 3;
    const dyingFlag = n.dying ? 4 : 0;
    buf[o] = visFlag ? grow : -1;
    buf[o + 1] = n.heat || 0;
    buf[o + 2] = n.flash || 0;
    buf[o + 3] = kindCode + dyingFlag;
  }
  return buf;
}

// Packs edge segments grouped by (pi, wb) so each (band, wb, pi) draw uses a contiguous slice.
export function packEdges(edges, projectCount) {
  const groupCount = Math.max(1, projectCount) * 4;
  const segCounts = new Int32Array(groupCount);
  const beadCounts = new Int32Array(Math.max(1, projectCount));

  for (let k = 0; k < edges.length; k++) {
    const e = edges[k], pi = e[2], wb = e[7], np = e[8].length / 3, last = np + 1;
    segCounts[pi * 4 + wb] += last;
    if (wb <= 1 && (k & 1) === (pi & 1)) beadCounts[pi]++;
  }

  let totalSegs = 0;
  const groupOffsets = new Int32Array(groupCount);
  for (let g = 0; g < groupCount; g++) {
    groupOffsets[g] = totalSegs;
    totalSegs += segCounts[g];
  }

  let totalBeads = 0;
  const beadOffsets = new Int32Array(Math.max(1, projectCount));
  for (let pi = 0; pi < projectCount; pi++) {
    beadOffsets[pi] = totalBeads;
    totalBeads += beadCounts[pi];
  }

  const segData = new Float32Array(totalSegs * SEG_STRIDE);
  const beadData = new Float32Array(totalBeads * BEAD_STRIDE);
  const segCursor = groupOffsets.slice();
  const beadCursor = beadOffsets.slice();

  for (let k = 0; k < edges.length; k++) {
    const e = edges[k], a = e[0], b = e[1], pi = e[2], wb = e[7], off = e[8], np = off.length / 3, last = np + 1;
    const g = pi * 4 + wb;
    let cur = segCursor[g];
    for (let j = 0; j < last; j++) {
      const o = cur * SEG_STRIDE;
      segData[o] = a;
      segData[o + 1] = b;
      segData[o + 2] = j / last;
      segData[o + 3] = (j + 1) / last;
      if (j > 0) {
        const oi = (j - 1) * 3;
        segData[o + 4] = off[oi];
        segData[o + 5] = off[oi + 1];
        segData[o + 6] = off[oi + 2];
      }
      if (j < np) {
        const oi = j * 3;
        segData[o + 7] = off[oi];
        segData[o + 8] = off[oi + 1];
        segData[o + 9] = off[oi + 2];
      }
      segData[o + 10] = j;
      segData[o + 11] = last;
      cur++;
    }
    segCursor[g] = cur;

    if (wb <= 1 && (k & 1) === (pi & 1)) {
      const bo = beadCursor[pi] * BEAD_STRIDE;
      beadData[bo] = a;
      beadData[bo + 1] = b;
      beadData[bo + 2] = 2 / last;
      beadData[bo + 3] = off[3] || 0;
      beadData[bo + 4] = off[4] || 0;
      beadData[bo + 5] = off[5] || 0;
      beadCursor[pi]++;
    }
  }

  return { segData, groupOffsets, groupCounts: segCounts, beadData, beadOffsets, beadCounts };
}

export function fibreColorRgba(color, bd, wb, dimmed) {
  const p = PALE[wb];
  const r = Math.round(color[0] + (236 - color[0]) * p) / 255;
  const g = Math.round(color[1] + (236 - color[1]) * p) / 255;
  const b = Math.round(color[2] + (236 - color[2]) * p) / 255;
  const a = ALPHA[wb] * DEPTH[bd] * (dimmed ? 0.3 : 1);
  return [r, g, b, a];
}

export function labelsChanged(prev, next, threshold = 0.5) {
  if (!prev || prev.length !== next.length) return true;
  for (let i = 0; i < next.length; i++) {
    const a = prev[i], b = next[i];
    if (a.text !== b.text || a.delta !== b.delta || a.align !== b.align || a.deltaColor !== b.deltaColor) return true;
    if (Math.abs(a.x - b.x) >= threshold || Math.abs(a.y - b.y) >= threshold) return true;
    if (Math.abs(a.alpha - b.alpha) >= 0.01) return true;
  }
  return false;
}

// ---- WebGL2 Shaders ----

const COMMON_PROJ = `#version 300 es
precision highp float;
precision highp int;

uniform sampler2D uNodePos;
uniform sampler2D uNodeState;
uniform int uTexW;
uniform vec3 uCamPos;
uniform float uCamDist;
uniform vec4 uTR; // cosY, sinY, cosP, sinP
uniform float uFov;
uniform vec2 uScreen; // screenX, screenY
uniform vec2 uView;   // W, H (CSS px)
uniform float uFogBase;
uniform float uFogInv;

vec4 fetchPos(int idx) {
  return texelFetch(uNodePos, ivec2(idx % uTexW, idx / uTexW), 0);
}
vec4 fetchState(int idx) {
  return texelFetch(uNodeState, ivec2(idx % uTexW, idx / uTexW), 0);
}

// Returns vec4(sx, sy, s, d); s == 0.0 when clipped (d < 20).
vec4 projectPt(vec3 p) {
  vec3 v = p - uCamPos;
  float x1 = v.x * uTR.x - v.z * uTR.y;
  float z1 = v.x * uTR.y + v.z * uTR.x;
  float y1 = v.y * uTR.z - z1 * uTR.w;
  float z2 = v.y * uTR.w + z1 * uTR.z;
  float d = z2 + uCamDist;
  if (d < 20.0) return vec4(0.0, 0.0, 0.0, d);
  float s = uFov / d;
  return vec4(uScreen.x + x1 * s, uScreen.y + y1 * s, s, d);
}

float fogVal(float d) {
  return clamp(1.25 - (d - uFogBase) * uFogInv, 0.12, 1.0);
}

vec2 toNdc(vec2 cssPx) {
  return vec2((cssPx.x / uView.x) * 2.0 - 1.0, 1.0 - (cssPx.y / uView.y) * 2.0);
}
`;

const EDGE_VS = `${COMMON_PROJ}
layout(location = 0) in vec2 aCorner; // (0..1, -1..1)
layout(location = 1) in float aNodeA;
layout(location = 2) in float aNodeB;
layout(location = 3) in float aT0;
layout(location = 4) in float aT1;
layout(location = 5) in vec3 aOff0;
layout(location = 6) in vec3 aOff1;
layout(location = 7) in vec2 aSegInfo; // (j, last)

uniform int uBand;
uniform float uHalfWidth; // CSS px
uniform float uDpr;

void main() {
  int ia = int(aNodeA + 0.5);
  int ib = int(aNodeB + 0.5);
  vec4 sa = fetchState(ia);
  vec4 sb = fetchState(ib);
  if (sa.x < 0.0 || sb.x < 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  float g = clamp(sb.x, 0.0, 1.0);
  if (aSegInfo.x >= floor(g * aSegInfo.y + 1e-5)) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  vec3 a = fetchPos(ia).xyz;
  vec3 b = fetchPos(ib).xyz;
  vec4 pa = projectPt(a);
  vec4 pb = projectPt(b);
  if (pa.z <= 0.0 || pb.z <= 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  int bd = min(3, int(floor(fogVal((pa.w + pb.w) * 0.5) * 4.0)));
  if (bd != uBand) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  vec2 p0, p1;
  bool isShort = (abs(pa.x - pb.x) + abs(pa.y - pb.y)) < 12.0;
  if (isShort) {
    p0 = mix(pa.xy, pb.xy, aT0);
    p1 = mix(pa.xy, pb.xy, aT1);
  } else {
    float len = length(b - a);
    vec3 w0 = mix(a, b, aT0) + aOff0 * len;
    vec3 w1 = mix(a, b, aT1) + aOff1 * len;
    vec4 q0 = aT0 <= 0.0 ? pa : projectPt(w0);
    vec4 q1 = aT1 >= 1.0 ? pb : projectPt(w1);
    if (q0.z <= 0.0 || q1.z <= 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
    p0 = q0.xy;
    p1 = q1.xy;
  }

  vec2 dir = p1 - p0;
  float segLen = length(dir);
  vec2 fwd = segLen > 1e-4 ? dir / segLen : vec2(1.0, 0.0);
  vec2 right = vec2(-fwd.y, fwd.x);
  float hw = max(uHalfWidth, 0.5 / uDpr);   // thinner than a pixel: one pixel wide and fainter (LINE_FS)
  // half a width of overlap closes the bends; the stencil keeps it from showing twice
  vec2 pos = p0 + fwd * (aCorner.x * segLen + (aCorner.x - 0.5) * hw) + right * (aCorner.y * hw);
  gl_Position = vec4(toNdc(pos), 0.0, 1.0);
}
`;

const LINE_FS = `#version 300 es
precision highp float;

uniform vec4 uColor; // straight RGBA
uniform float uHalfWidth; // CSS px
uniform float uDpr;

out vec4 outColor;

void main() {
  float a = uColor.a * min(1.0, uHalfWidth * uDpr / 0.5);
  outColor = vec4(uColor.rgb * a, a);
}
`;

const BEAD_VS = `${COMMON_PROJ}
layout(location = 0) in vec2 aCorner; // (-1..1, -1..1)
layout(location = 1) in float aNodeA;
layout(location = 2) in float aNodeB;
layout(location = 3) in float aT;
layout(location = 4) in vec3 aOff;

void main() {
  int ia = int(aNodeA + 0.5);
  int ib = int(aNodeB + 0.5);
  vec4 sa = fetchState(ia);
  vec4 sb = fetchState(ib);
  if (sa.x < 0.0 || sb.x < 1.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  vec3 a = fetchPos(ia).xyz;
  vec3 b = fetchPos(ib).xyz;
  vec4 pa = projectPt(a);
  vec4 pb = projectPt(b);
  if (pa.z <= 0.0 || pb.z <= 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  int bd = min(3, int(floor(fogVal((pa.w + pb.w) * 0.5) * 4.0)));
  if (bd < 2) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  vec2 p2;
  if ((abs(pa.x - pb.x) + abs(pa.y - pb.y)) < 12.0) {
    p2 = mix(pa.xy, pb.xy, aT);
  } else {
    vec4 q2 = projectPt(mix(a, b, aT) + aOff * length(b - a));
    if (q2.z <= 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
    p2 = q2.xy;
  }

  float z = clamp(2.4 * pb.z, 0.7, 2.2);
  vec2 pos = p2 + aCorner * (z * 0.5);
  gl_Position = vec4(toNdc(pos), 0.0, 1.0);
}
`;

const BEAD_FS = `#version 300 es
precision highp float;
uniform vec4 uColor;
out vec4 outColor;
void main() {
  outColor = vec4(uColor.rgb * uColor.a, uColor.a);
}
`;

const NODE_VS = `${COMMON_PROJ}
layout(location = 0) in vec2 aCorner; // (-1..1, -1..1)
layout(location = 1) in float aNodeIdx;

uniform sampler2D uProjColor; // width = maxProjects, RGB in 0..1
uniform float uFocusIdx;
uniform float uHoverIdx;
uniform float uFocusPi;
uniform int uMode; // 0 = halo + dot, 2 = ring

out vec2 vLocal;
out float vR;
out float vG;
out float vAlpha;
out float vHaloAlpha;
out vec3 vDotColor;
out vec3 vHaloColor;
out float vDrawHalo; // 0 = none, 1 = covers what is behind it, 2 = adds light to it
out float vDrawDot;

void main() {
  int idx = int(aNodeIdx + 0.5);
  vec4 st = fetchState(idx);
  if (st.x <= 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }
  int flags = int(st.w + 0.5);
  int kind = flags & 3;
  if (kind == 3) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; } // joint

  vec4 posR = fetchPos(idx);
  vec4 q = projectPt(posR.xyz);
  if (q.z <= 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  float maxP = kind == 0 ? 28.0 : 26.0;
  float grow = clamp(st.x, 0.0, 1.0);
  float R = min(maxP, max(0.5, posR.w * q.z) * grow);
  float hot = st.y;
  float flash = st.z;
  bool isF = abs(aNodeIdx - uFocusIdx) < 0.5;
  bool isH = abs(aNodeIdx - uHoverIdx) < 0.5;

  vec4 pMeta = texelFetch(uProjColor, ivec2(idx % uTexW, idx / uTexW), 0);
  vec3 projRgb = pMeta.rgb;
  float pi = pMeta.a;

  float near = isF ? 1.0 : clamp((q.w - 40.0) / 140.0, 0.0, 1.0);
  float a = fogVal(q.w) * near * (uFocusPi >= 0.0 && abs(pi - uFocusPi) > 0.5 ? 0.4 : 1.0);

  bool hasAddHalo = (kind == 0) || (hot > 0.02) || (flash > 0.02) || isF;
  bool hasSoftHalo = !hasAddHalo && (kind == 2) && (R > 0.7);

  if (uMode == 2 && !isF && !isH) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); return; }

  float g = 0.0;
  if (hasAddHalo) {
    g = kind == 0 ? min(64.0, max(9.0, R * 5.0)) : max(R * (3.0 + hot * 3.0 + flash * 5.0), 3.0 + flash * 15.0);
  } else if (hasSoftHalo) {
    g = R * 2.8;
  }

  float extent = uMode == 2 ? (R + 5.5) : max(R + 1.0, g);
  vec2 local = aCorner * extent;
  gl_Position = vec4(toNdc(q.xy + local), 0.0, 1.0);

  vLocal = local;
  vR = R;
  vG = g;
  vHaloColor = projRgb;
  vHaloAlpha = a * (hasAddHalo ? (kind == 0 ? 0.55 : 0.25 + hot * 0.45 + flash * 0.5) : 0.28);
  vDrawHalo = hasAddHalo ? 2.0 : hasSoftHalo ? 1.0 : 0.0;
  vDrawDot = uMode == 0 ? 1.0 : 0.0;

  bool dying = (flags & 4) != 0;
  vec3 baseRgb = dying ? vec3(128.0, 122.0, 116.0) / 255.0 : projRgb;
  float lift = min(0.85, hot * 0.45 + flash * 0.5 + (kind == 0 ? 0.35 : 0.0));
  vDotColor = mix(baseRgb, vec3(1.0), lift);
  vAlpha = a * (kind == 1 ? 0.55 : kind == 0 ? 1.0 : 0.42 + hot * 0.58);
}
`;

const NODE_FS = `#version 300 es
precision highp float;
precision highp int;

uniform int uMode;
uniform float uDpr;

in vec2 vLocal;
in float vR;
in float vG;
in float vAlpha;
in float vHaloAlpha;
in vec3 vDotColor;
in vec3 vHaloColor;
in float vDrawHalo;
in float vDrawDot;

out vec4 outColor;

vec4 evalHalo(float dist, float g, vec3 c, float alpha) {
  if (g <= 0.0 || dist >= g) return vec4(0.0);
  float u = dist / g;
  vec3 c0 = min(vec3(1.0), c + 70.0 / 255.0);
  vec3 rgb = u < 0.25 ? mix(c0, c, u / 0.25) : c;
  float ga = u < 0.25 ? mix(1.0, 0.55, u / 0.25) : mix(0.55, 0.0, (u - 0.25) / 0.75);
  float a = alpha * ga;
  return vec4(rgb * a, a);
}

void main() {
  float dist = length(vLocal);
  if (uMode == 2) {
    float ringR = vR + 4.0;
    float d = abs(dist - ringR) * uDpr;
    float aa = clamp(0.5 * uDpr + 0.5 - d, 0.0, 1.0);
    if (aa <= 0.0) discard;
    float a = 0.9 * aa;
    outColor = vec4(vec3(236.0, 233.0, 228.0) / 255.0 * a, a);
    return;
  }

  vec4 res = vec4(0.0);
  if (vDrawHalo > 0.5) {
    res = evalHalo(dist, vG, vHaloColor, vHaloAlpha);
    if (vDrawHalo > 1.5) res.a = 0.0;   // no cover: the blending then only adds it
  }
  if (vDrawDot > 0.5) {
    float dotCov = 0.0;
    if (vR < 1.3) {
      float dx = abs(vLocal.x), dy = abs(vLocal.y);
      if (max(dx, dy) <= vR) dotCov = 1.0;
    } else {
      dotCov = clamp((vR - dist) * uDpr + 0.5, 0.0, 1.0);
    }
    if (dotCov > 0.0) {
      float da = vAlpha * dotCov;
      vec4 dCol = vec4(vDotColor * da, da);
      // Composite dot over soft halo (premultiplied source-over)
      res = dCol + res * (1.0 - da);
    }
  }
  if (max(res.a, max(res.r, max(res.g, res.b))) <= 0.001) discard;
  outColor = res;
}
`;

// Screen-space strip + radial sprite for pulses/flares
const PULSE_VS = `#version 300 es
precision highp float;
layout(location = 0) in vec2 aCorner;
layout(location = 1) in vec2 aP0;
layout(location = 2) in vec2 aP1;
uniform vec2 uView;
uniform float uHalfWidth;
uniform float uDpr;
void main() {
  vec2 dir = aP1 - aP0;
  float segLen = length(dir);
  vec2 fwd = segLen > 1e-4 ? dir / segLen : vec2(1.0, 0.0);
  vec2 right = vec2(-fwd.y, fwd.x);
  vec2 pos = aP0 + fwd * (aCorner.x * segLen) + right * (aCorner.y * max(uHalfWidth, 0.5 / uDpr));
  gl_Position = vec4((pos.x / uView.x) * 2.0 - 1.0, 1.0 - (pos.y / uView.y) * 2.0, 0.0, 1.0);
}
`;

const FLARE_VS = `#version 300 es
precision highp float;
layout(location = 0) in vec2 aCorner;
uniform vec2 uCenter;
uniform float uRadius;
uniform vec2 uView;
out vec2 vLocal;
void main() {
  vec2 local = aCorner * uRadius;
  vec2 pos = uCenter + local;
  vLocal = local;
  gl_Position = vec4((pos.x / uView.x) * 2.0 - 1.0, 1.0 - (pos.y / uView.y) * 2.0, 0.0, 1.0);
}
`;

const FLARE_FS = `#version 300 es
precision highp float;
uniform vec3 uColor;
uniform float uAlpha;
uniform float uRadius;
in vec2 vLocal;
out vec4 outColor;
void main() {
  float dist = length(vLocal);
  if (dist >= uRadius) discard;
  float u = dist / uRadius;
  vec3 c0 = min(vec3(1.0), uColor + 70.0 / 255.0);
  vec3 rgb = u < 0.25 ? mix(c0, uColor, u / 0.25) : uColor;
  float ga = u < 0.25 ? mix(1.0, 0.55, u / 0.25) : mix(0.55, 0.0, (u - 0.25) / 0.75);
  float a = uAlpha * ga;
  outColor = vec4(rgb * a, a);
}
`;

function compileShader(gl, type, src) {
  const s = gl.createShader(type);
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    const msg = gl.getShaderInfoLog(s);
    gl.deleteShader(s);
    throw new Error("shader compile: " + msg);
  }
  return s;
}

function linkProgram(gl, vsSrc, fsSrc) {
  const p = gl.createProgram();
  const vs = compileShader(gl, gl.VERTEX_SHADER, vsSrc);
  const fs = compileShader(gl, gl.FRAGMENT_SHADER, fsSrc);
  gl.attachShader(p, vs);
  gl.attachShader(p, fs);
  gl.linkProgram(p);
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
    const msg = gl.getProgramInfoLog(p);
    gl.deleteProgram(p);
    throw new Error("program link: " + msg);
  }
  return p;
}

function makeUniforms(gl, prog, names) {
  const u = {};
  for (const n of names) u[n] = gl.getUniformLocation(prog, n);
  return u;
}

/** `null` when this machine cannot draw it; `why` hears the reason when the shaders are refused. */
export function createBrainGL(canvas, why = () => {}) {
  const gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: true, antialias: true, stencil: true });
  if (!gl) return null;

  const state = {
    gl,
    lost: false,
    texH: 0,
    nodeCount: 0,
    edgeCount: 0,
    projCount: 0,
    nodePosBuf: null,
    nodeStateBuf: null,
    projColorBuf: null,
    groupOffsets: null,
    groupCounts: null,
    beadOffsets: null,
    beadCounts: null,
    nodesDirty: true,
    edgesDirty: true,
    orderDirty: true,
    orderBuf: null,
    res: null,
  };

  function releaseGraphRes() {
    const r = state.res;
    if (!r) return;
    if (r.nodePosTex) { gl.deleteTexture(r.nodePosTex); r.nodePosTex = null; }
    if (r.nodeStateTex) { gl.deleteTexture(r.nodeStateTex); r.nodeStateTex = null; }
    if (r.projColorTex) { gl.deleteTexture(r.projColorTex); r.projColorTex = null; }
    if (r.edgeVbo) { gl.deleteBuffer(r.edgeVbo); r.edgeVbo = null; }
    if (r.beadVbo) { gl.deleteBuffer(r.beadVbo); r.beadVbo = null; }
    if (r.orderVbo) { gl.deleteBuffer(r.orderVbo); r.orderVbo = null; }
  }

  function initResources() {
    const edgeProg = linkProgram(gl, EDGE_VS, LINE_FS);
    const beadProg = linkProgram(gl, BEAD_VS, BEAD_FS);
    const nodeProg = linkProgram(gl, NODE_VS, NODE_FS);
    const pulseProg = linkProgram(gl, PULSE_VS, LINE_FS);
    const flareProg = linkProgram(gl, FLARE_VS, FLARE_FS);

    const quadSegVbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, quadSegVbo);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, -1, 0, 1, 1, -1, 1, 1]), gl.STATIC_DRAW);

    const quadCenterVbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, quadCenterVbo);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, -1, 1, 1, -1, 1, 1]), gl.STATIC_DRAW);

    const pulseVbo = gl.createBuffer();

    const commonNames = ["uNodePos", "uNodeState", "uTexW", "uCamPos", "uCamDist", "uTR", "uFov", "uScreen", "uView", "uFogBase", "uFogInv"];
    state.res = {
      edgeProg,
      edgeU: makeUniforms(gl, edgeProg, [...commonNames, "uBand", "uHalfWidth", "uColor", "uDpr"]),
      beadProg,
      beadU: makeUniforms(gl, beadProg, [...commonNames, "uColor"]),
      nodeProg,
      nodeU: makeUniforms(gl, nodeProg, [...commonNames, "uProjColor", "uFocusIdx", "uHoverIdx", "uFocusPi", "uMode", "uDpr"]),
      pulseProg,
      pulseU: makeUniforms(gl, pulseProg, ["uView", "uHalfWidth", "uColor", "uDpr"]),
      flareProg,
      flareU: makeUniforms(gl, flareProg, ["uCenter", "uRadius", "uView", "uColor", "uAlpha"]),
      quadSegVbo,
      quadCenterVbo,
      pulseVbo,
      edgeVao: gl.createVertexArray(),
      beadVao: gl.createVertexArray(),
      nodeVao: gl.createVertexArray(),
      pulseVao: gl.createVertexArray(),
      flareVao: gl.createVertexArray(),
      nodePosTex: null,
      nodeStateTex: null,
      projColorTex: null,
      edgeVbo: null,
      beadVbo: null,
      orderVbo: null,
    };

    gl.bindVertexArray(state.res.flareVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, quadCenterVbo);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);

    state.nodesDirty = true;
    state.edgesDirty = true;
    state.orderDirty = true;
    state.texH = 0;
  }

  try {
    initResources();
  } catch (e) {
    why(e.message);
    return null;
  }

  function makeDataTex(w, h, data) {
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, w, h, 0, gl.RGBA, gl.FLOAT, data);
    return tex;
  }

  function syncNodes(nodes, projects) {
    const r = state.res;
    const h = nodeTexHeight(nodes.length);
    const needRealloc = h !== state.texH || !r.nodePosTex || nodes.length !== state.nodeCount || projects.length !== state.projCount;

    state.nodePosBuf = packNodePos(nodes, state.nodePosBuf);
    state.nodeStateBuf = packNodeState(nodes, state.nodeStateBuf);

    if (needRealloc) {
      if (r.nodePosTex) gl.deleteTexture(r.nodePosTex);
      if (r.nodeStateTex) gl.deleteTexture(r.nodeStateTex);
      if (r.projColorTex) gl.deleteTexture(r.projColorTex);
      r.nodePosTex = makeDataTex(NODE_TEX_W, h, state.nodePosBuf);
      r.nodeStateTex = makeDataTex(NODE_TEX_W, h, state.nodeStateBuf);

      const pNeed = h * NODE_TEX_W * 4;
      const pBuf = state.projColorBuf && state.projColorBuf.length >= pNeed ? state.projColorBuf : new Float32Array(pNeed);
      for (let i = 0; i < nodes.length; i++) {
        const n = nodes[i], c = projects[n.pi].color, o = i * 4;
        pBuf[o] = c[0] / 255;
        pBuf[o + 1] = c[1] / 255;
        pBuf[o + 2] = c[2] / 255;
        pBuf[o + 3] = n.pi;
      }
      state.projColorBuf = pBuf;
      r.projColorTex = makeDataTex(NODE_TEX_W, h, pBuf);
      state.texH = h;
      state.nodeCount = nodes.length;
      state.projCount = projects.length;
    } else {
      gl.bindTexture(gl.TEXTURE_2D, r.nodePosTex);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, NODE_TEX_W, h, gl.RGBA, gl.FLOAT, state.nodePosBuf);
      gl.bindTexture(gl.TEXTURE_2D, r.nodeStateTex);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, NODE_TEX_W, h, gl.RGBA, gl.FLOAT, state.nodeStateBuf);
    }
    state.nodesDirty = false;
  }

  function syncEdges(edges, projects) {
    const r = state.res;
    const packed = packEdges(edges, projects.length);
    state.groupOffsets = packed.groupOffsets;
    state.groupCounts = packed.groupCounts;
    state.beadOffsets = packed.beadOffsets;
    state.beadCounts = packed.beadCounts;
    state.edgeCount = edges.length;

    if (r.edgeVbo) gl.deleteBuffer(r.edgeVbo);
    r.edgeVbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, r.edgeVbo);
    gl.bufferData(gl.ARRAY_BUFFER, packed.segData, gl.STATIC_DRAW);

    if (r.beadVbo) gl.deleteBuffer(r.beadVbo);
    r.beadVbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, r.beadVbo);
    gl.bufferData(gl.ARRAY_BUFFER, packed.beadData, gl.STATIC_DRAW);

    // Setup edge VAO base quad attribute
    gl.bindVertexArray(r.edgeVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, r.quadSegVbo);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);

    // Setup bead VAO base quad attribute
    gl.bindVertexArray(r.beadVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, r.quadCenterVbo);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindVertexArray(null);

    state.edgesDirty = false;
  }

  function syncOrder(order) {
    const r = state.res;
    if (!r.orderVbo || !state.orderBuf || state.orderBuf.length !== order.length) {
      state.orderBuf = new Float32Array(order.length);
      if (r.orderVbo) gl.deleteBuffer(r.orderVbo);
      r.orderVbo = gl.createBuffer();
      gl.bindVertexArray(r.nodeVao);
      gl.bindBuffer(gl.ARRAY_BUFFER, r.quadCenterVbo);
      gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
      gl.bindBuffer(gl.ARRAY_BUFFER, r.orderVbo);
      gl.enableVertexAttribArray(1);
      gl.vertexAttribPointer(1, 1, gl.FLOAT, false, 0, 0);
      gl.vertexAttribDivisor(1, 1);
      gl.bindVertexArray(null);
    }
    for (let i = 0; i < order.length; i++) state.orderBuf[i] = order[i];
    gl.bindBuffer(gl.ARRAY_BUFFER, r.orderVbo);
    gl.bufferData(gl.ARRAY_BUFFER, state.orderBuf, gl.DYNAMIC_DRAW);
    state.orderDirty = false;
  }

  function setCommon(u, cam, tr, fov, screenX, screenY, W, H, fogBase, fogInv) {
    const r = state.res;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, r.nodePosTex);
    gl.uniform1i(u.uNodePos, 0);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, r.nodeStateTex);
    gl.uniform1i(u.uNodeState, 1);
    gl.uniform1i(u.uTexW, NODE_TEX_W);
    gl.uniform3f(u.uCamPos, cam.tx, cam.ty, cam.tz);
    gl.uniform1f(u.uCamDist, cam.dist);
    gl.uniform4f(u.uTR, tr[0], tr[1], tr[2], tr[3]);
    gl.uniform1f(u.uFov, fov);
    gl.uniform2f(u.uScreen, screenX, screenY);
    gl.uniform2f(u.uView, W, H);
    gl.uniform1f(u.uFogBase, fogBase);
    gl.uniform1f(u.uFogInv, fogInv);
  }

  function bindEdgeAttribs(byteOffset) {
    const r = state.res;
    const stride = SEG_STRIDE * 4;
    gl.bindBuffer(gl.ARRAY_BUFFER, r.edgeVbo);
    gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 1, gl.FLOAT, false, stride, byteOffset); gl.vertexAttribDivisor(1, 1);
    gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 1, gl.FLOAT, false, stride, byteOffset + 4); gl.vertexAttribDivisor(2, 1);
    gl.enableVertexAttribArray(3); gl.vertexAttribPointer(3, 1, gl.FLOAT, false, stride, byteOffset + 8); gl.vertexAttribDivisor(3, 1);
    gl.enableVertexAttribArray(4); gl.vertexAttribPointer(4, 1, gl.FLOAT, false, stride, byteOffset + 12); gl.vertexAttribDivisor(4, 1);
    gl.enableVertexAttribArray(5); gl.vertexAttribPointer(5, 3, gl.FLOAT, false, stride, byteOffset + 16); gl.vertexAttribDivisor(5, 1);
    gl.enableVertexAttribArray(6); gl.vertexAttribPointer(6, 3, gl.FLOAT, false, stride, byteOffset + 28); gl.vertexAttribDivisor(6, 1);
    gl.enableVertexAttribArray(7); gl.vertexAttribPointer(7, 2, gl.FLOAT, false, stride, byteOffset + 40); gl.vertexAttribDivisor(7, 1);
  }

  function bindBeadAttribs(byteOffset) {
    const r = state.res;
    const stride = BEAD_STRIDE * 4;
    gl.bindBuffer(gl.ARRAY_BUFFER, r.beadVbo);
    gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 1, gl.FLOAT, false, stride, byteOffset); gl.vertexAttribDivisor(1, 1);
    gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 1, gl.FLOAT, false, stride, byteOffset + 4); gl.vertexAttribDivisor(2, 1);
    gl.enableVertexAttribArray(3); gl.vertexAttribPointer(3, 1, gl.FLOAT, false, stride, byteOffset + 8); gl.vertexAttribDivisor(3, 1);
    gl.enableVertexAttribArray(4); gl.vertexAttribPointer(4, 3, gl.FLOAT, false, stride, byteOffset + 12); gl.vertexAttribDivisor(4, 1);
  }

  return {
    markNodesDirty() { state.nodesDirty = true; },
    markEdgesDirty() { state.edgesDirty = true; },
    markOrderDirty() { state.orderDirty = true; },
    get lost() { return state.lost; },
    set lost(v) { state.lost = v; },
    restore() {
      state.lost = false;
      initResources();
    },
    draw({ nodes, edges, projects, order, pulses, cam, tr, fov, screenX, screenY, W, H, dpr, focusIdx, hoverIdx, focusPi, fogBase, fogInv }) {
      if (state.lost || W <= 0 || H <= 0) return;
      if (state.nodesDirty || nodes.length !== state.nodeCount || projects.length !== state.projCount) syncNodes(nodes, projects);
      if (state.edgesDirty || edges.length !== state.edgeCount) syncEdges(edges, projects);
      if (state.orderDirty || !state.orderBuf || order.length !== state.orderBuf.length) syncOrder(order);

      const r = state.res;
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clearStencil(0);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

      // 1. Fibres: stencil prevents double-blending where segments in the same bucket cross.
      gl.enable(gl.STENCIL_TEST);
      gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE);
      gl.useProgram(r.edgeProg);
      setCommon(r.edgeU, cam, tr, fov, screenX, screenY, W, H, fogBase, fogInv);
      gl.uniform1f(r.edgeU.uDpr, dpr);
      gl.bindVertexArray(r.edgeVao);

      let stencilRef = 1;
      for (let bd = 0; bd < 4; bd++) {
        gl.uniform1i(r.edgeU.uBand, bd);
        for (let wb = 0; wb < 4; wb++) {
          gl.uniform1f(r.edgeU.uHalfWidth, WID[wb] * 0.5);
          for (let pi = 0; pi < projects.length; pi++) {
            const g = pi * 4 + wb;
            const count = state.groupCounts[g];
            if (!count) continue;
            if (stencilRef > 255) {
              gl.clear(gl.STENCIL_BUFFER_BIT);
              stencilRef = 1;
            }
            gl.stencilFunc(gl.NOTEQUAL, stencilRef, 0xff);
            const [cr, cg, cb, ca] = fibreColorRgba(projects[pi].color, bd, wb, focusPi >= 0 && pi !== focusPi);
            gl.uniform4f(r.edgeU.uColor, cr, cg, cb, ca);
            bindEdgeAttribs(state.groupOffsets[g] * SEG_STRIDE * 4);
            gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, count);
            stencilRef++;
          }
        }
      }
      gl.disable(gl.STENCIL_TEST);

      // 2. Beads
      gl.useProgram(r.beadProg);
      setCommon(r.beadU, cam, tr, fov, screenX, screenY, W, H, fogBase, fogInv);
      gl.bindVertexArray(r.beadVao);
      for (let pi = 0; pi < projects.length; pi++) {
        const count = state.beadCounts[pi];
        if (!count) continue;
        const c = projects[pi].color;
        const a = focusPi >= 0 && pi !== focusPi ? 0.2 : 0.6;
        gl.uniform4f(r.beadU.uColor, Math.min(255, c[0] + 50) / 255, Math.min(255, c[1] + 50) / 255, Math.min(255, c[2] + 50) / 255, a);
        bindBeadAttribs(state.beadOffsets[pi] * BEAD_STRIDE * 4);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, count);
      }

      // 3. Nodes back to front, each dot over its own halo; then the focus/hover ring
      if (nodes.length > 0) {
        gl.useProgram(r.nodeProg);
        setCommon(r.nodeU, cam, tr, fov, screenX, screenY, W, H, fogBase, fogInv);
        gl.activeTexture(gl.TEXTURE2);
        gl.bindTexture(gl.TEXTURE_2D, r.projColorTex);
        gl.uniform1i(r.nodeU.uProjColor, 2);
        gl.uniform1f(r.nodeU.uFocusIdx, focusIdx);
        gl.uniform1f(r.nodeU.uHoverIdx, hoverIdx);
        gl.uniform1f(r.nodeU.uFocusPi, focusPi);
        gl.uniform1f(r.nodeU.uDpr, dpr);
        gl.bindVertexArray(r.nodeVao);

        gl.uniform1i(r.nodeU.uMode, 0);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, order.length);

        if (focusIdx >= 0 || hoverIdx >= 0) {
          gl.uniform1i(r.nodeU.uMode, 2);
          gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, order.length);
        }
      }

      // 4. Pulses & flares (additive)
      if (pulses && pulses.length > 0) {
        gl.blendFunc(gl.ONE, gl.ONE);
        gl.bindVertexArray(r.pulseVao);
        for (let i = 0; i < pulses.length; i++) {
          const p = pulses[i];
          if (p.segs.length) {
            gl.useProgram(r.pulseProg);
            gl.uniform2f(r.pulseU.uView, W, H);
            gl.uniform1f(r.pulseU.uHalfWidth, p.lineWidth * 0.5);
            gl.uniform1f(r.pulseU.uDpr, dpr);
            gl.uniform4f(r.pulseU.uColor, p.r, p.g, p.b, p.alpha);
            gl.bindBuffer(gl.ARRAY_BUFFER, r.quadSegVbo);
            gl.enableVertexAttribArray(0);
            gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
            gl.bindBuffer(gl.ARRAY_BUFFER, r.pulseVbo);
            gl.bufferData(gl.ARRAY_BUFFER, p.segs, gl.DYNAMIC_DRAW);
            gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 16, 0); gl.vertexAttribDivisor(1, 1);
            gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 2, gl.FLOAT, false, 16, 8); gl.vertexAttribDivisor(2, 1);
            gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, p.segs.length / 4);
          }
          if (p.flareRadius > 0) {
            gl.useProgram(r.flareProg);
            gl.bindVertexArray(r.flareVao);
            gl.uniform2f(r.flareU.uView, W, H);
            gl.uniform2f(r.flareU.uCenter, p.fx, p.fy);
            gl.uniform1f(r.flareU.uRadius, p.flareRadius);
            gl.uniform3f(r.flareU.uColor, p.fr, p.fg, p.fb);
            gl.uniform1f(r.flareU.uAlpha, p.flareAlpha);
            gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
            gl.bindVertexArray(r.pulseVao);
          }
        }
      }

      gl.bindVertexArray(null);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    },
  };
}
