# Configuration Reference

The HUD reads and writes `~/.hud-app/config.json` (or `~/.hud-app-dev/config.json` when started with `--dev`). If the file does not exist on startup, defaults are written automatically.

The HUD reads the file when it starts, so an edit counts after a restart. You can edit it while the HUD runs: when the HUD saves a setting, it changes only that one. Unknown keys at the top level and inside known sections are preserved.

See [examples/config.json](../examples/config.json) for a complete starting file.

## `budgets`

Token usage limits used for the 5-hour and weekly meters. Without **Plan limits** (`usage.plan_limits`) the meters compare what the logs on your computer say with these two numbers: set them to what fits your plan, or the percentages mean little.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `budgets.five_hour` | number | `15000000` | 5-hour rolling limit in weighted tokens (`input + 5x output + 1.25x cache write + 0.1x cache read`). |
| `budgets.week` | number | `150000000` | Weekly limit in weighted tokens. |
| `budgets._note` | string | built-in note | Optional note preserved with the `budgets` object. |

## `agents`

Which agents the HUD shows and answers, by their id: `claude`, `codex`, `antigravity`, or that of a described one. See [agents.md](agents.md).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `agents.<id>.on` | boolean | `true` | `false` hides the agent's sessions and hands its requests back to its own window. |

## `ui`

Window, visual, and dashboard layout options.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `ui.on_top` | boolean | `false` | Keep the widget above other windows. Synced between paired machines. |
| `ui.bg_opacity` | number | `0.82` | Widget background opacity (`0.0` to `1.0`). Synced between paired machines. |
| `ui.dash_opacity` | number | `0.64` | Dashboard module fill opacity (`0.0` to `1.0`). Synced between paired machines. |
| `ui.compact` | boolean | `false` | Use the compact widget size. |
| `ui.buddies` | boolean | `true` | Show buddy sprites in the HUD. Synced between paired machines. |
| `ui.effects` | boolean | `true` | Enable shader/glow backdrop effects. |
| `ui.background` | string | `"mesh"` | What moves behind the dashboard's tiles: `"mesh"` (mesh gradient), `"blob"` (soft blob) or `"cover"` (the album cover, blurred). Synced between paired machines. |
| `ui.view` | string | `"widget"` | Startup view state: `"widget"` or `"dashboard"`. |
| `ui.hidden` | string[] | `[]` | Session or project identifiers hidden from display (capped at 500 entries). Synced between paired machines. |
| `ui.widget_pos` | `[number, number]` or `null` | `null` | Widget position as `[x, y]` fractions (`0.0` to `1.0`) of the free screen span; `null` places it at the top-right. |
| `ui.sync_stamps` | object | `{}` | Internal last-writer-wins timestamps (`{ "<key>": { "t": number, "by": string } }`) for synced `ui` keys. |
| `ui.layout` | object | absent | Dashboard layout v4 JSON (max 64 KB serialized). When absent, the page shows the Default preset and saves a layout with your first change to it. A layout that an old version kept in the page (`localStorage["hud-dash-layout-v3"]`) is taken over once. |
| `ui.layout_sync` | boolean | `true` | Sync `ui.layout` between paired machines (settings sync, last writer wins). Not itself synced. |
| `ui.widget_sections` | string[] | `["now", "next", "needs", "agents", "usage"]` | Which sections the small widget shows, in order. Permission requests are always shown first. |

## `sync`

