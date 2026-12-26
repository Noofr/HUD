// Add-ons in the edit drawer and the install screen.
import { esc } from "./dom.js";

const FOCUSABLE = 'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

export function installTitle(look) {
  const name = look.name || look.id || "";
  if (look.allow) return `Let "${name}" contact websites?`;   // its folder was placed by hand
  return look.replaces
    ? `Update "${name}" from ${look.replaces} to ${look.version || ""}?`
    : `Install "${name}" ${look.version || ""} from ${look.from || ""}?`;
}

export function installWarning(look) {
  const sees = (look.sees || []).map((s) => s.about).filter(Boolean);
  const hosts = (look.hosts || []).map((h) => (typeof h === "string" ? h : h?.name)).filter(Boolean);
  if (!sees.length || !hosts.length) return "";
  return `It could send ${sees.join(", ")} to ${hosts.join(", ")}.`;
}

export function renderInstallDialog(look, { installing = false, error = "" } = {}) {
  const sees = look.sees || [];
  const hosts = look.hosts || [];
  const markNew = !!look.replaces || look.allow;
  const yes = look.allow ? ["Allow", "Allowing…"] : look.replaces ? ["Update", "Updating…"] : ["Install", "Installing…"];
  const chip = (isNew) => (markNew && isNew ? '<span class="ad-new">new</span>' : "");
  const seesHtml = sees.length
    ? sees.map((s) => `<span class="ad-list-item">${esc(s.about)}${chip(s.new)}</span>`).join("")
    : "nothing of yours";
  const hostsHtml = hosts.length
    ? hosts.map((h) => {
        const name = typeof h === "string" ? h : h?.name;
        const isNew = typeof h === "object" && !!h?.new;
        return `<span class="ad-list-item">${esc(name)}${chip(isNew)}</span>`;
      }).join("")
    : "no websites";
  const warn = installWarning(look);

  return `
    <div class="ad-dlg" role="dialog" aria-modal="true" aria-labelledby="addonDlgTitle" tabindex="-1">
      <div class="ad-dlg-title" id="addonDlgTitle">${esc(installTitle(look))}</div>
      ${look.description ? `<div class="ad-dlg-desc">${esc(look.description)}</div>` : ""}
      <div class="ad-dlg-rows">
        <div class="ad-dlg-row">
          <div class="ad-dlg-k">Can see</div>
          <div class="ad-dlg-v">${seesHtml}</div>
        </div>
        <div class="ad-dlg-row">
          <div class="ad-dlg-k">Can contact</div>
          <div class="ad-dlg-v">${hostsHtml}</div>
        </div>
      </div>
      <div class="ad-dlg-notes">
        ${warn ? `<div>${esc(warn)}</div>` : ""}
        ${look.saved ? "<div>It could also send what its tiles have saved.</div>" : ""}
        <div>It cannot approve requests, run programs or change settings.</div>
        ${!look.replaces ? "<div>Install only what you trust.</div>" : ""}
      </div>
      ${error ? `<div class="ad-err" role="alert">${esc(error)}</div>` : ""}
      <div class="ad-dlg-acts">
        <button class="btn quiet" type="button" id="addonCancel"${installing ? " disabled" : ""}>Cancel</button>
        <button class="btn go" type="button" id="addonInstall"${installing ? " disabled" : ""}>${yes[+installing]}</button>
      </div>
    </div>`;
}

