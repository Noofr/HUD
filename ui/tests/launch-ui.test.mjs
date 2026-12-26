import test from "node:test";
import assert from "node:assert";
import {
  DEFAULT_LAUNCH,
  EDITORS,
  MODES,
  TERMINALS,
  buildLaunchPayload,
  isRemoteSession,
  normalizeLaunchResponse,
  optionList,
  optionsHtml,
  peersHtml,
  resumeButtonLabel,
  resumeRequestBody,
  copiedDetail,
  resumeToast,
  showOpenFolder,
  visibleFields,
} from "../launch-ui.js";

test("terminal_choices_include_the_added_terminals", () => {
  const added = [["iterm", "iTerm2"], ["ghostty", "Ghostty"], ["warp", "Warp"], ["alacritty", "Alacritty"], ["kitty", "kitty"]];
  for (const [value, label] of added) {
    assert.deepStrictEqual(TERMINALS.find((t) => t.value === value), { value, label });
    assert.strictEqual(normalizeLaunchResponse({ launch: { terminal: value } }).launch.terminal, value);
    assert.strictEqual(buildLaunchPayload({ terminal: value }).launch.terminal, value);
  }
});

const esc = (s) =>
  String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));

test("resumeButtonLabel_and_visibility_helpers", () => {
  const remoteRow = { name: "app", at: "PC", live: false, h: { id: "abc12345", machine: "PC" } };
  const localRow = { name: "app", at: "Mac", live: false, h: { id: "abc12345", machine: "Mac" } };
  const liveRemote = { name: "app", at: "PC", live: true, h: { id: "abc12345", machine: "PC" } };
  const liveLocal = { name: "app", at: "Mac", live: true, h: { id: "abc12345", machine: "Mac" } };
  const noHist = { name: "app", at: "Mac", live: false, h: null };

  assert.strictEqual(resumeButtonLabel(remoteRow, "Mac"), "Continue on PC");
  assert.strictEqual(resumeButtonLabel(remoteRow, "Mac", { arrow: true }), "Continue on PC ▸");
  assert.strictEqual(resumeButtonLabel(localRow, "Mac"), "Continue");
  assert.strictEqual(resumeButtonLabel(localRow, "Mac", { arrow: true }), "Continue ▸");
  assert.strictEqual(resumeButtonLabel(liveRemote, "Mac"), "Running");
  assert.strictEqual(resumeButtonLabel(liveLocal, "Mac", { arrow: true }), "Running");
  assert.strictEqual(resumeButtonLabel(noHist, "Mac"), "Open");
  assert.strictEqual(resumeButtonLabel(noHist, "Mac", { arrow: true }), "Open ▸");

  assert.strictEqual(isRemoteSession(remoteRow, "Mac"), true);
  assert.strictEqual(isRemoteSession(localRow, "Mac"), false);
  assert.strictEqual(isRemoteSession(liveRemote, "Mac"), false);
  assert.strictEqual(isRemoteSession(noHist, "Mac"), false);

  assert.strictEqual(showOpenFolder(remoteRow, "Mac"), false);
  assert.strictEqual(showOpenFolder(liveRemote, "Mac"), false);
  assert.strictEqual(showOpenFolder(localRow, "Mac"), true);
  assert.strictEqual(showOpenFolder(noHist, "Mac"), true);
});

test("resumeRequestBody_local_remote_and_missing_history", () => {
  const localRow = { at: "Mac", h: { id: "11111111-2222-3333-4444-555555555555", machine: "Mac" } };
  const remoteRow = { at: "PC", h: { id: "11111111-2222-3333-4444-555555555555", machine: "PC" } };
  const noHist = { at: "Mac", h: null };

  assert.deepStrictEqual(resumeRequestBody(localRow, "Mac"), {
    session_id: "11111111-2222-3333-4444-555555555555",
  });
  assert.deepStrictEqual(resumeRequestBody(remoteRow, "Mac"), {
    session_id: "11111111-2222-3333-4444-555555555555",
    machine: "PC",
  });
  assert.deepStrictEqual(resumeRequestBody({ at: "Mac", h: { id: "11111111", machine: "Mac", agent: "codex" } }, "Mac"), { session_id: "11111111", agent: "codex" });
  assert.strictEqual(resumeRequestBody(noHist, "Mac"), null);
});

test("a command that could not be copied is not called copied", () => {
  const msg = resumeToast({ ok: true, mode: "editor", copy: "claude --resume x" }, { name: "hud" });
  assert.equal(copiedDetail(msg, true), "Run the copied command there: claude --resume x");
  assert.equal(copiedDetail(msg, false), "Run this command there: claude --resume x");
});