Optional peer-to-peer sync between your machines (sessions, permission requests, media status/controls, and synced UI settings).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `sync.machine` | string | host name (`"Mac"` / `"PC"` fallback) | Display name for this machine. |
| `sync.key` | string | `""` | Shared pairing secret sent in `X-HUD-Peer`. Sync is active only when both `sync.key` and `sync.peers` are non-empty. |
| `sync.peers` | object[] | `[]` | List of remote peers. Each entry is `{ "name"?, "host", "port"?, "ssh"? }`. |
| `sync.peers[].name` | string | `host` | Label shown in the UI and used for remote actions. |
| `sync.peers[].host` | string | required | Tailscale IP, LAN IP, or hostname of the peer (entries without a string `host` are ignored). |
| `sync.peers[].port` | number | `47822` | Peer HTTP port (`47822` by default). |
| `sync.peers[].ssh` | string | `host` | SSH host or `~/.ssh/config` alias used when continuing a session on this peer. |
| `sync.listen` | string | auto (Tailscale IP) | Local address for the peer HTTP server (e.g. `"192.168.1.10"` or `"0.0.0.0"`). Without it the HUD waits for a Tailscale address and asks again every 3 seconds; until then other computers cannot connect to this one. |
| `sync.allowed_cidrs` | string[] | Tailscale ranges | Extra source IP ranges allowed to reach the peer port, e.g. `["192.168.1.0/24"]`. Loopback (`127.0.0.0/8`, `::1`) and Tailscale (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`) are always allowed. |
| `sync.dev_peer` | boolean | `false` | Allow starting the peer server when running in `--dev` mode. |

## `brain`

Project discovery for the Projects list, Timeline, and 3D Brain view.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `brain.folders` | string[] | `["~/projects"]` | Your projects folders. Each folder inside one is a project; the Projects list and the Brain show no others. A project you hide in the Projects list leaves the Brain too. |
| `brain.status_dir` | string | `status` in a brain folder | Folder containing `<project>.md` status files (stage, next step, milestones). Without this setting it is the `status` folder in the first of `brain.folders` that has one. |

## `permissions`

Customizations for permission request cards and shell risk warnings.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `permissions.cards` | object[] | `[]` | Override how a tool's permission card is rendered: `{ "tool", "kind", "title"?, "fields" }`. |
| `permissions.cards[].tool` | string | `""` | Tool name pattern supporting `*` globs (for example `"mcp__db__*"`). |
| `permissions.cards[].kind` | string | `""` | Card category: `"shell"`, `"edit"`, `"web"`, `"mcp"`, `"ask"`, `"plan"`, or `"generic"`. |
| `permissions.cards[].title` | string | tool default | Optional card title override. |
| `permissions.cards[].fields` | string[] | `[]` | Tool input keys to display on the card. |
| `permissions.risky` | object[] | `[]` | Extra case-insensitive regex patterns flagged as shell risks after the built-in patterns: `{ "pattern", "label" }`. Invalid regexes are skipped and logged. |

## `launch`

How the HUD opens or resumes a remote peer session on this machine.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `launch.mode` | string | `"terminal"` | `"terminal"` (open an SSH terminal) or `"editor"` (open remote workspace in an editor). |
| `launch.terminal` | string | `"auto"` | Terminal to launch: `"auto"`, `"cmux"`, `"wmux"`, `"wt"`, `"terminal"`, `"iterm"`, `"ghostty"`, `"warp"`, `"alacritty"`, `"kitty"`, or `"custom"`. `"auto"` prefers `cmux` / `wmux` when installed, then these terminals, then the system terminal. On Linux: Ghostty, kitty or Alacritty, and `"custom"` for another one. |
| `launch.custom` | string | `""` | Custom command template when `launch.terminal` is `"custom"`. Must include `{cmd}` and may include `{cwd}` (max 1000 chars, no control characters; `cmd`/`cmd.exe` on Windows is rejected). On the Mac, start an app through `open`, for example `open -na MyTerm --args -e {cmd}`: a terminal that the command starts by itself closes whenever the HUD ends, also for an update. |
| `launch.editor` | string | `"vscode"` | Editor used when `launch.mode` is `"editor"`: `"vscode"`, `"cursor"`, or `"zed"`. |

## `modules`

Add-ons and your own dashboard modules, see [modules.md](modules.md).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `modules.dir` | string | `<data dir>/modules` | Folder holding custom modules (`<modules.dir>/<id>/module.json`). |
| `modules.check_updates` | boolean | `true` | Ask GitHub once a day whether an add-on installed from there has a newer version. |

## `update`

Self-update checks for release builds. Local builds (`VERSION == "0.0.0"`) do not run the updater.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `update.enabled` | boolean | `true` | Enable or disable automatic update checks. |
| `update.repo` | string | built-in `owner/name` | GitHub repository (`owner/name`) whose releases are checked and installed. Without it: the one whose workflow built the program. |
| `update.check_secs` | number | `3600` | Seconds between update checks (minimum `15`); doubles after a failed check, up to 6 hours. |
| `update.token` | string | absent | Optional GitHub token for private repositories. Moved to the macOS Keychain or Windows Credential Manager on startup (on Linux it stays in this file) and never logged. On macOS it is back in this file for the seconds that an update takes, because the Keychain gives it only to the version that stored it. |

## `media`

Media player integration used by the Music module and backdrop color sampling.

| Key | Type | Default | Meaning |
|---|---|---|---|
| `media.player` | string | `"auto"` | macOS: `"auto"`, `"spotify"`, `"music"`, or `"none"`. Windows: `"auto"` (any active media session), a substring of the app ID, or `"none"`. Linux: `"auto"` (Spotify if it runs, else any player that speaks MPRIS), a part of a player's name such as `"vlc"`, or `"none"`. A new `config.json` is written with `"none"`; the setup window asks. Covers may be loaded from Spotify. |

## `usage`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `usage.plan_limits` | bool | `true` | Ask Anthropic every two minutes how much of your plan is used. For this the HUD reads the sign-in that Claude Code stored and sends it to Anthropic (`api.anthropic.com`), and nowhere else. With `false` the meters show an estimate from the local logs. A new `config.json` is written with `false`; the setup window asks. |
