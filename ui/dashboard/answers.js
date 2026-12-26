// Where an answer to a request leaves from: once for each request, however often it is clicked and even when the tile it
// was clicked in is taken away and put back meanwhile.
import { pruneGone } from "../perm-answers.js";

const keyOf = (p) => `${p.machine}:${p.id}`;

// send(path, body): one call to the HUD. changed(): a request was answered.
export function createAnswers({ send, changed }) {
  const onItsWay = new Map(), done = new Set();   // done: answered here, or handed to the terminal; away until the news no longer has it

  async function deliver(p, body, what) {
    const ok = !!(await send(`/api/permission/${encodeURIComponent(p.id)}/${what}`, { ...body, machine: p.machine })).ok;
    if (ok) { done.add(keyOf(p)); changed(); }
    return ok;
  }

  return {
    /** Whether the HUD took it. `what`: "decide", or "cancel" to hand it back to the terminal. */
    async answer(p, body, what = "decide") {
      const key = keyOf(p);
      if (done.has(key)) return true;
      if (!onItsWay.has(key)) onItsWay.set(key, deliver(p, body, what).finally(() => onItsWay.delete(key)));
      return onItsWay.get(key);
    },
    /** Those of `perms`, the newest news, that still wait. */
    open(perms) { pruneGone(done, perms, keyOf); return perms.filter((p) => !done.has(keyOf(p))); },
  };
}
