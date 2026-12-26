// The crew: who is out, how big, and what they look like. The figures are the HUD's own: each has a colour that goes with
// the program it works for, and none is a copy of that program's mascot or logo. An agent without one is a round figure.

/** The room between two modules. Nothing of the crew may be higher. */
export const GAP = 22;

/** The size of a pixel by rank: the session itself, its helper, a helper's helper, and those further down. */
export const sizeOf = (depth) => [2, 1.5, 1][depth] ?? 0.75;

/** One for each session that is open and one for each helper at work: Map of key -> { agent, P, guard }. */
export function crewOf(state) {
  const want = new Map(), agentOf = (x) => x.agent || "claude";   // an older HUD on the other computer does not say
  const asks = (x) => state.permissions.some((q) => q.session_id === x.id && agentOf(q) === agentOf(x) && (q.machine ?? x.machine) === x.machine);
  for (const x of state.sessions) {
    if (x.phase === "idle") continue;
    const agent = agentOf(x), key = `${x.machine}:${agent}:${x.id}`;
    want.set(`s:${key}`, { agent, P: sizeOf(0), guard: asks(x) });
    for (const a of x.agents) want.set(`a:${key}:${a.id}`, { agent, P: sizeOf(a.depth ?? 1), guard: false });
  }
  if (state.permissions.length && ![...want.values()].some((w) => w.guard)) { const first = want.values().next().value; if (first) first.guard = true; }   // someone always flags a request
  return want;
}

/* A figure is 14 pixels wide and 9 high: 7 rows of body, and feet that are 2 high, or 1 when lifted. With `fine` its
   drawing has two pixels for each of these. Feet of `a` and `b` are lifted in turn. */

/** Neighbours of one colour as one rectangle, worked out once: [x, y, width, letter]. */
const runs = (rows) => rows.flatMap((row, y) => [...row.matchAll(/([^.])\1*/g)].map((m) => [m.index, y, m[0].length, m[1]]));
const figure = ({ rows, up, feet, ...more }) => ({ ...more, body: runs(rows), flying: runs(rows.map((r, y) => up[y] ?? r)), feet: runs([feet]) });

/** Two upright eyes. */
const upright = (colour, wide) => (px, look, eyes) => {
  for (const x of [4, 9]) {
    if (eyes === "shut") px(x - 1, 3, colour, 2, 1);
    else if (eyes === "blink") px(x + look, 3, colour, 1, 1);
    else if (eyes === "wide") px(x, wide, colour, 1, 3);
    else px(x + look, 2, colour, 1, 2);
  }
};

/** Two eyes on the fine grid, at these columns: two wide and `h` high from row `y`. */
const pair = (colour, at, y, h) => (px, look, eyes) => {
  for (const x of at) {
    if (eyes === "shut") px(x - 1, y + h - 1, colour, 4, 1);
    else if (eyes === "blink") px(x + look, y + h - 1, colour, 2, 1);
    else if (eyes === "wide") px(x, y - 1, colour, 2, h + 2);
    else px(x + look, y, colour, 2, h);
  }
};

