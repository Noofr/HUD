// The HUD's window has the keyboard only while the user types in one of its text boxes (`WindowLayer::typing` in hud-app), or
// works in a part marked `data-keys`, which has a use for keys of its own (Escape and Ctrl+Z in edit mode); otherwise their
// keys belong to the program in front. The widget and the dashboard run this, and it tells the app when that is. Only the
// user's own click starts it. A box without the keyboard must not look as if it had it, so it is left as soon as the window is
// without.

const takesText = (el) => /^(INPUT|TEXTAREA)$/.test(el?.tagName) && !/^(button|checkbox|color|file|image|radio|range|reset|submit)$/.test(el.type);
const isFrame = (el) => el?.tagName === "IFRAME";

export function watchTyping(win = window) {
  const doc = win.document, now = () => win.performance.now();
  let box = null, pressed = -Infinity, check;   // box: where the user's keys go, a text box or a marked part here, or the frame of a module with one

  const ask = (f, on) => f.contentWindow?.postMessage({ hud: 1, type: "typing", on }, "*");   // the module: leave your box, or go back to it
  const tell = (on) => win.pywebview?.api.typing(on);

  function use(next, asked) {
    const was = box;
    box = next;
    if (box ? was && !asked : !was) return;
    win.clearInterval(check);
    if (box) check = win.setInterval(still, 1000);
    tell(!!box);
  }

  // The box can go without a word, and the keyboard too. While both are there the app hears so, and an update waits.
  function still() {
    if (doc.hasFocus()) look(); else leave();
    if (box) tell();
  }

  // An add-on can call focus() at any time, also in the dashboard while that is folded; what the user types elsewhere stays there.
  function keep() {
    const el = doc.activeElement;
    if (!box || !(isFrame(el) && el !== box ? !el.matches(":hover") : !doc.hasFocus() && win.parent.document.hasFocus())) return false;
    box.focus();
    if (isFrame(box)) ask(box, true);
    return true;
  }

  function look(asked) {   // asked: the user has just clicked; the frame, if it was in there
    if (asked !== doc.activeElement) keep();
    const was = box, el = doc.activeElement;
    use((isFrame(el) ? (el === was || el === asked) && el : (was || asked) && el && (takesText(el) ? el : el.closest("[data-keys]"))) || null, asked);
    if (was !== box && isFrame(was)) ask(was, false);
  }

  function leave() {
    const was = box;
    if (!was) return;
    use(null);
    if (isFrame(was)) ask(was, false); else doc.activeElement?.blur();
  }

  // Only a click that lands in the box or the marked part, or opens it, counts, not one elsewhere while a script has put the focus there.
  function press(e) {
    if (!e.isTrusted) return;
    pressed = now();
    const was = doc.activeElement;
    win.setTimeout(() => look(doc.activeElement !== was || was === e.target || !!was?.closest("[data-keys]")?.contains(e.target)));   // later, when the page has done its part
  }
  win.addEventListener("pointerdown", press, true);
  win.addEventListener("click", press, true);
  win.addEventListener("focusout", () => { win.setTimeout(keep); win.setTimeout(() => look(), 100); });   // the next box may be in a frame, which says so a moment later
  win.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;   // 229: WebKit's sign for the Enter that ends a composed word
    const el = e.target, text = takesText(el), done = text && (e.key === "Escape" || (e.key === "Enter" && el.tagName === "INPUT"));
    if (done || !text) win.setTimeout(() => { if (done) el.blur(); look(); });   // a key can also end what a marked part had a use for
  });

  // A module's word is not enough: its frame must have been pressed. Chromium sends that along (null: the module did not ask).
  // WebKit does not know it, so there the pointer must be on the frame and the last press not one of this page; the app makes
  // sure that there was one just now.
  const pressedIn = (f, e) => (e.userActivation === undefined ? f.matches(":hover") && now() - pressed > 1000 : !!e.userActivation?.isActive);
  win.addEventListener("message", (e) => {
    if (e.data?.hud !== 1 || e.data.type !== "typing" || typeof e.data.on !== "boolean") return;
    const f = [...doc.querySelectorAll("iframe")].find((x) => x.contentWindow === e.source);
    if (!f) return;
    if (!e.data.on) { if (f === box && !keep()) use(null); }
    else if (pressedIn(f, e)) { if (doc.activeElement !== f) f.focus(); look(f); }   // a frame in a process of its own can say so before the page knows
    else if (f !== box) ask(f, false);
  });
}
