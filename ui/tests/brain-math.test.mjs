import test from "node:test";
import assert from "node:assert";
import { zoomShift, fitCamera, frameGap, mergeGraph } from "../brain-math.js";

const FOV = 780, W = 1200, H = 800;
// copy of project() from brain.html; returns screen position of a world point
function proj(p, cam) {
  const cy = Math.cos(cam.yaw), sy = Math.sin(cam.yaw), cp = Math.cos(cam.pitch), sp = Math.sin(cam.pitch);
  const x = p[0] - cam.tx, y = p[1] - cam.ty, z = p[2] - cam.tz;
  const x1 = x * cy - z * sy, z1 = x * sy + z * cy, y1 = y * cp - z1 * sp, z2 = y * sp + z1 * cp, d = z2 + cam.dist;
  const s = FOV / d;
  return [W / 2 + x1 * s, H / 2 + y1 * s];
}

test("cursor_point_stays_under_cursor", () => {
  const yaw = 0.6, pitch = 0.28, dist = 1500, newDist = 900, dx = 200, dy = -120;
  const cam = { yaw, pitch, dist, tx: 40, ty: -25, tz: 70 };
  // world point under the cursor at target depth (camera space (dx,dy,0)*dist/FOV)
  const X1 = dx * dist / FOV, Y1 = dy * dist / FOV;
  const y = Math.cos(pitch) * Y1, z1 = -Math.sin(pitch) * Y1;
  const p = [cam.tx + Math.cos(yaw) * X1 + Math.sin(yaw) * z1, cam.ty + y, cam.tz - Math.sin(yaw) * X1 + Math.cos(yaw) * z1];
  const before = proj(p, cam);
  assert.ok(Math.abs(before[0] - (W / 2 + dx)) < 0.5 && Math.abs(before[1] - (H / 2 + dy)) < 0.5);
  const [sx, sy, sz] = zoomShift({ dx, dy, dist, newDist, fov: FOV, yaw, pitch });
  const after = proj(p, { ...cam, tx: cam.tx + sx, ty: cam.ty + sy, tz: cam.tz + sz, dist: newDist });
  assert.ok(Math.abs(after[0] - (W / 2 + dx)) < 0.5, `x ${after[0]}`);
  assert.ok(Math.abs(after[1] - (H / 2 + dy)) < 0.5, `y ${after[1]}`);
});

test("centre_cursor_means_no_shift", () => {
  assert.deepStrictEqual(zoomShift({ dx: 0, dy: 0, dist: 1500, newDist: 900, fov: FOV, yaw: 0.6, pitch: 0.28 }).map((v) => v + 0), [0, 0, 0]);
});

test("no_zoom_means_no_shift", () => {
  assert.deepStrictEqual(zoomShift({ dx: 200, dy: -120, dist: 1500, newDist: 1500, fov: FOV, yaw: 0.6, pitch: 0.28 }).map((v) => v + 0), [0, 0, 0]);
});

test("fitCamera_keeps_base_fov_when_not_embedded", () => {
  const res = fitCamera({ width: 320, height: 180, baseFov: 780, embed: false, legendWidth: 180 });
  assert.strictEqual(res.fov, 780);
  assert.strictEqual(res.availW, 140);
  assert.strictEqual(res.cx, 70);
  assert.strictEqual(res.cy, 90);
});

test("fitCamera_scales_down_for_small_embedded_frames_and_caps_when_large", () => {
  const small = fitCamera({ width: 420, height: 210, baseFov: 780, embed: true, legendWidth: 0, refSize: 840 });
  assert.strictEqual(small.fov, 195);
  assert.strictEqual(small.cx, 210);
  assert.strictEqual(small.cy, 105);

  const large = fitCamera({ width: 1200, height: 960, baseFov: 780, embed: true, legendWidth: 0, refSize: 840 });
  assert.strictEqual(large.fov, 780);
  assert.strictEqual(large.cx, 600);
  assert.strictEqual(large.cy, 480);
});

test("fitCamera_reserves_legend_width_and_centres_in_remaining_space", () => {
  const res = fitCamera({ width: 500, height: 400, baseFov: 780, embed: true, legendWidth: 200, refSize: 840 });
  assert.strictEqual(res.availW, 300);
  assert.strictEqual(res.cx, 150);
  assert.strictEqual(res.cy, 200);
  assert.ok(Math.abs(res.fov - 780 * (300 / 840)) < 1e-9);
});

test("fitCamera_centres_on_full_width_when_legend_is_collapsed", () => {
  const res = fitCamera({ width: 500, height: 400, baseFov: 780, embed: true, legendWidth: 0, refSize: 840 });
  assert.strictEqual(res.availW, 500);
  assert.strictEqual(res.cx, 250);
  assert.ok(Math.abs(res.fov - 780 * (400 / 840)) < 1e-9);
});

