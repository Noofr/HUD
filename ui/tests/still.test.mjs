// A CSS loop that runs makes the web view draw the whole see-through window anew for every frame, so each one is held
// still until the pointer is on it. The `animation` shorthand also sets the play state: the rule that holds must come later.
import { test } from "node:test";
import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";

const files = globSync(["../*.html", "../dashboard/*.css", "../modules/*/*.{css,html}", "../setup/*.css"], { cwd: import.meta.dirname });

test("every endless animation is held still", () => {
  let loops = 0;
  for (const f of files) {
    const rules = [...readFileSync(new URL(f, import.meta.url), "utf8").matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, on, what]) => ({ on, what }));
    rules.forEach(({ on, what }, n) => {
      if (!/animation:[^;]*infinite/.test(what)) return;
      loops++;
      const name = on.match(/[.#][\w-]+(?=[^.#]*$)/)[0];
      const held = /infinite[^;]*;.*animation-play-state: paused/s.test(what) || rules.slice(n + 1).some((r) => r.on.includes(name) && !r.on.includes(":hover") && /animation-play-state: paused/.test(r.what));
      assert.ok(held, `${f}: ${on.trim().slice(-80)}`);
    });
  }
  assert.ok(loops >= 5, `found ${loops}`);
});
