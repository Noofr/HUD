/* Permission cards rendered from the core's `card` descriptor. Pure HTML/payload helpers with no DOM globals:
   nothing here sends anything or invents rules; the pages wire user clicks to `/api/permission/<id>/decide`. */
export const MAX_REASON = 500;

export const hasCard = (p) => !!(p && p.card && typeof p.card === "object" && p.card.kind && p.card.kind !== "ask");

export const cardLabels = (kind) => kind === "plan"
  ? { allow: "Approve plan", deny: "Keep planning" }
  : { allow: "Allow", deny: "Deny" };

export function decideBody(act, { machine, id, reason } = {}) {
  if (act === "allow") return { decision: "allow", machine };
  if (act === "always") {
    if (id === undefined || id === null || String(id).trim() === "") return null;
    const n = Number(id);
    if (!Number.isInteger(n) || n < 0) return null;
    return { decision: "allow", machine, always: n };
  }
  if (act === "deny" || act === "deny-reason") {
    const text = String(reason ?? "").trim().slice(0, MAX_REASON);
    return text ? { decision: "deny", machine, reason: text } : { decision: "deny", machine };
  }
  return null;
}

export function cardHtml(card, esc, state = {}) {
  const kind = card?.kind || "generic";
  const L = cardLabels(kind);
  const title = card?.title ? `<div class="pc-title">${esc(card.title)}</div>` : "";
  const risks = Array.isArray(card?.risks) && card.risks.length
    ? `<div class="pc-risks">${card.risks.map((r) => `<span class="pc-risk">${esc(r)}</span>`).join("")}</div>`
    : "";
  const fields = Array.isArray(card?.fields) && card.fields.length
    ? `<div class="pc-fields">${card.fields.map((f) => {
        const cls = f.mono ? "pc-v mono" : kind === "plan" ? "pc-v pc-plan-text" : "pc-v";
        return `<div class="pc-field"><div class="pc-k">${esc(f.label)}</div><div class="${cls}">${esc(f.value)}</div></div>`;
      }).join("")}</div>`
    : "";

  let diff = "";
  if (card?.diff) {
    const rem = Array.isArray(card.diff.removed) ? card.diff.removed : [];
    const add = Array.isArray(card.diff.added) ? card.diff.added : [];
    if (rem.length || add.length || card.diff.more) {
      const remHtml = rem.map((l) => `<div class="pc-del"><span class="pc-sign">−</span>${esc(l)}</div>`).join("");
      const addHtml = add.map((l) => `<div class="pc-add"><span class="pc-sign">+</span>${esc(l)}</div>`).join("");
      const moreHtml = card.diff.more ? `<div class="pc-more">…more</div>` : "";
      diff = `<div class="pc-diff mono">${remHtml}${addHtml}${moreHtml}</div>`;
    }
  }

  const note = state?.note ? `<div class="pc-note">${esc(state.note)}</div>` : "";
  const btns = `<div class="pc-btns"><button type="button" class="pc-btn pc-deny" data-act="deny">${esc(L.deny)}</button><button type="button" class="pc-btn pc-allow" data-act="allow">${esc(L.allow)}</button></div>`;
  const always = Array.isArray(card?.always) && card.always.length
    ? `<div class="pc-always">${card.always.map((a) => `<button type="button" class="pc-btn pc-always-btn" data-act="always" data-id="${esc(a.id)}"><span class="pc-al-lbl">${esc(a.label)}</span>${a.detail ? `<span class="pc-al-det">${esc(a.detail)}</span>` : ""}</button>`).join("")}</div>`
    : "";

  const reasonText = String(state?.reason ?? "").slice(0, MAX_REASON);
  const reasonOpen = !!state?.reasonOpen;
  const agentName = state?.agentName || "Claude";
  const reason = `<div class="pc-reason-bar"><button type="button" class="pc-reason-toggle" data-act="toggle-reason">Deny with a reason…</button></div>`
    + `<div class="pc-reason-box"${reasonOpen ? "" : " hidden"}><textarea class="pc-reason-in" maxlength="${MAX_REASON}" rows="2" placeholder="Tell ${esc(agentName)} why…">${esc(reasonText)}</textarea><div class="pc-reason-foot"><span class="pc-reason-cnt">${reasonText.length}/${MAX_REASON}</span><button type="button" class="pc-btn pc-deny-send" data-act="deny-reason">Send deny</button></div></div>`;

  return `<div class="pc pc-${esc(kind)}"><div class="pc-body">${title}${risks}${fields}${diff}${note}</div>${btns}${always}${reason}</div>`;
}
