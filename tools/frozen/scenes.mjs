// Made-up answers for the dashboard: one scene for each part of the page that a change could break.
export const NOW = new Date(2026, 11, 23, 9, 53, 20) / 1000;   // the page's clock stands still here, at the same hour in every time zone

const use = (n) => ({ input: n, output: n * 2, cache_write: 0, cache_read: n * 40, weighted: n * 10 });
const session = (id, project, phase, ago, more = {}) => ({ id, project, cwd: `/work/${project}`, title: `Work on ${project}`, phase, last_ts: NOW - ago, tasks: [], agents: [], machine: "Desk", ...more });
const state = {
  now: NOW, machine: "Desk", permissions: [], settings_rev: 1, wallpaper_luma: 0.3,
  sessions: [
    session("s1", "garden", "working", 4, { tasks: [{ content: "Plan", active: "Planning", status: "completed" }, { content: "Water the beds", active: "Watering the beds", status: "in_progress" }, { content: "Report", active: "Reporting", status: "pending" }], agents: [{ id: "a1", type: "Explore", desc: "Look for weeds", started: NOW - 30 }] }),
    session("s2", "kitchen", "waiting", 70),
    session("s3", "garage", "working", 20, { machine: "Lap" }),
  ],
  usage: { five_hour: use(800), week: use(9000) },
  usage_by_machine: { Desk: { five_hour: use(500), week: use(6000) }, Lap: { five_hour: use(300), week: use(3000) } },
  peers: [{ name: "Lap", online: true }, { name: "Shed", online: false }],
  budgets: { five_hour: 20000, week: 200000 },
  limits: { five_hour: { pct: 42, resets_at: new Date((NOW + 5400) * 1000).toISOString() }, week: { pct: 63, resets_at: new Date((NOW + 2.5 * 86400) * 1000).toISOString() } },
};
const past = (id, project, ago, more = {}) => ({ id, project, cwd: `/work/${project}`, title: `Work on ${project}`, last_ts: NOW - ago, phase: "idle", live: false, done: 2, total: 3, last_task: null, machine: "Desk", ...more });
const status = (stage, next, milestones = []) => ({ stage, next, milestones, done: milestones.filter((m) => m.done).length, total: milestones.length });
const song = { ok: true, open: true, title: "A Long Song About Nothing", artist: "The Placeholders", album: "Lorem", playing: false, position: 61, duration: 214, age: 0, machine: "Desk" };
const answers = {
  state,
  history: { sessions: [past("s1", "garden", 4, { live: true, phase: "working" }), past("h2", "garage", 7200, { machine: "Lap" }), past("h3", "attic", 200000)] },
  projects: { projects: [
    { name: "garden", root: "/work", mtime: NOW - 500, status: status("development", "Plant the beans", [{ text: "Beds dug", due: "2026-12-20", done: true }, { text: "Beans planted", due: "2026-12-26", done: false }]) },
    { name: "garage", root: "/work", mtime: NOW - 9000, status: status("planning", "Buy shelves", [{ text: "Shelves up", due: "2026-12-21", done: false }]) },
    { name: "attic", root: "/work", mtime: NOW - 300000, status: null },
  ] },
  system: { cpu: 23.4, mem_used: 18 * 2 ** 30, mem_total: 32 * 2 ** 30, cpu_temp: 61, gpu_temp: 55 },
  media: song,
  "media?from=Lap": { ok: true, open: false, machine: "Lap" },
  "state?for=module": { ...state, sessions: state.sessions.map(({ cwd, ...s }) => s) },
  "activity?for=module": { items: [{ ts: NOW - 40, kind: "edit", path: "beds.md", project: "garden", session: "s1" }, { ts: NOW - 400, kind: "read", path: "shelves.md", project: "garage", session: "s3" }] },
  "git?for=module": { projects: [{ name: "garden", branch: "main", dirty: 3, ahead: 1, behind: 0, subject: "Dig the beds", ts: NOW - 4000 }] },
  "usage/series?for=module": { bucket_secs: 3600, points: Array.from({ length: 24 }, (_, i) => ({ t: NOW - (24 - i) * 3600, weighted: ((i * 37) % 11) * 1000 })) },
};
const own = (id, type, h) => ({ id, type, h });
const layout = { v: 4, head: 72, cols: [
  { w: 0.3, mods: [own("need", "need", 0.4), own("todo", "todo", 0.35), own("vitals", "vitals", 0.25)] },
  { w: 0.4, mods: [own("resume", "resume", 0.55), own("usage-chart-1", "usage-chart", 0.45)] },
  { w: 0.3, mods: [own("music", "music", 0.3), own("brain", "brain", 0.3), own("clock-1", "clock", 0.2), own("usage-1", "usage", 0.2)] },
] };
const frames = { ...layout, cols: [
  { w: 0.34, mods: [own("need", "need", 0.4), own("activity-1", "activity", 0.3), own("agents-1", "agents", 0.3)] },
  { w: 0.33, mods: [own("git-1", "git", 0.5), own("chart-1", "usage-chart", 0.5)] },
  { w: 0.33, mods: [own("machines-1", "machines", 0.35), own("notes-1", "notes", 0.35), own("vitals", "vitals", 0.3)] },
] };

