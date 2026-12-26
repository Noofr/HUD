# Dashboard Modules

The HUD's dashboard is composed of columns and modules that you can rearrange, customize, export, and extend with your own HTML/JS modules.

## Edit Mode, Presets, and Export/Import

- **Edit mode**: click the pencil button in the dashboard top bar to open the module drawer. Each available module is shown with a preview; **Add** places it into the column with the most free vertical space.
- **Columns and sizing**: drag anywhere on a module tile in edit mode (into any column, onto an outer edge or column gap to create a new column, or onto the drawer to remove it), resize widths and heights via the gaps, and edit per-module options (text and number options apply on commit/change). Empty columns stay open while editing and are removed when you click **Done**; non-empty columns show **Merge left** or **Merge right** (disabled when neighbours lack room). The top bar (`head`) is always shown.
- **Presets, content preservation, and undo**: switch between the built-in presets (`Default`, `Focus`, `Ops`, `Minimal`) or export and import a layout as a small JSON file. Replacing a layout via a preset, Reset, Import, or column merge preserves existing module `data` and `opts` by module type, and removing a module, merging a column, applying a preset, resetting, or importing offers a one-level **Undo** toast (`Ctrl`/`Cmd+Z` while editing).
- **Storage and sync**: the active layout is stored in `config.json` under `ui.layout` (format version `4`, up to 64 KB serialized) and synced between paired machines unless `ui.layout_sync` is `false`. On first run, an older webview layout in `localStorage["hud-dash-layout-v3"]` is migrated once automatically.
- **Modules a machine does not have**: the tile keeps its place, options and data and reads "Not installed here". It can be moved and removed. The oldest HUDs drop such tiles from the shared layout instead; newer ones keep a dropped tile beside it (`ui.kept_tiles`, never synced) and put it back, or list it under **No room for these** in the edit drawer when 16 modules are already shown. A layout save names the version it was made from (`base`); when another machine changed the layout first, the save is refused (409) and the newer layout is shown.

- **Removed add-ons**: when an add-on is removed on one machine, its tiles stay in the shared layout for the others and are hidden here (`ui.hidden_addons`, never synced). Installing it again brings them back as they were.

Layout v4 shape:

```json
{
  "v": 4,
  "head": 60,
  "cols": [
    {
      "w": 0.28,
      "mods": [
        { "id": "need", "type": "need", "h": 0.3 },
        {
          "id": "clock-2",
          "type": "clock",
          "h": 0.7,
          "opts": { "zones": "Europe/London" },
          "data": {}
        }
      ]
    }
  ]
}
```

- `w` shares sum to `1` across columns; `h` shares sum to `1` per column.
- `id` (unique instance ID) and `type` (module type) must match `[a-z0-9_-]{1,40}`. Native modules are single-instance with `id == type`.

## Installing Add-ons

An add-on is a module that somebody else made. In edit mode, under **Add-ons**, enter one of these and press **Look**:

- a GitHub link: `github.com/someone/hud-weather`, also with `/tree/<branch or tag>/<folder>` or `/releases/tag/<tag>`;
- the full path of a zip file or a folder on this machine.

The HUD copies it, checks it and shows what it can see, which websites it can contact and what it could send there. Nothing of it runs before you press **Install**, and what you install is that copy, also when the original changes in the meantime.

- **Updates**: once a day the HUD asks GitHub whether an add-on from there has a newer version: its newest release, or the main branch where there are no releases. A link to a branch follows that branch; a link to a tag or commit never changes. **Update** installs it at once when it wants nothing new. When it wants to see more or contact another website, you are asked first, and the version you have keeps running until you say yes. Set `modules.check_updates` to `false` in `config.json` to turn the daily look off.
- **Undo** goes back to the version before, with what you had allowed that one. **Remove** can be undone until the next add-on is installed or removed.
- **Folders placed by hand** in `~/.hud-app/modules/` work without installing. The HUD never moves or changes them. Their websites are blocked until you press **Allow websites…**.

