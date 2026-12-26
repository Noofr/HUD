// The HUD's plug-in for OpenCode.
// It tells the HUD what OpenCode is doing and lets you answer its requests there. The HUD's Setup writes this file and
// takes it out again, and leaves it alone once anybody has changed it. Without the HUD it does nothing, and OpenCode asks as ever.
import { spawn } from "node:child_process";
import { resolve } from "node:path";

const HOOK = __HOOK__;
const AGAIN_MS = 60_000; // the HUD takes a session for closed that says nothing for five minutes
const CALLS_KEPT = 50;

export const Hud = async (ctx, _options, start = spawn) => {
  const sessions = new Map(); // by id: {id, boss, title, type, cwd, busy, told}
  const gone = new Set(); // sessions that were deleted
  const prompts = new Map(); // the first one of each session
  const calls = new Map(); // what the tools that run now were called with, by session and call
  const asked = new Map(); // requests without an answer
  let before = Promise.resolve();

  // Runs the HUD's hook program with one message. Whatever goes wrong with it ends as "no answer".
  const hook = (message) => {
    let child;
    const answer = new Promise((done) => {
      try {
        child = start(HOOK, ["--agent", "opencode"], { stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
        let out = "";
        child.stdout.on("data", (d) => { out += d; });
        child.on("error", () => done(""));
        child.on("close", (code) => done(code === 0 ? out : ""));
        child.stdin.on("error", () => {});
        child.stdin.end(JSON.stringify(message));
      } catch {
        done("");
      }
    });
    return { answer, stop: () => { try { child?.kill(); } catch {} } };
  };

  const keep = (info) => {
    const [, title, type] = /^(.*?)(?: \(@(\S+) subagent\))?$/s.exec(info.title ?? "");
    const s = sessions.get(info.id) ?? { id: info.id, busy: false, told: false };
    Object.assign(s, { boss: info.parentID, title: /^(New|Child) session - \d/.test(title) ? "" : title, type: info.agent ?? type, cwd: info.directory ?? ctx.directory });
    sessions.set(s.id, s);
    return s;
  };
  // One that was there before this plug-in is asked for.
  const find = async (id) => {
    if (sessions.has(id)) return sessions.get(id);
    const { data } = await ctx.client.session.get({ path: { id } });
    if (!data || gone.has(id)) throw new Error("no such session");
    return sessions.get(id) ?? keep(data);
  };
  const message = async (event, s, more) => {
    let [top, depth] = [s, 0];
    while (top.boss && depth < 16) [top, depth] = [await find(top.boss), depth + 1];
    top.told = true;
    return { hook_event_name: event, session_id: top.id, cwd: top.cwd, ...(depth ? { agent_id: s.id } : {}), ...more?.(depth) };
  };
  // One after the other, or the HUD could hear of the end first.
  const tell = (event, s, more) => (before = before.then(async () => hook(await message(event, s, more)).answer).catch(() => {}));

  const works = (s) => s.boss
    ? tell("SubagentStart", s, (depth) => ({ agent_type: s.type, description: s.title, depth }))
    : tell("UserPromptSubmit", s, () => ({ prompt: s.title || prompts.get(s.id) }));
  const rests = (s) => tell(s.boss ? "SubagentStop" : "Stop", s);

  // The two sides of a unified diff, and the lines of the file at which its changes begin.
  const sides = (diff) => {
    const [out, into, at] = [[], [], []];
    let line = 0, changing = false;
    for (const l of diff.split("\n")) {
      const hunk = /^@@ -(\d+)/.exec(l);
      if (hunk) [line, changing] = [Math.max(1, +hunk[1]), false];
      if (hunk || !line || l[0] === "\\") continue; // the last: "\ No newline at end of file"
      const side = { "-": out, "+": into }[l[0]];
      if (side && !changing) at.push(line);
      side?.push(l.slice(1));
      changing = !!side;
      if (l[0] !== "+") line++;
    }
    return [out.join("\n"), into.join("\n"), at.length ? `Line${at.length > 1 ? "s" : ""} ${at.join(", ")}` : undefined];
  };
  const callOf = (session, call) => `${session} ${call}`;
  // The request as Claude Code would put it; the HUD shows it like one of those. Nothing for one that it could not show in full.
  const request = (p, s) => {
    const meta = p.metadata ?? {}, call = calls.get(callOf(p.sessionID, p.tool?.callID)), args = call ?? {}, patterns = (p.patterns ?? []).join(", ");
    switch (p.permission) {
      case "bash":
        // OpenCode's request does not say in which folder it runs; only the call does
        return call && ["Bash", { command: meta.command || args.command || patterns, description: args.description, workdir: resolve(s.cwd, args.workdir || ".") }];
      case "edit": {
        if (args.patchText) return ["apply_patch", { command: args.patchText }];
        const file_path = meta.filepath || patterns, diff = meta.diff ?? "", [old_string, new_string, where] = sides(diff);
        if (/^@@ -0,0 /m.test(diff)) return ["Write", { file_path, content: new_string }];
        // what comes out and what goes in does not say which belongs to which, nor that only the end of the last line changes
        const more = where?.includes(",") || diff.includes("\n\\ ");
        return ["Edit", { file_path, old_string, new_string, where, changes: more ? diff.slice(diff.search(/^@@ /m)) : undefined }];
      }
      case "webfetch":
        return ["WebFetch", { url: meta.url || args.url || patterns }];
      case "websearch":
        return ["WebSearch", { query: meta.query || args.query || patterns }];
      case "external_directory":
        return ["external_directory", { command: meta.command, file_path: meta.filepath, directories: meta.directories ?? (meta.parentDir ? [meta.parentDir] : p.patterns) }];
      default:
        return [p.permission, { ...(patterns && patterns !== "*" ? { patterns } : {}), ...meta, ...args }];
    }
  };

  // Whether OpenCode has the answer, this one or its own.
  const reply = async (p, { behavior, message }, open) => {
    const yes = behavior === "allow";
    try {
      // the way of OpenCode's own window, which takes a reason
      const r = await ctx.client._client.post({ url: `/permission/${p.id}/reply`, headers: { "content-type": "application/json" }, body: yes ? { reply: "once" } : { reply: "reject", message } });
      if (r.response?.ok) return true;
    } catch {}
    if (!open()) return true;
    try {
      const r = await ctx.client.postSessionIdPermissionsPermissionId({ path: { id: p.sessionID, permissionID: p.id }, body: { response: yes ? "once" : "reject" } });
      return !!r.response?.ok || !open();
    } catch {
      return !open();
    }
  };
  const ask = async (p) => {
    const mine = { stop: null }, open = () => asked.get(p.id) === mine;
    asked.set(p.id, mine);
    try {
      const s = await find(p.sessionID), asks = request(p, s);
      if (!asks) {
        if (open()) await tell("Notification", s);
        return;
      }
      const [tool_name, tool_input] = asks;
      const sent = await message("PermissionRequest", s, () => ({ tool_name, tool_input }));
      if (!open()) return; // answered meanwhile
      const { answer, stop } = hook(sent);
      mine.stop = stop;
      const said = await answer;
      if (!open()) return;
      let decision;
      try {
        const o = JSON.parse(said).hookSpecificOutput;
        if (o.hookEventName === "PermissionRequest") decision = o.decision;
      } catch {}
      const clear = decision?.behavior === "allow" || decision?.behavior === "deny";
      if (!clear || !(await reply(p, decision, open))) await tell("Notification", s); // it waits in its own window
    } finally {
      if (open()) asked.delete(p.id);
    }
  };
  const answered = (id) => {
    const a = asked.get(id);
    asked.delete(id);
    a?.stop?.();
  };

  const on = {
    "session.created": async ({ info }) => { keep(info); },
    "session.status": async ({ sessionID, status }) => {
      const s = await find(sessionID), busy = status.type !== "idle";
      if (busy === s.busy) return;
      s.busy = busy;
      (busy ? works : rests)(s);
    },
    "session.deleted": async ({ info }) => {
      const known = sessions.get(info.id), s = known ?? keep(info);
      gone.add(info.id);
      sessions.delete(info.id);
      prompts.delete(info.id);
      if (known || !s.boss) tell(s.boss ? "SubagentStop" : "SessionEnd", s);
    },
    "permission.asked": ask,
    "permission.replied": async (p) => { answered(p.requestID ?? p.permissionID); },
    "question.asked": async ({ sessionID }) => { tell("Notification", await find(sessionID)); },
    "question.replied": async ({ sessionID }) => { works(await find(sessionID)); },
    "question.rejected": async ({ sessionID }) => { works(await find(sessionID)); },
  };
  const again = setInterval(() => { for (const s of sessions.values()) if (s.busy) works(s); }, AGAIN_MS);
  again.unref?.();

  return {
    // OpenCode does not wait for what this starts, and never hears of a mistake in it.
    event: async (e) => { try { on[e.event.type]?.(e.event.properties).catch(() => {}); } catch {} },
    "chat.message": async (at, out) => {
      try {
        const text = out.parts.filter((p) => p.type === "text" && !p.synthetic).map((p) => p.text).join(" ").trim();
        if (text && !prompts.has(at.sessionID)) prompts.set(at.sessionID, text.slice(0, 200));
      } catch {}
    },
    "tool.execute.before": async (at, out) => {
      try {
        calls.set(callOf(at.sessionID, at.callID), out.args);
        if (calls.size > CALLS_KEPT) calls.delete(calls.keys().next().value); // one that failed does not say so
      } catch {}
    },
    "tool.execute.after": async (at) => { calls.delete(callOf(at?.sessionID, at?.callID)); },
    // OpenCode calls this when it ends, also when its window is closed.
    dispose: async () => {
      clearInterval(again);
      for (const id of [...asked.keys()]) answered(id);
      for (const s of sessions.values()) if (s.told && !s.boss) tell("SessionEnd", s);
      await Promise.race([before, new Promise((r) => setTimeout(r, 1000))]);
    },
  };
};