const ask = (id, tool, more) => ({ id, machine: "Desk", session_id: "s1", tool, detail: "", description: "", cwd: "/work/garden", created: NOW - 5, ...more });
const shell = ask("p1", "Bash", { detail: "sudo rm -r old-beds", card: { kind: "shell", title: "Run a command", risks: ["Runs as administrator (sudo)", "Deletes files"], fields: [{ label: "Command", value: "sudo rm -r old-beds", mono: true }], always: [{ id: 0, label: "Always allow rm here", detail: "Bash(rm:*)" }] } });
const LONG = "for bed in north south east west; do\n  mkdir -p beds/$bed\n  cp plans/$bed.md beds/$bed/plan.md\n  node tools/count-seeds.mjs beds/$bed/plan.md >> seeds.txt\ndone\nsort -u seeds.txt -o seeds.txt\ngit add beds seeds.txt\ngit commit -m \"Plan the four beds\"";
const long = ask("p1", "Bash", { detail: LONG, card: { kind: "shell", title: "Run a command", risks: [], fields: [{ label: "Command", value: LONG, mono: true }, { label: "What for", value: "Copy the plan of every bed and count the seeds" }], always: [{ id: 0, label: "Always allow mkdir here", detail: "Bash(mkdir:*)" }] } });
const edit = ask("p2", "Edit", { detail: "beds.md", card: { kind: "file", title: "Change a file", fields: [{ label: "File", value: "beds.md", mono: true }], diff: { removed: ["two beds"], added: ["three beds", "one path"], more: false } } });
const question = ask("p3", "AskUserQuestion", { questions: [{ header: "Beds", question: "How many beds?", options: [{ label: "Two", description: "Leaves room for a path" }, { label: "Three", description: "Uses all the space" }], multiSelect: false }, { header: "Plants", question: "Which plants?", options: [{ label: "Beans" }, { label: "Peas" }], multiSelect: true }] });
const plan = ask("p4", "ExitPlanMode", { detail: "1. Dig\n2. Plant\n3. Water", card: { kind: "plan", title: "Approve a plan", fields: [{ label: "Plan", value: "1. Dig\n2. Plant\n3. Water" }] } });
const plain = ask("p5", "WebFetch", { detail: "https://example.com/beans" });