test("fitCamera_handles_zero_and_oversized_legend_safely", () => {
  const zero = fitCamera({ width: 0, height: -50, baseFov: 780, embed: true, legendWidth: 100 });
  assert.strictEqual(zero.availW, 0);
  assert.strictEqual(zero.fov, 1);
  assert.strictEqual(zero.cy, 0);

  const clamped = fitCamera({ width: 200, height: 200, baseFov: 780, embed: true, legendWidth: 250, refSize: 840 });
  assert.strictEqual(clamped.availW, 80);
  assert.strictEqual(clamped.cx, 40);
  assert.ok(Number.isFinite(clamped.fov) && clamped.fov >= 1);
});

test("fitCamera_and_zoomShift_keep_cursor_point_stationary_in_small_embed", () => {
  const width = 360, height = 220, legendWidth = 36;
  const { fov, cx, cy } = fitCamera({ width, height, baseFov: 780, embed: true, legendWidth });
  const yaw = 0.6, pitch = 0.28, dist = 1050, newDist = 700;
  const cursorX = 190, cursorY = 65;
  const dx = cursorX - cx, dy = cursorY - cy;
  const cam = { yaw, pitch, dist, tx: 15, ty: -10, tz: 25 };

  const projectAt = (p, c) => {
    const cY = Math.cos(c.yaw), sY = Math.sin(c.yaw), cP = Math.cos(c.pitch), sP = Math.sin(c.pitch);
    const x = p[0] - c.tx, y = p[1] - c.ty, z = p[2] - c.tz;
    const x1 = x * cY - z * sY, z1 = x * sY + z * cY, y1 = y * cP - z1 * sP, z2 = y * sP + z1 * cP, d = z2 + c.dist;
    const s = fov / d;
    return [cx + x1 * s, cy + y1 * s];
  };

  const X1 = dx * dist / fov, Y1 = dy * dist / fov;
  const y = Math.cos(pitch) * Y1, z1 = -Math.sin(pitch) * Y1;
  const p = [cam.tx + Math.cos(yaw) * X1 + Math.sin(yaw) * z1, cam.ty + y, cam.tz - Math.sin(yaw) * X1 + Math.cos(yaw) * z1];
  const before = projectAt(p, cam);
  assert.ok(Math.abs(before[0] - cursorX) < 0.5 && Math.abs(before[1] - cursorY) < 0.5);

  const [sx, sy, sz] = zoomShift({ dx, dy, dist, newDist, fov, yaw, pitch });
  const after = projectAt(p, { ...cam, tx: cam.tx + sx, ty: cam.ty + sy, tz: cam.tz + sz, dist: newDist });
  assert.ok(Math.abs(after[0] - cursorX) < 0.5, `x ${after[0]}`);
  assert.ok(Math.abs(after[1] - cursorY) < 0.5, `y ${after[1]}`);
});

test("frameGap_uses_50fps_when_busy_and_12fps_when_idle_or_calm", () => {
  assert.strictEqual(frameGap({ busy: true }), 1 / 50);
  assert.strictEqual(frameGap({ busy: true, calm: false }), 1 / 50);
  assert.strictEqual(frameGap({ busy: false }), 1 / 12);
  assert.strictEqual(frameGap(), 1 / 12);
  assert.strictEqual(frameGap({ busy: true, calm: true }), 1 / 12);
  assert.strictEqual(frameGap({ busy: false, calm: true }), 1 / 12);
  assert.ok(frameGap({ busy: false }) > frameGap({ busy: true }));
  assert.ok(frameGap({ busy: false }) < 0.25);
});

test("mergeGraph fills in the projects that did not change", () => {
  const p = { root: "/p", files: [{ path: "a", size: 1 }], bytes: 1 }, q = { root: "/q", files: [], bytes: 0 };
  const first = mergeGraph(null, { version: "r-1", projects: [p, q], touches: [] });
  assert.deepEqual(first.projects, [p, q]);
  const q2 = { root: "/q", files: [{ path: "b", size: 2 }], bytes: 2 };
  const second = mergeGraph(first, { version: "r-2", projects: [{ root: "/p", same: true }, q2], touches: [] });
  assert.deepEqual(second.projects, [{ ...p, same: true }, q2]);
  assert.equal(second.version, "r-2");
  const third = mergeGraph(second, { version: "r-2", projects: [{ root: "/q", same: true }, { root: "/p", same: true }], touches: [] });
  assert.deepEqual(third.projects, [{ ...q2, same: true }, { ...p, same: true }]);
});

test("mergeGraph gives up when it lacks a project the server thinks it has", () => {
  assert.equal(mergeGraph({ projects: [] }, { projects: [{ root: "/p", same: true }], touches: [] }), null);
  assert.equal(mergeGraph(null, { projects: [{ root: "/p", same: true }], touches: [] }), null);
});
