/* No browser right-click menu (Save image, Copy, ...): it opens as a popup over other apps. Text fields keep it. */
addEventListener("contextmenu", (e) => { if (!e.target.closest?.("input, textarea, [contenteditable=''], [contenteditable='true']")) e.preventDefault(); }, true);