// Three agents at once, each with its own plan.
const of = (agent, agent_name, s) => ({ ...s, agent, agent_name });
const span = (minutes, pct, left) => ({ minutes, pct, resets_at: new Date((NOW + left) * 1000).toISOString() });
const three = { ...state,
  sessions: [of("claude", "Claude", state.sessions[0]), of("codex", "Codex", state.sessions[1]), { ...of("antigravity", "Antigravity", state.sessions[2]), project: "" }],
  permissions: [of("codex", "Codex", ask("p6", "apply_patch", { detail: "/work/garden/beds.md, /etc/hosts", card: { kind: "edit", title: "Change 2 files", risks: ["Outside the project folder"], always: [], fields: [{ label: "File", value: "beds.md", mono: true }, { label: "File", value: "/etc/hosts", mono: true }], diff: { removed: ["two beds"], added: ["three beds"], more: false } } })), of("claude", "Claude", plain)],
  plans: [
    { agent: "claude", name: "Claude", of: null, at: NOW, windows: [span(300, 42, 5400), span(10080, 63, 216000)] },
    { agent: "codex", name: "Codex", of: null, at: NOW - 60, windows: [span(300, 18, 9000), span(10080, 71, 300000)] },
    { agent: "antigravity", name: "Antigravity", of: "Gemini Models", at: NOW - 200, windows: [span(300, 21, 12000), span(10080, 22.4, 400000)] },
  ],
};
const PICKS = ['.need [data-q="0"][data-o="1"]', '.need [data-q="1"][data-o="0"]'];

const COVER = `<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"><defs><linearGradient id="a" x2="1" y2="1"><stop stop-color="#e0483a"/><stop offset=".5" stop-color="#7a2fd0"/><stop offset="1" stop-color="#1fa0c8"/></linearGradient></defs><rect width="300" height="300" fill="url(#a)"/><circle cx="210" cy="90" r="60" fill="#ffc23c"/></svg>`;
const glow = (background, more) => ({ answers: { media: { ...song, playing: true } }, cover: COVER, settings: { background }, ...more });

const HOOK_LINES = '{\n  "hooks": {\n    "PermissionRequest": [{\n      "matcher": "*",\n      "hooks": [{"type": "command", "command": "/Users/x/Library/Application Support/HUD/app/hud-hook"}]\n    }]\n  }\n}';
const hook = (file, more) => ({ state: "off", detail: "", file: `/Users/x/${file}`, lines: HOOK_LINES, ...more });
const coder = (id, name, sessions, hook, more) => ({ id, name, found: true, command: true, sessions, on: true, answers: "yes", hook, hint: null, ...more });
const setupBase = {
  agents: [
    coder("claude", "Claude", 12, hook(".claude/settings.json")),
    coder("codex", "Codex", 3, hook(".codex/hooks.json"), { hint: "The next time Codex starts it asks whether you trust this hook. Say yes there, or it stays off." }),
    coder("antigravity", "Antigravity", 0, null, { found: false, answers: "no" }),
    coder("qwen", "Qwen Code", 2, hook(".qwen/settings.json")),
    coder("opencode", "OpenCode", 0, hook(".config/opencode/plugins/hud.js", { state: "on" })),
  ],
  plan_limits: false,
  folders: { chosen: ["~/projects"], found: [{ path: "~/projects", projects: 5 }, { path: "/Users/x/code", projects: 7 }], missing: [], status: "/Users/x/projects/status" },
  music: { player: "none", choices: ["auto", "spotify", "music", "none"], system_covers: false },
  terminal: { chosen: "auto", found: ["iterm", "terminal"] },
  look: { dash_opacity: 0.64, bg_opacity: 0.82, buddies: true, effects: true, background: "mesh" },
  login: false,
  pairing: { name: "desk", address: "100.64.0.1", on: false, others: [] },
  restart: false,
  can_restart: true,
};

