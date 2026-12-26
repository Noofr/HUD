// A line of news at the bottom of the page, with a button at most.
import { esc } from "./dom.js";

let timer = 0;
const box = () => document.getElementById("toast");
export const hideToast = () => {
  clearTimeout(timer);
  const t = box(), button = t.querySelector(".t-undo");
  t.classList.remove("on", "act");
  if (button) button.disabled = true;
};

export function toast(title, detail = "", { action, onAction, ms = action ? 6000 : 4200 } = {}) {
  const t = box();
  t.innerHTML = `<div class="t-msg">${esc(title)}${detail ? `<small>${esc(detail)}</small>` : ""}</div>${action ? `<button type="button" class="t-undo">${esc(action)}</button>` : ""}`;
  t.classList.add("on");
  t.classList.toggle("act", !!action);
  if (action && onAction) t.querySelector(".t-undo").addEventListener("click", () => { hideToast(); onAction(); }, { once: true });
  clearTimeout(timer);
  if (ms) timer = setTimeout(hideToast, ms);
}

/** Takes the button away with its line: what it would do is no longer true. */
export const dropToastAction = () => { if (box().classList.contains("act")) hideToast(); };
