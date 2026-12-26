// Bridges the pages' pywebview API onto the Tauri shell (parent frame). No-op outside the shell.
(() => {
  let host = null;
  try { if (window.parent !== window && window.parent.hudHost) host = window.parent.hudHost; } catch (e) {}
  if (!host) return;
  const names = ["get_settings", "save_settings", "quit", "has_dashboard", "widget_rect", "open_dashboard", "show_widget", "dashboard_folded", "drag_widget", "typing"];
  const api = {};
  for (const n of names) api[n] = (...args) => Promise.resolve(host.call(n, args, /dashboard/.test(location.pathname) ? "dash" : "widget"));
  api.has_dashboard = () => Promise.resolve(true);
  window.pywebview = { api };
  document.addEventListener("DOMContentLoaded", () => {
    setTimeout(() => window.dispatchEvent(new Event("pywebviewready")), 0);
  }, { once: true });
})();