// Long names, large numbers and many of everything: what has no room ends in "…", and keeps its date, its button and its distance.
const BIG = "Studio-Workstation", LAP = "Kitchen-Laptop";
const crowd = {
  state: { ...state, machine: BIG, peers: [{ name: LAP, online: true }, { name: "Garden-Shed-Mini", online: false }],
    sessions: [0, 1, 2, 3, 4, 5].map((i) => session(`s${i}`, `community-garden-planner-${i}`, i % 3 ? "working" : "waiting", 4 + i * 400, { title: "Find out why the seedlings in the third greenhouse dry out on Mondays", machine: i % 2 ? LAP : BIG, agents: i ? [] : state.sessions[0].agents })),
    usage_by_machine: { [BIG]: { five_hour: use(4.3e6), week: use(2.9e7) }, [LAP]: { five_hour: use(9.6e5), week: use(2.2e7) } }, budgets: { five_hour: 6e7, week: 9e8 } },
  history: { sessions: [0, 1, 2, 3, 4, 5].map((i) => past(`s${i}`, `community-garden-planner-${i}`, 4 + i * 400, { live: i < 2, phase: i < 2 ? "working" : "idle", machine: i % 2 ? LAP : BIG })) },
  projects: { projects: [0, 1, 2, 3, 4, 5].map((i) => ({ name: `community-garden-planner-${i}`, root: "/work", mtime: NOW - i * 4000, status: status("development", "Publish the planting calendar with the new frost dates always in sight",
    [{ text: "Planting calendar merged into the big almanac", due: "2026-12-08", done: false }, { text: "Weather station in the greenhouse, and its log goes on in the shed", due: "2026-12-28", done: false }, { text: "Open day: pick a date, a new sign, pictures and somebody for the tea", due: null, done: false }]) })) },
  system: { cpu: 100, mem_used: 126.4 * 2 ** 30, mem_total: 128 * 2 ** 30, cpu_temp: 101, gpu_temp: 88 },
  media: { ...song, title: "A Much Longer Song About Nothing in Particular (with Somebody Else)", artist: "The Placeholders and the Whole Municipal Orchestra", machine: BIG, playing: true, position: 3725, duration: 5999 },
  [`media?from=${LAP}`]: { ok: true, open: false, machine: LAP },
};

/* ---- the pictures of the README (docs/img): somebody's made-up projects on a busy morning ---- */
const due = (text, date, done = false) => ({ text, due: date, done });
const WORK = [   // name, files, last worked on (seconds ago), stage, next step, milestones
  ["recipe-box", 214, 4, "refining", "Turn cups into grams", [due("Scan a recipe from a photo", "2026-12-18", true), due("Search by ingredient", "2026-12-21", true), due("Grams instead of cups", "2026-12-24"), due("Share a shopping list", "2027-01-06")]],
  ["trail-map", 168, 9, "development", "Try the maps without a signal", [due("Draw the trails", "2026-12-11", true), due("Maps without a signal", "2026-12-28"), due("Height profile", "2027-01-12")]],
  ["tide-clock", 61, 25, "designing", "Pick the face of the clock", [due("Read the tide tables", "2026-12-19", true), due("Pick a clock face", "2026-12-26")]],
  ["bird-log", 122, 1500, "development", "Summary of the week by mail", [due("Count by season", "2026-12-20", true), due("Weekly summary", "2026-12-27"), due("Map of sightings", "2027-01-09")]],
  ["photo-wall", 243, 9000, "live", "Load the wall faster", [due("Open to the family", "2026-12-12", true)]],
  ["chess-coach", 187, 93000, "planning", "Collect openings", [due("First ten lessons", "2027-01-15")]],
  ["plant-diary", 96, 190000, "live", "Remind me to water", [due("Water reminders", "2027-01-08")]],
  ["paper-route", 139, 280000, "development", "Shortest way round", []],
];
const step = (texts, at) => texts.map((t, i) => ({ content: t, active: t, status: i < at ? "completed" : i === at ? "in_progress" : "pending" }));
const helper = (id, desc, ago) => ({ id, type: "Explore", desc, started: NOW - ago });
const desk = {
  ...state, wallpaper_luma: 0.05,
  sessions: [   // in this order the figure of the second one is soon at its request
    session("p4", "tide-clock", "working", 25, { title: "Clock face", tasks: step(["Sketch three faces", "Drawing the tide as a ring", "Compare them", "Write it down"], 1), agents: [helper("b7", "Compare colours for the ring", 12)] }),
    session("p9", "trail-map", "working", 9, { machine: "Laptop", title: "Maps without a signal", tasks: step(["Pack the map tiles", "Loading maps from disk", "Test in flight mode"], 1), agents: [helper("b6", "Read how tiles are stored", 30)] }),
    session("p2", "recipe-box", "working", 4, { title: "Grams instead of cups", tasks: step(["Read the old units", "List what is measured in cups", "Turning cups into grams", "Check twenty recipes", "Update the help"], 2), agents: [helper("b1", "Find every use of cups", 95), helper("b2", "Look up what a cup of flour weighs", 40)] }),
  ],
  usage_by_machine: { Desk: { five_hour: use(23000), week: use(98000) } },
  budgets: { five_hour: 400000, week: 2000000 },
  limits: { ...state.limits, week: { pct: 63, resets_at: new Date((NOW + 76 * 3600) * 1000).toISOString() } },
  peers: [{ name: "Laptop", online: true }],
};
const push = { id: "r1", machine: "Laptop", session_id: "p9", tool: "Bash", detail: "git push origin offline-maps", cwd: "/work/trail-map", created: NOW - 12, card: { kind: "shell", title: "Run a command", risks: ["Pushes to a remote (git push)"],
  fields: [{ label: "Command", value: "git push origin offline-maps", mono: true }, { label: "Folder", value: "/work/trail-map", mono: true }] } };
