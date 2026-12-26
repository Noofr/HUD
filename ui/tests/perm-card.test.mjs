import test from "node:test";
import assert from "node:assert";
import { readFileSync } from "node:fs";
import { cardHtml, cardLabels, decideBody, hasCard, MAX_REASON } from "../perm-card.js";

const GOLDEN = JSON.parse(readFileSync(new URL("../../tests/golden/perm_cards.json", import.meta.url), "utf8"));
const esc = (s) => String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
const reEsc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

test("renders_every_golden_card", () => {
  assert.ok(GOLDEN.length >= 7, "expected golden cases");
  for (const entry of GOLDEN) {
    const c = entry.card;
    const h = cardHtml(c, esc);

    assert.match(h, new RegExp(`<div class="pc pc-${reEsc(c.kind)}">`), `${entry.name}: kind class`);
    assert.match(h, new RegExp(`<div class="pc-title">${reEsc(esc(c.title))}</div>`), `${entry.name}: title`);

    for (const f of c.fields) {
      assert.match(h, new RegExp(`<div class="pc-k">${reEsc(esc(f.label))}</div>`), `${entry.name}: field label ${f.label}`);
      const expectedCls = f.mono ? "pc-v mono" : c.kind === "plan" ? "pc-v pc-plan-text" : "pc-v";
      assert.match(h, new RegExp(`<div class="${expectedCls}">${reEsc(esc(f.value))}</div>`), `${entry.name}: field value ${f.label}`);
    }

    for (const r of c.risks) {
      assert.match(h, new RegExp(`<span class="pc-risk">${reEsc(esc(r))}</span>`), `${entry.name}: risk ${r}`);
    }
    if (!c.risks.length) assert.doesNotMatch(h, /class="pc-risk"/, `${entry.name}: no risk chips`);

    if (c.diff) {
      assert.match(h, /class="pc-diff mono"/, `${entry.name}: diff block`);
      for (const line of c.diff.removed) {
        assert.match(h, new RegExp(`<div class="pc-del"><span class="pc-sign">−</span>${reEsc(esc(line))}</div>`), `${entry.name}: removed line`);
      }
      for (const line of c.diff.added) {
        assert.match(h, new RegExp(`<div class="pc-add"><span class="pc-sign">\\+</span>${reEsc(esc(line))}</div>`), `${entry.name}: added line`);
      }
      if (c.diff.more) assert.match(h, /<div class="pc-more">…more<\/div>/, `${entry.name}: more marker`);
      else assert.doesNotMatch(h, /class="pc-more"/, `${entry.name}: no more marker`);
    } else {
      assert.doesNotMatch(h, /class="pc-diff/, `${entry.name}: no diff block`);
    }

    const alwaysButtons = h.match(/data-act="always"/g) || [];
    assert.strictEqual(alwaysButtons.length, c.always.length, `${entry.name}: always button count`);
    for (const a of c.always) {
      assert.match(
        h,
        new RegExp(`data-act="always" data-id="${reEsc(esc(a.id))}"[^>]*><span class="pc-al-lbl">${reEsc(esc(a.label))}</span><span class="pc-al-det">${reEsc(esc(a.detail))}</span>`),
        `${entry.name}: always button ${a.id}`
      );
    }

    const expectedLabels = c.kind === "plan" ? { allow: "Approve plan", deny: "Keep planning" } : { allow: "Allow", deny: "Deny" };
    assert.match(h, new RegExp(`data-act="allow">${reEsc(expectedLabels.allow)}<`), `${entry.name}: allow label`);
    assert.match(h, new RegExp(`data-act="deny">${reEsc(expectedLabels.deny)}<`), `${entry.name}: deny label`);
    assert.match(h, /data-act="toggle-reason">Deny with a reason…</, `${entry.name}: reason toggle`);
    assert.match(h, /data-act="deny-reason">Send deny</, `${entry.name}: send deny button`);
  }
});

test("edit_diff_more_line_renders_when_truncated", () => {
  const h = cardHtml({
    kind: "edit",
    title: "Edit a file",
    fields: [{ label: "File", value: "src/lib.rs", mono: true }],
    risks: [],
    diff: { path: "src/lib.rs", removed: ["old"], added: ["new"], more: true },
    always: [],
  }, esc);
  assert.match(h, /<div class="pc-del"><span class="pc-sign">−<\/span>old<\/div>/);
  assert.match(h, /<div class="pc-add"><span class="pc-sign">\+<\/span>new<\/div>/);
  assert.match(h, /<div class="pc-more">…more<\/div>/);
});

test("escapes_html_and_script_tags_everywhere", () => {
  const xss = `<script>alert("xss")</script>`;
  const h = cardHtml({
    kind: "generic",
    title: `Use ${xss}`,
    fields: [{ label: `k${xss}`, value: `v${xss}`, mono: true }],
    risks: [`risk ${xss}`],
    diff: { path: "a", removed: [xss], added: [xss], more: false },
    always: [{ id: 0, label: `Allow ${xss}`, detail: `Where ${xss}` }],
  }, esc, { reasonOpen: true, reason: `why ${xss}`, note: `note ${xss}` });
  assert.doesNotMatch(h, /<script>/);
  assert.match(h, /&lt;script&gt;alert\(&quot;xss&quot;\)&lt;\/script&gt;/);
  assert.strictEqual((h.match(/&lt;script&gt;/g) || []).length, 10);
});

test("reason_box_toggles_and_caps_at_500_chars", () => {
  const closed = cardHtml({ kind: "generic", title: "Use X", fields: [], risks: [], diff: null, always: [] }, esc);
  assert.match(closed, /<div class="pc-reason-box" hidden>/);
  assert.match(closed, new RegExp(`maxlength="${MAX_REASON}"`));

  const open = cardHtml({ kind: "generic", title: "Use X", fields: [], risks: [], diff: null, always: [] }, esc, {
    reasonOpen: true,
    reason: "too risky",
  });
  assert.match(open, /<div class="pc-reason-box"><textarea[^>]*>too risky<\/textarea>/);
  assert.match(open, /<span class="pc-reason-cnt">9\/500<\/span>/);
  assert.match(open, /placeholder="Tell Claude why…"/);

  const codex = cardHtml({ kind: "generic", title: "Use X", fields: [], risks: [], diff: null, always: [] }, esc, {
    agentName: `Codex <x>`,
  });
  assert.match(codex, /placeholder="Tell Codex &lt;x&gt; why…"/);
});

test("decide_body_and_has_card_helpers", () => {
  assert.deepStrictEqual(cardLabels("plan"), { allow: "Approve plan", deny: "Keep planning" });
  assert.deepStrictEqual(cardLabels("shell"), { allow: "Allow", deny: "Deny" });

  assert.strictEqual(hasCard({ tool: "Bash", card: { kind: "shell" } }), true);
  assert.strictEqual(hasCard({ tool: "AskUserQuestion", card: { kind: "ask" } }), false);
  assert.strictEqual(hasCard({ tool: "Bash" }), false);
  assert.strictEqual(hasCard(null), false);

  assert.deepStrictEqual(decideBody("allow", { machine: "PC" }), { decision: "allow", machine: "PC" });
  assert.deepStrictEqual(decideBody("always", { machine: "PC", id: "0" }), { decision: "allow", machine: "PC", always: 0 });
  assert.strictEqual(typeof decideBody("always", { machine: "PC", id: "2" }).always, "number");
  assert.strictEqual(decideBody("always", { machine: "PC", id: "" }), null);
  assert.strictEqual(decideBody("always", { machine: "PC", id: "-1" }), null);

  assert.deepStrictEqual(decideBody("deny", { machine: "PC" }), { decision: "deny", machine: "PC" });
  assert.deepStrictEqual(decideBody("deny-reason", { machine: "PC", reason: "  use rg instead  " }), {
    decision: "deny",
    machine: "PC",
    reason: "use rg instead",
  });
  assert.deepStrictEqual(decideBody("deny-reason", { machine: "PC", reason: "   " }), { decision: "deny", machine: "PC" });
  assert.strictEqual(decideBody("deny", { reason: "use rg instead" }).reason, "use rg instead", "Deny takes the reason along");
  const over = "a".repeat(600);
  assert.strictEqual(decideBody("deny-reason", { machine: "PC", reason: over }).reason.length, 500);
  assert.strictEqual(decideBody("unknown", { machine: "PC" }), null);
});
