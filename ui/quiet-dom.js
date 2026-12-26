/* Change text on the page without swapping DOM nodes. Load it first, in every page.
   WebKit on the Mac (seen on macOS 27.2) keeps every child that `textContent =` or `innerHTML =` replaces on a list owned by the
   document that is never emptied, and with it the node's style and layout data. The dashboard redraws numbers every animation
   frame and lists every second, so its page process grew ~8 MB a minute, to ~6 GB after a day. WebView2 on Windows frees them.
   So, on every page:
   - textContent on an element whose only child is a non-empty text node changes that node's data instead (same result, no swap;
     unchanged text writes nothing);
   - innerHTML with the same markup as this element's last write is skipped while its children still read back as they did then.
   Everything else goes through the real setters. */
(() => {
  const N = Node.prototype, E = Element.prototype;
  if (N.__hudQuiet) return;
  const text = Object.getOwnPropertyDescriptor(N, "textContent"), html = Object.getOwnPropertyDescriptor(E, "innerHTML");
  if (!text || !text.set || !html || !html.set) return;
  Object.defineProperty(N, "__hudQuiet", { value: true });
  Object.defineProperty(N, "textContent", { configurable: true, enumerable: text.enumerable, get: text.get,
    set(v) {
      const s = v == null ? "" : String(v), t = this.firstChild;
      if (s && this.nodeType === 1 && t && t.nodeType === 3 && t.data && !t.nextSibling) { if (t.data !== s) t.data = s; return; }
      text.set.call(this, v);
    } });
  const last = new WeakMap();   // element -> [markup written, markup read back right after]
  Object.defineProperty(E, "innerHTML", { configurable: true, enumerable: html.enumerable, get: html.get,
    set(v) {
      const s = String(v), w = last.get(this);
      if (w && w[0] === s && html.get.call(this) === w[1]) return;
      html.set.call(this, s);
      last.set(this, [s, html.get.call(this)]);
    } });
})();