const change = { id: "r2", machine: "Desk", session_id: "p2", tool: "Edit", detail: "/work/recipe-box/src/units.js", cwd: "/work/recipe-box", created: NOW - 12, card: { kind: "edit", title: "Edit a file", fields: [{ label: "File", value: "/work/recipe-box/src/units.js", mono: true }],
  diff: { path: "/work/recipe-box/src/units.js", removed: ["const CUP = 240;"], added: ["const CUP = { flour: 120, sugar: 200 };"], more: false } } };

let dice = 11, touched = 0;
const roll = () => (dice = (dice * 16807) % 2147483647) / 2147483647;
const FOLDERS = ["", "src/", "src/pages/", "src/pages/parts/", "src/lib/", "src/lib/store/", "tests/", "docs/", "assets/icons/"];
const HOT = [["recipe-box", "src/lib/units.js"], ["trail-map", "tests/map.js"], ["tide-clock", "src/lib/ring.js"]];   // what Claude works on: it lights up again with every answer
const graph = { now: NOW, version: "1", get touches() { return HOT.map(([name, path]) => ({ project: `/work/${name}`, path, kind: "write", ts: ++touched })); }, projects: WORK.map(([name, count], n) => {
  const files = Array.from({ length: count }, (_, i) => { const often = roll() < 0.12 ? Math.ceil(roll() * 9) : 0; return { path: `${FOLDERS[Math.floor(roll() * FOLDERS.length)]}part-${i}.js`, size: Math.round(300 * 2 ** (roll() * 9)), r: often, w: often >> 1 }; });   // most are small, and a few are opened again and again
  if (HOT[n]) files[0].path = HOT[n][1];
  const bytes = files.reduce((sum, f) => sum + f.size, 0);
  return { name, root: `/work/${name}`, files, bytes, file_count: count, weight: bytes, truncated: false, active: n < 3 };
}) };