const FIGURES = new Map(Object.entries({
  // Claude: a warm, sharp-eared one with a pale belly
  claude: figure({
    fine: true,
    colours: { C: "#E08A5B", D: "#B65F3C", L: "#F6D9BD", a: "#B65F3C", b: "#B65F3C" },
    rows: [
      "....CC................CC....",
      "....CCCC............CCCC....",
      "....CDCCCCCCCCCCCCCCCCDC....",
      "....CCCCCCCCCCCCCCCCCCCC....",
      "...CCCCCCCCCCCCCCCCCCCCCC...",
      "...CCCCCCCCCCCCCCCCCCCCCC...",
      "...CCCCCCCCCCCCCCCCCCCCCC...",
      "...CCCCCCCCCCCCCCCCCCCCCC...",
      "...CCCCCCCCCDDDDCCCCCCCCC...",
      "....CCCCCCCCCDDCCCCCCCCC....",
      ".....CCCCCCCCCCCCCCCCCC.....",
      "....DDCCCLLLLLLLLLLCCCDD....",
      "...DD.CCLLLLLLLLLLLLCC.DD...",
      "......CCLLLLLLLLLLLLCC......",
      "......CCCLLLLLLLLLLCCC......",
      ".......CCCCCCCCCCCCCC.......",
    ],
    up: { 9: "DD..CCCCCCCCCDDCCCCCCCCC..DD", 10: ".DDDDCCCCCCCCCCCCCCCCCCDDDD.", 11: "......CCCLLLLLLLLLLCCC......", 12: "......CCLLLLLLLLLLLLCC......" },
    feet: "........aaaa....bbbb........",
    eyes: pair("#2B140B", [8, 18], 4, 3),
  }),
  // Codex: a small screen on legs, with an aerial; its eyes are a cursor and what it has just typed
  codex: figure({
    fine: true,
    colours: { I: "#7C86F0", J: "#565FC9", S: "#171B3A", Y: "#F2C879", a: "#565FC9", b: "#565FC9" },
    rows: [
      ".............YY.............",
      ".............JJ.............",
      "....IIIIIIIIIIIIIIIIIIII....",
      "...IIIIIIIIIIIIIIIIIIIIII...",
      "...IISSSSSSSSSSSSSSSSSSII...",
      "...IISSSSSSSSSSSSSSSSSSII...",
      "...IISSSSSSSSSSSSSSSSSSII...",
      "...IISSSSSSSSSSSSSSSSSSII...",
      "...IISSSSSSSSSSSSSSSSSSII...",
      "...IISSSSSSSSSSSSSSSSSSII...",
      "...IIIIIIIIIIIIIIIIIIIIII...",
      ".JJIIIIIIIIIIIIIIIIIIIIIIJJ.",
      ".JJ.JJJJJJJJJJJJJJJJJJJJ.JJ.",
      "...........IIIIII...........",
      ".........IIIIIIIIII.........",
      ".........JJJJJJJJJJ.........",
    ],
    up: { 8: ".JJIISSSSSSSSSSSSSSSSSSIIJJ.", 9: ".JJIISSSSSSSSSSSSSSSSSSIIJJ.", 11: "...IIIIIIIIIIIIIIIIIIIIII...", 12: "....JJJJJJJJJJJJJJJJJJJJ...." },
    feet: ".........aaa....bbb.........",
    eyes(px, look, eyes) {
      const c = "#A9F0DC", x = 2 * look;
      if (eyes === "shut" || eyes === "blink") { px(8, 8, c, 4, 1); px(16, 8, c, 4, 1); }
      else if (eyes === "wide") { px(9, 5, c, 2, 4); px(17, 5, c, 2, 4); }
      else { px(9 + x, 5, c, 3, 4); px(16 + x, 8, c, 4, 1); }
    },
  }),
  // Antigravity: a little planet that hovers on two flames
  antigravity: figure({
    fine: true,
    colours: { V: "#8D7BF0", U: "#6B8CF5", T: "#4FB0E8", R: "#F3D17C", a: "#F39A5B", b: "#F39A5B" },
    rows: [
      "..........VVVVVVVV..........",
      ".......VVVVVVVVVVVVVV.......",
      "......VVVVVVVVVVVVVVVV......",
      ".....VVVVVVVVVVVVVVVVVV.....",
      ".....VVVVVVVVVVVVVVVVVV.....",
      "....UUUUUUUUUUUUUUUUUUUU....",
      "....UUUUUUUUUUUUUUUUUUUU....",
      "....UUUUUUUUUUUUUUUUUUUU.RR.",
      "....UUUUUUUUUUUUUUUUUUUURRRR",
      ".RRRUUUUUUUUUUUUUUURRRRRRR..",
      "RRRRRRRRRRRRRRRRRRRRRR......",
      ".RRRRRRRRRRRRRTTTTTTTT......",
      "......TTTTTTTTTTTTTTTT......",
      ".......TTTTTTTTTTTTTT.......",
      "..........TTTTTTTT..........",
    ],
    up: {},
    feet: ".........aaa....bbb.........",
    eyes: pair("#17143A", [9, 17], 4, 3),
  }),
  // Qwen Code: a broad-nosed river animal with a leaf on its head and a violet scarf
  qwen: figure({
    fine: true,
    colours: { B: "#B08457", D: "#7C5636", N: "#3A2517", G: "#7FBF6A", V: "#8468E8", W: "#6A4FD0", a: "#7C5636", b: "#7C5636" },
    rows: [
      ".............GGGG...........",
      "............GGGG............",
      ".....DD....BBGBBB....DD.....",
      ".....DDBBBBBBBBBBBBBBDD.....",
      "....BBBBBBBBBBBBBBBBBBBB....",
      "....BBBBBBBBBBBBBBBBBBBB....",
      "....BBBBBBBBBBBBBBBBBBBB....",
      "....BBBBBDDDDDDDDDDBBBBB....",
      "....BBBBDDNNDDDDNNDDBBBB....",
      ".....BBBDDDDDDDDDDDDBBB.....",
      "......VVVVVVVVVVVVVVVV......",
      ".....VVVVVVVVVVVVVVVVVV.....",
      "....BBBBBBBBBBBBBWVVBBBB....",
      "....BBBBBBBBBBBBBWVVBBBB....",
      "....BBBBBBBBBBBBBBVVBBBB....",
      ".....BBBBBBBBBBBBBBBBBB.....",
    ],
    up: { 11: ".DDDDVVVVVVVVVVVVVVVVVVDDDD." },
    feet: ".......aaaa......bbbb.......",
    eyes: pair("#2A190E", [7, 19], 4, 2),
  }),
}));

