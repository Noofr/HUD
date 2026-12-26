# Agents

The HUD shows the coding agents on your computer side by side, whichever model they use: it never talks to a model itself. **Setup…**, **Agents** lists those it found, each with a switch. An agent that is switched off is not shown and gets no answers.

| | Sessions, tasks, history | Continue | How much of the plan is used | Answers requests |
|---|---|---|---|---|
| **Claude Code** | yes | yes | yes | yes, through its `PermissionRequest` hook |
| **Codex** | yes | yes | yes, from its own logs | yes, through its `PermissionRequest` hook |
| **Antigravity** | yes | yes | yes, from `agy usage` | no: it has no event for "about to ask". Answer in its own window |
| **Qwen Code** | sessions and helpers, while it runs | yes | no | yes, through its `PermissionRequest` hook |
| **OpenCode** | sessions and helpers, while it runs | yes | no | yes, through a small plug-in that Setup adds |
| An agent that you describe | while it runs, if its hooks tell | if it can | no | if it has a `PermissionRequest` hook like Claude Code's |

**When the HUD answers.** Only when an agent says that it is about to ask you, and only with your click. Without a click, with the HUD closed, or after 110 seconds, the agent asks in its own window as before. The HUD never answers an event that comes before every tool: there no answer means yes, and the HUD must not be what lets something run.

**Codex** asks once whether you trust the new hook when it starts next. Say yes there, or the hook stays off. Codex takes a plain yes or no, with a reason for the no: "always allow" stays in its own window.

**Qwen Code** opens its own question only after the HUD has let go of the request: click in the HUD, or hand the request back there. Tried with 0.31.1.

**OpenCode** has no hooks, so Setup writes a plug-in, `~/.config/opencode/plugins/hud.js`. It calls the same hook program, and OpenCode asks in its own window at the same time: whoever answers first counts. When OpenCode wants to reach outside the project folder it asks for the folder, and by default runs the command without a second question; the card shows that command. Tried with 1.19.6. An OpenCode that keeps its settings in another folder (`XDG_CONFIG_HOME`) does not find the plug-in.

Both were tried on Linux, not yet on Windows or a Mac.

## The hook of Claude Code

For each agent, the setup window adds the hook when you click **Add the hook**, and shows the lines first. For Claude Code, `hud-app --install-hook` (with its [full path](install.md#where-things-are)) does the same. It keeps a copy of `~/.claude/settings.json` (`settings.json.bak-YYYYMMDD-HHMMSS`) and adds a `hooks.PermissionRequest` entry pointing to `hud-hook` with a 120-second timeout.

When Claude Code requests permission, `hud-hook` reads `~/.hud-app/server.json` to find the local HTTP port and `X-HUD-Token`, submits the request to `127.0.0.1`, and waits up to 110 seconds for your click in the HUD. If the HUD is not running, returns an error, or times out, the hook prints nothing and exits `0` so Claude Code shows its normal terminal prompt. It never auto-approves.

To remove it, click **Remove the hook** in the same place, or run `hud-app --uninstall-hook`.

Restart open sessions after installing or removing the hook.

## The crew

The dashboard has one small figure for each agent that runs: one for a session, one for each of its helpers, and none for a session that is over or has fallen silent. The size shows the rank: the session's own agent is the biggest, its helper is smaller, a helper's helper smaller again. Claude Code (a sharp-eared one), Codex (a small screen), Antigravity (a planet) and Qwen Code (a river animal with a scarf) have figures of their own; every other agent has a round one in its own colour. All are drawings of this project, none is a copy of a company's mascot or logo. All figures are drawn in one file, `ui/crew-figure.js`.

## Describe another agent

An agent whose hooks have the form of Claude Code's needs no new version of the HUD, only a file: `agents/<any name>.json` in the HUD's folder (`~/.hud-app/`). The HUD reads it when it starts. A file with a mistake is left out, and `hud.log` says why.

```json
{
  "id": "some-agent",
  "name": "Some Agent",
  "command": "some-agent",
  "resume": ["--resume", "{id}"],
  "hooks": {
    "file": ".some-agent/settings.json",
    "events": {
      "PermissionRequest": "ask",
      "UserPromptSubmit": "working",
      "Notification": "asked",
      "Stop": "waiting",
      "SessionEnd": "ended"
    },
    "milliseconds": false
  },
  "tools": { "run_shell_command": "Bash", "write_file": "Write" },
  "hint": "Restart Some Agent after this."
}
```

| Field | Meaning |
|---|---|
| `id` | Small letters, digits and `-`. It must not be that of another agent. |
| `name` | What the HUD calls it. |
| `command` | The program, as you type it in a terminal, without a path. |
| `resume` | Optional. What follows the program to continue a session; `{id}` is where the session's id goes. Without it there is no **Continue**. |
| `hooks.file` | The `.json` file in which the agent looks for hooks, seen from your home folder. Two agents cannot share one. |
| `hooks.events` | The agent's events, and what each means: `ask` (it is about to ask, and takes the answer; only `PermissionRequest` can be this), `asked` (it asks in its own window), `working`, `waiting`, `ended`, `helper` (a helper started; the message names it with `agent_id`, and may have `agent_type`, `description` and `depth`, 1 for a helper of the session) or `helper_ended`. |
| `hooks.milliseconds` | `true` when the agent counts the time limit of a hook in thousandths of a second. |
| `tools` | Optional. The agent's name of a tool, and Claude Code's name of the same one, so that a request is shown the same way. |
| `hint` | Optional. What to know when the hook is set up; Setup shows it. |

Then open **Setup…**, **Agents** and add its hook. The HUD writes its lines into `hooks.file` and keeps a copy of the file as it was.

What the agent has to do: start the hook with a JSON object on its standard input that has `hook_event_name`, `session_id`, `cwd`, and for a request `tool_name` and `tool_input`; and read `{"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}}` (or `"deny"` with a `message`) from its standard output. No output means that it asks by itself.

Take such a file only from somebody you trust: **Continue** starts the program that it names.