const SUNRISE = `<svg xmlns="http://www.w3.org/2000/svg" width="300" height="300"><defs><linearGradient id="s" x2="0" y2="1"><stop stop-color="#151b45"/><stop offset=".55" stop-color="#3f4a9c"/><stop offset=".84" stop-color="#9a6690"/><stop offset="1" stop-color="#f08c5c"/></linearGradient><linearGradient id="w" x2="0" y2="1"><stop stop-color="#1d5f86"/><stop offset="1" stop-color="#0f1a40"/></linearGradient></defs><rect width="300" height="186" fill="url(#s)"/><rect y="186" width="300" height="114" fill="url(#w)"/><circle cx="150" cy="122" r="38" fill="#ffa873"/><path d="M150 198a27 27 0 0 1 27 27c0 27-17 45-42 54 11-11 16-19 16-27a27 27 0 0 1-1-54z" fill="#f48a55"/></svg>`;   // a semicolon: the sun, and its reflection in the sea
const picture = (answers, more) => ({ picture: true, cover: SUNRISE, answers: {
  state: desk, graph, system: { cpu: 23.4, mem_used: 18 * 2 ** 30, mem_total: 32 * 2 ** 30, cpu_temp: 61, gpu_temp: null },
  "state?for=module": { ...desk, sessions: desk.sessions.map(({ cwd, ...s }) => s) },
  media: { ...song, title: "Semicolon Sunrise", album: "Lorem", playing: true },
  "media?from=Laptop": { ok: true, open: false, machine: "Laptop" },
  projects: { projects: WORK.map(([name, , ago, ...rest]) => ({ name, root: `/work/${name}`, mtime: NOW - ago, status: status(...rest) })) },
  history: { sessions: WORK.map(([name, , ago], i) => past(`h${i}`, name, ago, { live: i < 3, phase: i < 3 ? "working" : "idle", machine: name === "trail-map" ? "Laptop" : "Desk" })) },
  "usage/series?for=module": { bucket_secs: 3600, points: [5, 8, 7, 3, 6, 9, 11, 8, 4, 1, 3, 7, 6, 2, 0, 0, 0, 0, 0, 0, 1, 3, 7, 8].map((n, i) => ({ t: NOW - (24 - i) * 3600, weighted: n * 9000 })) },
  ...answers,
}, ...more });