export function createAddons(page) {
  let data = null;
  let fromText = "";
  let lookBusy = false;
  let lookError = "";
  let confirmRemoveId = null;
  const busy = new Map();
  const addonErrors = new Map();

  let dlg = null;
  let openLook = null;
  let installing = false;
  let dlgError = "";
  let prevFocus = null;

  const redraw = () => {
    if (page.editing) page.editor?.renderDrawer();
  };

  async function change(path, body, accepted) {
    if (!await page.tiles.flushAllData()) return [{ ok: false, error: "Could not save tile data." }, ""];
    return page.store.reload(async () => {
      const res = await page.api(path, body);
      if (res?.ok) accepted?.();
      return res;
    });
  }

  async function refresh() {
    const res = await page.read("/api/addons");
    if (!res) {
      if (data !== null) {
        data = null;
        redraw();
      }
      return;
    }
    data = res;
    redraw();
  }

  function ensureDialog() {
    if (dlg) return dlg;
    dlg = document.getElementById("addonDialog");
    if (!dlg) {
      dlg = document.createElement("div");
      dlg.id = "addonDialog";
      dlg.className = "ad-backdrop";
      dlg.hidden = true;
      document.body.append(dlg);
    }
    dlg.addEventListener("click", (e) => {
      if (e.target.id === "addonCancel") cancelDialog();
      else if (e.target.id === "addonInstall") confirmInstall();
    });
    dlg.addEventListener("mousedown", (e) => { if (installing) e.preventDefault(); });
    dlg.addEventListener("keydown", (e) => {
      if (!openLook) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        cancelDialog();
        return;
      }
      if (e.key === "Tab") {
        const items = [...dlg.querySelectorAll(FOCUSABLE)];
        if (!items.length || installing) { e.preventDefault(); return; }
        const first = items[0], last = items[items.length - 1];
        if (e.shiftKey && (document.activeElement === first || !dlg.contains(document.activeElement))) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && document.activeElement === last) {
          e.preventDefault();
          first.focus();
        }
      }
    });
    return dlg;
  }

  function drawDialog() {
    const box = ensureDialog();
    if (!openLook) {
      box.hidden = true;
      box.innerHTML = "";
      return;
    }
    box.innerHTML = renderInstallDialog(openLook, { installing, error: dlgError });
    box.hidden = false;
    if (installing) box.querySelector(".ad-dlg")?.focus();
  }

  function openDialog(look) {
    prevFocus = document.activeElement;
    openLook = look;
    installing = false;
    dlgError = "";
    drawDialog();
    dlg.querySelector("#addonCancel")?.focus();
  }

  function closeDialog() {
    openLook = null;
    installing = false;
    dlgError = "";
    if (dlg) {
      dlg.hidden = true;
      dlg.innerHTML = "";
    }
    if (prevFocus && prevFocus.isConnected) prevFocus.focus();
    prevFocus = null;
  }

  function cancelDialog() {
    if (!openLook || installing) return;
    const ticket = openLook.ticket;
    closeDialog();
    Promise.resolve(page.api("/api/addons/cancel", { ticket })).catch((e) => page.hudLog?.("cancel addon failed: " + e));
  }

  async function confirmInstall() {
    if (!openLook || installing) return;
    installing = true;
    dlgError = "";
    drawDialog();
    try {
      const [res, lost] = await change("/api/addons/install", { ticket: openLook.ticket }, () => {
        fromText = "";
        closeDialog();
      });
      if (res?.ok) {
        if (lost) page.toast(lost);
        await refresh();
      } else {
        installing = false;
        dlgError = res?.error || "Could not install add-on.";
        drawDialog();
        dlg.querySelector("#addonCancel")?.focus();
      }
    } catch (e) {
      installing = false;
      dlgError = "The HUD did not respond.";
      drawDialog();
      dlg.querySelector("#addonCancel")?.focus();
      page.hudLog?.("install addon failed: " + e);
    }
  }

  async function doLook() {
    if (lookBusy) return;
    lookBusy = true;
    lookError = "";
    redraw();
    try {
      const res = await page.api("/api/addons/look", { from: fromText.trim() });
      lookBusy = false;
      if (res?.ok) {
        redraw();
        openDialog(res);
      } else {
        lookError = res?.error || "Could not load add-on.";
        redraw();
      }
    } catch (e) {
      lookBusy = false;
      lookError = "The HUD did not respond.";
      redraw();
      page.hudLog?.("look addon failed: " + e);
    }
  }

  async function restoreRemoved() {
    try {
      const [res, lost] = await change("/api/addons/restore", {});
      if (res?.ok) {
        if (lost) page.toast(lost);
        await refresh();
      } else {
        page.toast(res?.error || "Could not restore add-on.");
      }
    } catch (e) {
      page.toast("The HUD did not respond.");
      page.hudLog?.("restore addon failed: " + e);
    }
  }

  async function runAddonAction(id, action, path, body, label = id) {
    if (busy.has(id)) return;
    busy.set(id, action);
    addonErrors.delete(id);
    redraw();
    try {
      const [res, lost] = await change(path, body);
      busy.delete(id);
      if (res?.ok) {
        if (res.ticket) {
          redraw();
          openDialog(res);
          return;
        }
        confirmRemoveId = null;
        if (action === "remove") {
          page.toast(`${label} removed`, lost, { action: "Undo", onAction: restoreRemoved });
        } else if (lost) page.toast(lost);
        await refresh();
      } else {
        addonErrors.set(id, res?.error || "Action failed.");
        redraw();
      }
    } catch (e) {
      busy.delete(id);
      addonErrors.set(id, "The HUD did not respond.");
      redraw();
      page.hudLog?.(`${action} addon failed: ` + e);
    }
  }

  function renderAddon(a) {
    const id = a.id;
    const name = a.name || id;
    const act = busy.get(id);
    const err = addonErrors.get(id) || "";
    const fromLabel = a.kind === "hand" ? "Placed by hand" : (a.from || "");
    const followsLabel = a.follows ? ` (${a.follows})` : "";
    const confirming = confirmRemoveId === id;

    return `
      <div class="ad-card" data-addon-id="${esc(id)}">
        <div class="ad-head">
          <span class="ad-name">${esc(name)}</span>
          ${a.version ? `<span class="ad-ver">${esc(a.version)}</span>` : ""}
          ${a.update ? `<span class="dr-chip">Update ${esc(a.update)}</span>` : ""}
        </div>
        ${fromLabel || followsLabel ? `<div class="ad-from-txt">${esc(fromLabel + followsLabel)}</div>` : ""}
        ${a.blocked?.length ? `<div class="ad-blocked">Blocked: ${esc(a.blocked.join(", "))}</div>` : ""}
        ${confirming ? `
          <div class="ad-confirm">
            <div>Remove ${esc(name)} and its tiles on this machine?</div>
            <div class="ad-acts">
              <button class="btn ad-danger" type="button" data-addon-remove-confirm="${esc(id)}"${act ? " disabled" : ""}>${act === "remove" ? "Removing…" : "Remove"}</button>
              <button class="btn quiet" type="button" data-addon-remove-cancel="${esc(id)}"${act ? " disabled" : ""}>Keep</button>
            </div>
          </div>
        ` : `
          <div class="ad-acts">
            ${a.blocked?.length ? `<button class="btn" type="button" data-addon-allow="${esc(id)}"${act ? " disabled" : ""}>${act === "allow" ? "Looking…" : "Allow websites…"}</button>` : ""}
            ${a.update ? `<button class="btn go" type="button" data-addon-update="${esc(id)}"${act ? " disabled" : ""}>${act === "update" ? "Updating…" : "Update"}</button>` : ""}
            ${a.undo ? `<button class="btn quiet" type="button" data-addon-undo="${esc(id)}"${act ? " disabled" : ""}>${act === "undo" ? "Undoing…" : "Undo"}</button>` : ""}
            ${a.kind !== "hand" ? `<button class="btn quiet" type="button" data-addon-remove="${esc(id)}"${act ? " disabled" : ""}>Remove</button>` : ""}
          </div>
        `}
        ${err ? `<div class="ad-err" role="alert">${esc(err)}</div>` : ""}
      </div>`;
  }

  function section() {
    if (!data) return "";
    const list = Array.isArray(data.addons) ? data.addons : [];
    return `
      <div class="ad-sec">
        <div class="dr-lbl">Add-ons</div>
        <div class="ad-from">
          <input type="text" id="addonFrom" placeholder="Add from… link, zip, or folder" value="${esc(fromText)}" aria-label="Add from">
          <button class="btn go" type="button" id="addonLook"${lookBusy ? " disabled" : ""}>${lookBusy ? "Looking…" : "Look"}</button>
        </div>
        ${lookError ? `<div class="ad-err" role="alert">${esc(lookError)}</div>` : ""}
        ${list.map(renderAddon).join("")}
      </div>`;
  }

  function wire(box) {
    box.addEventListener("input", (e) => {
      if (e.target.id === "addonFrom") fromText = e.target.value;
    });
    box.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && e.target.id === "addonFrom") {
        e.preventDefault();
        doLook();
      }
    });
    box.addEventListener("click", (e) => {
      if (e.target.id === "addonLook") { doLook(); return; }
      const allowId = e.target.dataset.addonAllow;
      if (allowId) { runAddonAction(allowId, "allow", "/api/addons/allow", { id: allowId }); return; }
      const updateId = e.target.dataset.addonUpdate;
      if (updateId) { runAddonAction(updateId, "update", "/api/addons/update", { id: updateId }); return; }
      const undoId = e.target.dataset.addonUndo;
      if (undoId) { runAddonAction(undoId, "undo", "/api/addons/undo", { id: undoId }); return; }
      const rmId = e.target.dataset.addonRemove;
      if (rmId) { confirmRemoveId = rmId; addonErrors.delete(rmId); redraw(); return; }
      const rmCancel = e.target.dataset.addonRemoveCancel;
      if (rmCancel) { confirmRemoveId = null; redraw(); return; }
      const rmConfirm = e.target.dataset.addonRemoveConfirm;
      if (rmConfirm) {
        const entry = (data?.addons || []).find((a) => a.id === rmConfirm);
        runAddonAction(rmConfirm, "remove", "/api/addons/remove", { id: rmConfirm }, entry?.name || rmConfirm);
      }
    });
  }

  return { section, wire, refresh, isOpen: () => !!openLook };
}