const ROUND = figure({
  rows: ["......oo......", "...oooooooo...", "..oooooooooo..", "..oooooooooo..", "..oooooooooo..", "..oooooooooo..", "...oooooooo..."],
  up: { 2: "oooooooooooooo", 3: "oooooooooooooo" },
  feet: "...aa....bb...",
  eyes: upright("#10161C", 2),
});
const COLOURS = ["#5FB8A8", "#E3B64F", "#D9799E", "#8CC46B", "#9A86D9"];
const colourOf = (agent) => { let h = 0; for (const c of agent) h = (h * 31 + c.charCodeAt(0)) >>> 0; return agent === "opencode" ? "#C9CDD2" : COLOURS[h % COLOURS.length]; };

/** Draws the figure of `agent` standing on (0,0) with pixels of size `P`. `eyes`: "open", "blink", "shut" or "wide". */
export function drawFigure(ctx, agent, P, { flying, low, moving, lift, look = 0, eyes = "open" }) {
  const f = FIGURES.get(agent) ?? ROUND, one = f.colours ? null : colourOf(agent), k = f.fine ? 2 : 1, u = P / k;
  const left = -7 * P, top = -9 * P + (low ? P : 0);
  const px = (x, y, colour, w, h) => { ctx.fillStyle = colour; ctx.fillRect(left + x * u, top + y * u, w * u + 0.15, h * u + 0.15); };   // a little over, so that no seam shows
  for (const [x, , w, foot] of f.feet) {
    const up = low || flying || (moving && (foot === "b") === !!lift);
    px(x, 7 * k, one ?? f.colours[foot] ?? f.colours.o, w, up ? k : 2 * k);
  }
  for (const [x, y, w, c] of flying ? f.flying : f.body) px(x, y, one ?? f.colours[c], w, 1);
  f.eyes(px, moving ? 1 : look, eyes);
}