// `answers`: put over the usual ones. `cover`: the picture of the song. `settings`: the app's. `later`: sent on the live line after a second. `click`: selectors clicked one after the other. `drop`: the server goes away. `refuse`: it takes no answer. `picture`: for a picture of the README: it moves, and the crew, the logo and the real Brain are there.
export const scenes = {
  usual: {},
  idle: { answers: { state: { ...state, sessions: [], limits: null }, history: { sessions: [] }, media: { ok: true, open: false, machine: "Desk" } } },
  frames: { layout: frames },
  long: { answers: { state: { ...state, permissions: [long] } } },   // in a small window it does not fit: Deny and Allow stay in sight
  crowded: { answers: crowd },
  request: { answers: { state: { ...state, permissions: [shell] } } },
  requests: { answers: { state: { ...state, permissions: [edit, plain, question] } } },
  question: { answers: { state: { ...state, permissions: [question] } }, click: PICKS },
  sent: { answers: { state: { ...state, permissions: [question] } }, click: [...PICKS, '.need [data-act="send"]'] },
  restored: { answers: { state: { ...state, permissions: [question] } }, click: [...PICKS, "#editBtn", '[data-rm-mod="need"]', "#toast button", "#editBtn"] },   // taken away and put back: what was picked is still picked
  handed: { answers: { state: { ...state, permissions: [question] } }, click: ['.need [data-act="terminal"]'] },
  allowed: { answers: { state: { ...state, permissions: [shell] } }, click: ['.need [data-act="allow"]'] },
  always: { answers: { state: { ...state, permissions: [shell] } }, click: ['.need [data-act="always"]'] },
  reason: { answers: { state: { ...state, permissions: [edit] } }, click: ['.need [data-act="toggle-reason"]'] },
  pulled: { answers: { state: { ...state, permissions: [plain, edit, question] } }, click: ['.need [data-pick="Desk:p3"]', '.need [data-q="0"][data-o="0"]'] },
  row: { answers: { state: { ...state, permissions: [edit, plain] } }, click: ['.need [data-pa="allow"]'] },
  refused: { answers: { state: { ...state, permissions: [plain] } }, refuse: true, click: ['.need [data-need="allow"]'] },
  asked: { later: { state: { ...state, permissions: [question] } } },
  // Projects right below Live: the tile grows with what is asked
  grown: { layout: { ...layout, cols: [{ w: 0.5, mods: [own("need", "need", 0.3), own("resume", "resume", 0.7)] }, { w: 0.5, mods: [{ ...own("todo", "todo", 0.5), opts: { range: "month" } }, own("music", "music", 0.5)] }] }, later: { state: { ...state, permissions: [question] } } },
  plan: { answers: { state: { ...state, permissions: [plan] } } },
  plain: { answers: { state: { ...state, permissions: [plain] } } },
  answered: { answers: { state: { ...state, permissions: [plain, edit] } }, click: ['.need [data-need="deny"]'] },
  ticked: { click: ['.todo [data-tl="garden|1"] .box', '.todo [data-proj="garage"]'] },
  pressed: { click: ['.music [data-media="toggle"]'] },
  playing: { answers: { media: { ...song, playing: true } } },
  // The page takes the colours of the cover, each kind of background once.
  glow: glow("mesh"),
  "glow-blob": glow("blob"),
  "glow-cover": glow("cover"),
  "glow-edit": glow("mesh", { click: ["#editBtn"] }),
  "glow-clear": glow("mesh", { settings: { background: "mesh", dash_opacity: 0.2 } }),
  elsewhere: { answers: { media: { ok: true, open: false, machine: "Desk" }, "media?from=Lap": { ...song, playing: true, machine: "Lap" } } },
  edit: { click: ["#editBtn"] },
  options: { click: ["#editBtn", '[data-opt-mod="todo"]'] },
  addons: {
    answers: { addons: {
      addons: [
        { id: "weather", name: "Weather", version: "1.2", kind: "github", from: "github.com/someone/hud-weather", follows: "releases", hosts: ["api.open-meteo.com"], blocked: [], update: "1.3", undo: null },
        { id: "stocks", name: "Stocks", version: "0.4", kind: "hand", from: null, follows: null, hosts: [], blocked: ["api.example.com"], update: null, undo: null },
        { id: "notes2", name: "Quick Notes", version: "2.0", kind: "zip", from: "notes-2.0.zip", follows: null, hosts: [], blocked: [], update: null, undo: "1.9" },
      ],
      removed: null,
    } },
    click: ["#editBtn"],
  },
  install: {
    answers: { addons: { addons: [], removed: null } },
    replies: {
      "/api/addons/look": {
        ok: true, ticket: "t1", id: "weather", name: "Weather", version: "1.2", description: "Local forecast",
        from: "github.com/someone/hud-weather", replaces: null,
        sees: [{ topic: "state", about: "project names, session status and usage", new: true }],
        hosts: [{ name: "api.open-meteo.com", new: true }],
        saved: false,
      },
    },
    click: ["#editBtn", "#addonLook"],
  },
  "install-more": {
    answers: { addons: {
      addons: [
        { id: "weather", name: "Weather", version: "1.2", kind: "github", from: "github.com/someone/hud-weather", follows: "releases", hosts: ["api.open-meteo.com"], blocked: [], update: "1.3", undo: null },
      ],
      removed: null,
    } },
    replies: {
      "/api/addons/update": {
        ok: true, ticket: "t2", id: "weather", name: "Weather", version: "1.3", description: "Local forecast and radar",
        from: "github.com/someone/hud-weather", replaces: "1.2",
        sees: [{ topic: "state", about: "project names, session status and usage", new: false }],
        hosts: [{ name: "api.open-meteo.com", new: false }, { name: "radar.example.com", new: true }],
        saved: true,
      },
    },
    click: ["#editBtn", '[data-addon-update="weather"]'],
  },
  agents: { answers: { state: three } },
  "agents-only": { answers: { state: { ...three, permissions: [], sessions: three.sessions.slice(1, 2), plans: three.plans.slice(1, 2), limits: null, usage: { five_hour: use(0), week: use(0) }, usage_by_machine: { Desk: { five_hour: use(0), week: use(0) } } } } },
  dark: { answers: { state: { ...state, wallpaper_luma: 0.05 } } },
  gone: { drop: true },
  "setup-new": { answers: { setup: setupBase } },
  "setup-set": { answers: { setup: {
    ...setupBase,
    agents: [coder("claude", "Claude", 12, hook(".claude/settings.json", { state: "on" })), { ...setupBase.agents[1], on: false }, { ...setupBase.agents[2], found: true, sessions: 41 }, ...setupBase.agents.slice(3)],
    plan_limits: true,
    folders: { ...setupBase.folders, chosen: ["~/projects", "/Volumes/Work/clients"], missing: ["/Volumes/Work/clients"] },
    music: { ...setupBase.music, player: "spotify" },
    terminal: { ...setupBase.terminal, chosen: "iterm" },
    login: true,
    pairing: { name: "desk", address: "100.64.0.1", on: true, others: [{ name: "lap", host: "100.64.0.2" }] },
    restart: true,
  } } },
  "setup-bare": { answers: { setup: {
    agents: setupBase.agents.map((a) => ({ ...a, found: false, command: false, sessions: 0, hook: null })),
    plan_limits: false,
    folders: { chosen: ["~/projects"], found: [], missing: ["~/projects"], status: "/Users/x/projects/status" },
    music: { player: "none", choices: ["auto", "spotify", "none"], system_covers: true },
    terminal: { chosen: "auto", found: [] },
    look: { dash_opacity: 0.64, bg_opacity: 0.82, buddies: true, effects: true, background: "mesh" },
    login: null,
    pairing: { name: "desk", address: null, on: false, others: [] },
    restart: false,
    can_restart: false,
  } } },
  "setup-broken": { answers: { setup: {
    ...setupBase,
    agents: [coder("claude", "Claude", 12, hook(".claude/settings.json", { state: "broken", detail: "settings.json is not valid JSON (line 4)" })), coder("codex", "Codex", 3, hook(".codex/hooks.json", { state: "other", detail: "\"/old/claude-hud-hook\"" }))],
  } } },
  main: picture({ state: { ...desk, permissions: [push], plans: three.plans.slice(0, 2), sessions: [of("codex", "Codex", desk.sessions[0]), ...desk.sessions.slice(1).map((s) => of("claude", "Claude", s))] }, graph: { ...graph, touches: [] } }, { layout: { v: 4, head: 60, cols: [
    { w: 0.29, mods: [own("need", "need", 0.683), own("todo", "todo", 0.317)] },
    { w: 0.43, mods: [own("brain", "brain", 0.55), own("chart-1", "usage-chart", 0.26), own("vitals", "vitals", 0.19)] },
    { w: 0.28, mods: [own("music", "music", 0.239), own("resume", "resume", 0.761)] },
  ] } }),
  "crew": picture({ state: { ...three, sessions: [
    of("claude", "Claude", { ...state.sessions[0], agents: [{ id: "a1", type: "Explore", desc: "Look for weeds", started: NOW - 30, depth: 1 }, { id: "a2", type: "Explore", desc: "Check roots", started: NOW - 20, depth: 2 }, { id: "a3", type: "Explore", desc: "Count leaves", started: NOW - 10, depth: 3 }] }),
    of("codex", "Codex", state.sessions[1]),
    { ...of("antigravity", "Antigravity", state.sessions[2]), project: "" },
    of("qwen", "Qwen", session("s4", "shed", "working", 15)),
    of("opencode", "OpenCode", session("s5", "porch", "working", 25)),
  ] } }),
  widget: picture({ state: { ...desk, permissions: [change], peers: [], sessions: desk.sessions.slice(2) } }, { settings: { widget_sections: ["now", "usage"] } }),
  brain: picture(),
  moving: { answers: { state: { ...state, permissions: [plain] } } },   // the one scene that is not frozen: it finds errors, its picture is never the same
};
export const usual = { answers, layout };