test("resumeToast_terminal_editor_local_and_errors", () => {
  assert.deepStrictEqual(
    resumeToast({ ok: true, mode: "terminal", copy: "" }, { name: "hud", machine: "PC", remote: true }),
    {
      title: "Resuming hud on PC",
      detail: "A terminal is opening, connected over SSH.",
      copy: "",
    }
  );

  assert.deepStrictEqual(
    resumeToast(
      { ok: true, mode: "editor", copy: "claude --resume abc12345" },
      { name: "hud", machine: "PC", remote: true }
    ),
    {
      title: "Opened hud in your editor",
      detail: "Run the copied command there: claude --resume abc12345",
      copy: "claude --resume abc12345",
    }
  );

  assert.deepStrictEqual(
    resumeToast({ ok: true, mode: "terminal", copy: "" }, { name: "hud", machine: "Mac", remote: false }),
    {
      title: "Resuming hud",
      detail: "A terminal is opening in the project with the conversation loaded.",
      copy: "",
    }
  );

  assert.deepStrictEqual(
    resumeToast({ ok: false, error: "Unknown machine" }, { name: "hud", machine: "PC", remote: true }),
    {
      title: "Could not resume hud",
      detail: "Unknown machine",
      copy: "",
    }
  );

  assert.deepStrictEqual(resumeToast(null, { name: "hud" }), {
    title: "Could not resume hud",
    detail: "",
    copy: "",
  });
});

test("optionList_and_optionsHtml_mark_installed_and_escape", () => {
  const terms = optionList(TERMINALS, ["cmux", "terminal"]);
  assert.deepStrictEqual(
    terms.find((t) => t.value === "cmux"),
    { value: "cmux", label: "cmux (installed)", installed: true }
  );
  assert.deepStrictEqual(
    terms.find((t) => t.value === "wt"),
    { value: "wt", label: "Windows Terminal", installed: false }
  );

  const eds = optionList(EDITORS, ["zed"]);
  assert.deepStrictEqual(
    eds.find((e) => e.value === "zed"),
    { value: "zed", label: "Zed (installed)", installed: true }
  );

  const html = optionsHtml(MODES, [], "editor", esc);
  assert.strictEqual(
    html,
    '<option value="terminal">Terminal</option><option value="editor" selected>Editor</option>'
  );
});

test("visibleFields_controls_terminal_custom_and_editor", () => {
  assert.deepStrictEqual(visibleFields({ mode: "terminal", terminal: "auto" }), {
    terminal: true,
    custom: false,
    editor: false,
  });
  assert.deepStrictEqual(visibleFields({ mode: "terminal", terminal: "custom" }), {
    terminal: true,
    custom: true,
    editor: false,
  });
  assert.deepStrictEqual(visibleFields({ mode: "editor", terminal: "custom" }), {
    terminal: false,
    custom: false,
    editor: true,
  });
});

test("normalizeLaunchResponse_and_buildLaunchPayload_round_trip_and_fallbacks", () => {
  assert.deepStrictEqual(normalizeLaunchResponse(null), {
    launch: DEFAULT_LAUNCH,
    peers: [],
    found: { terminals: [], editors: [] },
  });

  const norm = normalizeLaunchResponse({
    launch: { mode: "bogus", terminal: "cmux", custom: 42, editor: "cursor" },
    peers: [{ name: "PC", ssh: "pc-ssh" }, { name: "" }, { name: "peer-a" }],
    found: { terminals: ["cmux"], editors: ["cursor", "zed"] },
  });
  assert.deepStrictEqual(norm, {
    launch: { mode: "terminal", terminal: "cmux", custom: "", editor: "cursor" },
    peers: [
      { name: "PC", ssh: "pc-ssh" },
      { name: "peer-a", ssh: "" },
    ],
    found: { terminals: ["cmux"], editors: ["cursor", "zed"] },
  });

  const payload = buildLaunchPayload({
    mode: "editor",
    terminal: "custom",
    custom: "  kitty -e {cmd}  ",
    editor: "zed",
    peers: [
      { name: "PC", ssh: "  pc  " },
      { name: "peer-a", ssh: "   " },
    ],
  });
  assert.deepStrictEqual(payload, {
    launch: { mode: "editor", terminal: "custom", custom: "kitty -e {cmd}", editor: "zed" },
    peers: [
      { name: "PC", ssh: "pc" },
      { name: "peer-a", ssh: "" },
    ],
  });

  assert.deepStrictEqual(buildLaunchPayload({ mode: "bad", terminal: "bad", editor: "bad", peers: [] }), {
    launch: DEFAULT_LAUNCH,
  });
});

test("peersHtml_renders_placeholder_values_and_escapes_html", () => {
  assert.strictEqual(peersHtml([], esc), "");
  const h = peersHtml([{ name: 'PC"1', ssh: 'alias<1>' }], esc);
  assert.match(h, /placeholder="uses its address"/);
  assert.match(h, /data-peer="PC&quot;1"/);
  assert.match(h, /value="alias&lt;1&gt;"/);
  assert.doesNotMatch(h, /<1>/);
});