Install only what you trust: see [the security model](#security-model-and-known-limits).

## Built-in Modules

New users start with: **Live** (`need`), **Projects** (`resume`), **Brain** (`brain`), **Usage** (`usage`), and **Clock** (`clock`).

### Native Modules

Native modules run in the dashboard page itself (`"kind": "page"` in their `module.json`, at most one of each). Each is a folder in `ui/modules/`, see [Changing the HUD's own modules](#changing-the-huds-own-modules):

- `need`: pending permission requests and interactive questions/plans.
- `resume`: active and recent sessions with local/remote resume controls.
- `brain`: interactive 3D map of the projects in your projects folders and what happens in their files, without those you hid in `resume`.
- `vitals`: host CPU, memory, and temperatures.
- `todo`: project milestones and timeline.
- `music`: optional media player and cover-driven backdrop controls (off by default).

### Built-in Frame Modules

Built-in frame modules live in `ui/modules/<id>/`, are served at `/modules/<id>/`, and use the same sandboxed SDK contract as custom modules (off unless added to the layout):

- `usage`: 5-hour and weekly usage meters (combined or per machine).
- `usage-chart`: token burn over time against your configured budget.
- `agents`: subagents per active session.
- `activity`: recent file edits and commands.
- `git`: branch, dirty status, and ahead/behind counts per project.
- `machines`: paired peer status.
- `clock`: local time plus configured time zones.
- `notes`: sticky note persisted via `HUD.store`.
- `feed`: renders any configured loopback JSON endpoint as a stat or list.

## Changing the HUD's Own Modules

This is for people who work on the HUD itself. Only a folder in the HUD's own `ui/modules/` can be a page module; an add-on always runs in a sandboxed frame, as the next section describes.

`ui/modules/<id>/` holds `module.json` (`"kind": "page"`, `"entry": "module.js"`, and `"style": "module.css"` where there are styles) and a script with one function:

```js
export function mount(el, hud) { return { opts(next) {}, pause(on) {}, unmount() {} }; }   // each of the three may be left out
```

`el` is the empty content box of the tile. Look things up inside `el`, never in the document, and leave nothing behind after `unmount`: timers and listeners outside `el` are the module's own to remove. What it subscribed to with `hud.on` ends by itself. `ui/modules/todo/` is the shortest example.

| `hud` | What it does |
|---|---|
| `tile` | The tile's outer element, for classes that colour the whole tile |
| `opts` | The tile's options, defaults filled in |
| `on(topic, fn)` | Calls `fn(value)` with the last value at once and with every new one; returns a function that ends it. Topics are those of the live line (`state`, `history`, `projects`, `system`, `media`, `media?from=<machine>`) and `settings`, the HUD's own |
| `onLost(fn)` | Calls `fn()` when the HUD stops answering |
| `refresh(topic)` | Asks for a topic now and gives the answer to everyone who listens |
| `act(path, body, signal)`, `blob(path)` | One call to the HUD; `GET` without a body. Rejects when it does not answer; `blob` gives `null` |
| `toast(title, detail)` | A short message at the edge of the page |
| `save(patch)` | Changes the HUD's own settings |
| `log(text)`, `calm`, `paused` | A line in the HUD's log; whether the user asked for less motion; whether nobody can see the page now, as at `pause` |
| `answer(request, body, what)` | Live only: sends the user's answer, once for each request, and gives whether the HUD took it. `what` is `decide`, or `cancel` to hand it back to the terminal |
| `fit(ask)` | Live only: the room it takes, see `ui/dashboard/room.js`; `null` when it leaves |
| `glow` | Music only: `tint(colours)`, `music(playing, colours)`, `coverChanged()`, `from({ cover, drop, known })` |

To add one: make the folder and place it in edit mode. If it needs data the HUD does not have yet, add a feature: a folder in `crates/hud-core/src/features/`, named twice in the `mod.rs` there (its `pub mod` and its line in `all`). The page's own parts (layout, tiles, the live line, start-up) are in `ui/dashboard/`; `main.js` there starts them.

`node tools/frozen/serve.mjs` serves the dashboard with made-up answers and the clock standing still, so two versions can be compared picture by picture.

## Writing an Add-on

While you work on it, an add-on is a folder that you place by hand. Custom modules live in `<modules.dir>/<id>/` (by default `~/.hud-app/modules/<id>/`) and are served at `/modules/custom/<id>/`. A custom module cannot use the same `id` as a built-in module.

A complete working example is in [examples/modules/hello/](../examples/modules/hello/).

### Step 1: Create `module.json`

Create `~/.hud-app/modules/hello/module.json` (see [examples/modules/hello/module.json](../examples/modules/hello/module.json)):

```json
{
  "id": "hello",
  "name": "Hello Sessions",
  "description": "Example module that shows the number of live Claude Code sessions.",
  "version": "1",
  "entry": "index.html",
  "data": ["state"],
  "min_h": 72,
  "multiple": true,
  "options": [
    {
      "key": "label",
      "label": "Label",
      "type": "text",
      "default": "Live sessions"
    }
  ]
}
```

### Step 2: Create `index.html`

Create `~/.hud-app/modules/hello/index.html` (see [examples/modules/hello/index.html](../examples/modules/hello/index.html)).

Load `/modules/base.css` for theme variables and house styles, and `/modules/sdk.js` for the bridge helper (`window.HUD`):

- `HUD.ready(({ id, opts, data, theme, topics }) => ...)`: runs once the host initializes the frame and injects theme CSS variables (`--accent`, `--t1`, `--t2`, `--t3`, `--line`, `--font`, `--mono`).
- `HUD.on(topic, fn)` / `HUD.off(topic)`: subscribe or unsubscribe to a topic declared in `module.json`'s `data` array.
- `HUD.onOpts((opts) => ...)`: called when the user changes module options in edit mode.
- `HUD.store(data)`: persist module-specific JSON (object, max 16 KB).
- `HUD.fetch(url)`: reads a page of a website that `hosts` names and the user approved. See [`HUD.fetch`](#hudfetch).
- `HUD.onError(({ for: what, error }) => ...)`: receive bridge errors (`"refused"`, `"unknown"`, `"too_big"`).
- `HUD.every(ms, fn)`: run `fn` every `ms` milliseconds while the dashboard is awake; stops while paused and runs `fn` once on waking. Returns a stop function.
- `HUD.esc(value)`: HTML-escape helper if building markup strings.

Text boxes work when `/modules/sdk.js` is loaded: the user's click into one brings the keyboard to the HUD, and Escape, Enter in an `<input>` or a click elsewhere gives it back to the program in front. A module that has a use of its own for one of these keys calls `preventDefault()` on it and stays in the box. An element marked `data-keys` that can have the focus (`tabindex="0"`) gets keys in the same way, for a chart with arrow keys for example. `focus()` without a click brings no keyboard.

### Step 3: Enable It in the Dashboard

Reload the dashboard (or reopen edit mode), open the module drawer, and drag **Hello Sessions** into any column. Invalid or unparseable manifests are skipped and logged to `hud.log`.

### Step 4: Share It

Put the folder on GitHub, as a repository of its own or as a folder in one, and give people the link. `module.json` must be at the top of the repository, of the folder the link names, or of the zip file.

- At most 200 files and 5 MB; the whole repository at most 25 MB as a zip file. No links. Files and folders whose name starts with a dot are left out.
- Names must work on Windows and the Mac: no `\ / : * ? " < > |`, no two names that differ only in case.
- Publish releases if you want people to get only finished versions; without any, they get your main branch. Raise `version` each time.
- The `id` is what tiles are saved under, so never change it.

## Manifest Fields (`module.json`)

| Field | Type | Description |
|---|---|---|
| `id` | string | Required. Must match the folder name and `[a-z0-9_-]{1,40}`. Cannot shadow a built-in ID. |
| `name` | string | Display name in the edit-mode drawer and module header. |
| `description` | string | Short summary shown in the drawer. |
| `version` | string | Module version string. |
| `entry` | string | Entry HTML file relative to the module folder (typically `"index.html"`). |
| `data` | string[] | Topics this module is permitted to subscribe to. |
| `hosts` | string[] | Websites it may ask with `HUD.fetch`: at most five exact names, no wildcards. Naming any means that it gets [the short form](#topics-all-read-only) of its topics. |
| `api` | number | The add-on format it was made for, now `1` (the default). A HUD that only knows an older one says that it needs a newer HUD. |
| `min_h` | number | Minimum height in pixels when placed in a column. |
| `multiple` | boolean | Whether multiple instances of this module can be added to a layout. |
| `options` | object[] | Editable options shown in edit mode. |

Each entry in `options` has `key`, `label`, `type`, and `default`. Supported `type` values are:

- `"text"`
- `"number"`
- `"select"` (includes `choices`: string array)
- `"toggle"` (boolean)

`GET /api/modules` (requires `X-HUD-Token`) returns `{ "modules": [ ... ], "topics": [ ... ] }` where each manifest includes `"source": "builtin" | "custom"` and `"url": "/modules/.../index.html"`. For a custom one, `hosts` has only the websites that the user approved, `blocked` the others it names, and `form` is `web` or `module`.

## Bridge Messages and Topics

Every `postMessage` payload carries `hud: 1`; any other message is ignored.

### Module to Host

| Message | Meaning |
|---|---|
| `{ hud: 1, type: "ready" }` | Module loaded; the host replies with `init`. |
| `{ hud: 1, type: "sub", topic }` | Subscribe to `topic`. Refused unless known and listed in the manifest's `data`. |
| `{ hud: 1, type: "unsub", topic }` | Unsubscribe from `topic`. |
| `{ hud: 1, type: "store", data }` | Save the module's own JSON object (16 KB max). |
| `{ hud: 1, type: "fetch", n, url }` | Ask an approved website. `n` is a number of the module's choice. |
| `{ hud: 1, type: "typing", on }` | The user has clicked into a text box or an element marked `data-keys`, or has left it. `sdk.js` sends it. Refused unless the user has just clicked in the module. |

### Host to Module

| Message | Meaning |
|---|---|
| `{ hud: 1, type: "init", id, opts, data, theme, topics }` | Initial options, saved `data`, theme colors (`accent`, `t1`, `t2`, `t3`, `line`, `font`, `mono`), and granted topics. |
| `{ hud: 1, type: "data", topic, value }` | Latest topic value, sent on subscribe and on subsequent polls. |
| `{ hud: 1, type: "opts", opts }` | Updated options after the user edits them. |
| `{ hud: 1, type: "pause", on }` | Dashboard pause state (`true` when folded, covered, or hidden; `false` on wake). |
| `{ hud: 1, type: "fetched", n, value }` | The answer to `fetch`: `{ ok: true, status, json }`, `{ ok: true, status, text }` or `{ ok: false, error }`. |
| `{ hud: 1, type: "error", for, error }` | Error response where `error` is `"refused"`, `"unknown"`, or `"too_big"`, and `for` is the message type or topic. |
| `{ hud: 1, type: "typing", on }` | `false`: the module's text box does not have the keyboard, leave it. `true`: another module took the focus, go back to the box. |

### Topics (All Read-Only)

The host polls a topic only while at least one module is subscribed to it, and pauses polling while the dashboard is folded away.

| Topic | Source | Value Shape |
|---|---|---|
| `state` | `/api/state` (reduced) | `now`, `machine`, `sessions`, `usage`, `usage_by_machine`, `peers`, `budgets`, `permissions: [{ tool, project, machine, created }]` |
| `history` | `/api/history` | `sessions` |
| `system` | `/api/system` | CPU, memory, and temperatures |
| `projects` | `/api/projects` | `projects` |
| `usage_series` | `/api/usage/series` | `{ bucket_secs, points: [{ t, weighted }], budgets }` for the last 7 days |
| `activity` | `/api/activity` | `{ items: [{ ts, kind, path, project, session }] }`, newest first, 60 items max |
| `git` | `/api/git` | `{ projects: [{ name, branch, dirty, ahead, behind, subject, ts }] }` |
| `feed` | `/api/feed?id=<instance>` | `{ ok, status, json }` or `{ ok: false, error }` |

A module that names websites could send there what it sees. So it gets a **short form** of these topics, without prompts, titles, task texts, folders, paths, branches, commit messages or commands, and it cannot have `feed`. The fields that are left are listed as `FOR_WEB` in each feature's folder in `crates/hud-core/src/features/`.

## `HUD.store`

Calling `HUD.store(data)` saves a JSON object (at most 16 KB serialized) into that module instance's `data` field inside `ui.layout`. A module cannot modify its `opts`, its `type`, or any other module's entry.

## `HUD.fetch`

```js
const { status, json } = await HUD.fetch("https://api.open-meteo.com/v1/forecast?latitude=-33.9&longitude=151.2&current=temperature_2m");
```

The HUD asks, not the module, so the website sees no cookies and nothing about the dashboard. It resolves to `{ status, json }`, or `{ status, text }` when the answer is not JSON, and rejects with an `Error` whose message is one of these:

| Message | Meaning |
|---|---|
| `not allowed` | Not `https`, not one of `hosts`, or not approved yet |
| `redirect not allowed` | The website sent the request on to one that `hosts` does not name |
| `too many requests` | Each tile may ask 10 times at once and then once every 5 seconds |
| `paused` | Nobody can see the dashboard. Ask from `HUD.every`, which waits for that |
| `answer too big`, `timed out`, `request failed` | More than 256 KB, longer than 10 seconds, or anything else, such as an address in the home network |

Only `GET` works, and only public addresses: never this machine, the home network or Tailscale.

## The `feed` Module and Loopback-Only Rule

When a module subscribes to `feed`, the dashboard requests `GET /api/feed?id=<instance>` from the HUD server. The server:

1. Reads the URL from that instance's saved `opts.url` (a module can never pass or change the URL at runtime).
2. Accepts only `http://127.0.0.1`, `http://localhost`, or `http://[::1]` on a port that is not one of the HUD's own ports.
3. Follows no redirects, waits at most 3 seconds, and returns at most 256 KB.

## Security Model and Known Limits

Because the local HUD API can approve Claude Code permission requests and launch commands, frame modules are isolated from the dashboard host:

- **Opaque sandboxed origin**: every frame module runs inside `<iframe sandbox="allow-scripts" referrerpolicy="no-referrer">` without `allow-same-origin`. It cannot access the parent window, the API token in the parent URL fragment, cookies, or `localStorage`.
- **Strict CSP**: everything under `/modules/` is served with:
  `Content-Security-Policy: sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' <origin>/modules/; style-src 'unsafe-inline' <origin>/modules/; img-src data: blob: <origin>/modules/; font-src <origin>/modules/; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'`
  (where `<origin>` is `http://127.0.0.1:<local port>`).
- **Closed web view**: page rules do not cover video calls (WebRTC) or connecting early (`preconnect`), through which a frame could still send something. The app closes both in its own web view, on the Mac and on Windows. In an ordinary browser nobody does, so an add-on that was installed gets only the short form of its topics there. `node tools/ways-out/run.mjs <chromium or edge>` tries every way that is known.
- **Websites**: only those that you approved, only through `HUD.fetch`, and with the short form of the data.
- **Read-only bridge**: the bridge exposes no message types to approve/deny/cancel permissions, resume sessions, launch tools, control media, or change HUD settings.
- **Reduced permission data**: `state.permissions` given to modules contains only `tool`, `project`, `machine`, and `created` (no request ID, command text, or card details).
- **Navigation guard**: if a module frame navigates away from its entry file (a second `load` event), the host removes the frame and shows `"Module stopped"`.

**Known limits**:

- An add-on can show and use whatever it was allowed to see, and send the short form of it to the websites you approved. The names of your projects are part of that.
- A folder placed by hand gets the long form also in an ordinary browser, where a hostile one could send it out by a video call or by connecting early. Open the dashboard in a browser only with modules that you trust.
- On Windows an add-on can still open a connection to a program on the same computer, but not ask it anything. Only a relay for video calls (TURN) that runs there would get a few bytes from it.
- Text in a tile is the add-on's own. It can look like a part of the HUD, so never type a password into one.

## Checking the sandbox yourself

`examples/modules/probe` is a module that tries everything a hostile module would: reading the dashboard's address and token, calling the HUD's API, using storage and cookies, fetching outside addresses, calling out by video, asking websites that nobody approved, private addresses and a website that sends it on to another, subscribing to a topic it did not declare and sending a made-up `decide` message. Install the folder like any add-on, add **Probe** in edit mode, and read the list in the HUD's own window: every line should say `blocked` or `refused`, and after a few seconds the tile should say `Module stopped`. A line that says `LEAK` is a security bug: please report it as described in `SECURITY.md`.
