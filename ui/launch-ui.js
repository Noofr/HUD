/* Cross-device continue & launch settings helpers. Pure ES module with no DOM globals:
   used by ui/dashboard.html, ui/index.html, and ui/tests/launch-ui.test.mjs. */

export const MODES = [
  { value: "terminal", label: "Terminal" },
  { value: "editor", label: "Editor" },
];

export const TERMINALS = [
  { value: "auto", label: "Auto" },
  { value: "cmux", label: "cmux" },
  { value: "wmux", label: "wmux" },
  { value: "wt", label: "Windows Terminal" },
  { value: "iterm", label: "iTerm2" },
  { value: "ghostty", label: "Ghostty" },
  { value: "warp", label: "Warp" },
  { value: "alacritty", label: "Alacritty" },
  { value: "kitty", label: "kitty" },
  { value: "terminal", label: "Terminal.app" },
  { value: "custom", label: "Custom" },
];

export const EDITORS = [
  { value: "vscode", label: "VS Code" },
  { value: "cursor", label: "Cursor" },
  { value: "zed", label: "Zed" },
];

export const DEFAULT_LAUNCH = {
  mode: "terminal",
  terminal: "auto",
  custom: "",
  editor: "vscode",
};

const pickValid = (items, val, fallback) =>
  items.some((it) => it.value === val) ? val : fallback;

export const isRemoteSession = (row, here) =>
  Boolean(row && row.h && !row.live && row.at && row.at !== here);

export const showOpenFolder = (row, here) =>
  Boolean(row && (!row.at || row.at === here));

export function resumeButtonLabel(row, here, { arrow = false } = {}) {
  if (row?.live) return "Running";
  const suffix = arrow ? " ▸" : "";
  if (row?.h && row.at && row.at !== here) return `Continue on ${row.at}${suffix}`;
  if (row?.h) return `Continue${suffix}`;
  return `Open${suffix}`;
}

export function resumeRequestBody(row, here) {
  if (!row || !row.h || !row.h.id) return null;
  const body = { session_id: row.h.id };
  const machine = row.at ?? row.h.machine;
  if (machine && machine !== here) body.machine = machine;
  if (row.h.agent) body.agent = row.h.agent;
  return body;
}

export function resumeToast(res, { name = "", machine = "", remote = false } = {}) {
  if (!res || !res.ok) {
    return { title: `Could not resume ${name}`, detail: String(res?.error || ""), copy: "" };
  }
  if (res.mode === "editor") {
    const copy = String(res.copy || "");
    return {
      title: `Opened ${name} in your editor`,
      detail: copy ? `Run the copied command there: ${copy}` : "",
      copy,
    };
  }
  if (remote) {
    return {
      title: `Resuming ${name} on ${machine}`,
      detail: "A terminal is opening, connected over SSH.",
      copy: "",
    };
  }
  return {
    title: `Resuming ${name}`,
    detail: "A terminal is opening in the project with the conversation loaded.",
    copy: "",
  };
}

/** What the toast says once the copying was tried. */
export const copiedDetail = (msg, copied) => (copied ? msg.detail : msg.detail.replace("the copied command", "this command"));

export function normalizeLaunchResponse(data) {
  const raw = data?.launch || {};
  const launch = {
    mode: pickValid(MODES, raw.mode, DEFAULT_LAUNCH.mode),
    terminal: pickValid(TERMINALS, raw.terminal, DEFAULT_LAUNCH.terminal),
    custom: typeof raw.custom === "string" ? raw.custom : "",
    editor: pickValid(EDITORS, raw.editor, DEFAULT_LAUNCH.editor),
  };
  const peers = Array.isArray(data?.peers)
    ? data.peers
        .filter((p) => p && typeof p.name === "string" && p.name.length > 0)
        .map((p) => ({ name: p.name, ssh: typeof p.ssh === "string" ? p.ssh : "" }))
    : [];
  const found = {
    terminals: Array.isArray(data?.found?.terminals) ? [...data.found.terminals] : [],
    editors: Array.isArray(data?.found?.editors) ? [...data.found.editors] : [],
  };
  return { launch, peers, found };
}

export function optionList(items, foundList = []) {
  const set = new Set(Array.isArray(foundList) ? foundList : []);
  return items.map((it) => {
    const installed = set.has(it.value);
    return {
      value: it.value,
      label: installed ? `${it.label} (installed)` : it.label,
      installed,
    };
  });
}

export function visibleFields(launch) {
  const mode = launch?.mode === "editor" ? "editor" : "terminal";
  const terminal = launch?.terminal || "auto";
  return {
    terminal: mode === "terminal",
    custom: mode === "terminal" && terminal === "custom",
    editor: mode === "editor",
  };
}

export function buildLaunchPayload({ mode, terminal, custom, editor, peers } = {}) {
  const launch = {
    mode: pickValid(MODES, mode, DEFAULT_LAUNCH.mode),
    terminal: pickValid(TERMINALS, terminal, DEFAULT_LAUNCH.terminal),
    custom: String(custom ?? "").trim(),
    editor: pickValid(EDITORS, editor, DEFAULT_LAUNCH.editor),
  };
  const out = { launch };
  if (Array.isArray(peers)) {
    const clean = peers
      .filter((p) => p && typeof p.name === "string" && p.name.length > 0)
      .map((p) => ({ name: p.name, ssh: String(p.ssh ?? "").trim() }));
    if (clean.length) out.peers = clean;
  }
  return out;
}

export function optionsHtml(items, foundList, selected, esc) {
  return optionList(items, foundList)
    .map((o) => `<option value="${esc(o.value)}"${o.value === selected ? " selected" : ""}>${esc(o.label)}</option>`)
    .join("");
}

export function peersHtml(peers, esc) {
  if (!Array.isArray(peers) || !peers.length) return "";
  return peers
    .map(
      (p, i) =>
        `<div class="set"><label for="l-peer-${i}">${esc(p.name)}<div class="hint">SSH alias</div></label><input type="text" id="l-peer-${i}" class="set-in" data-peer="${esc(p.name)}" value="${esc(p.ssh || "")}" placeholder="uses its address" spellcheck="false"></div>`
    )
    .join("");
}
