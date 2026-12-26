# Install, start and remove HUD

## What it runs on

- **Windows 10 / 11** (`x86_64`): full support, including desktop window layering and region clipping.
- **macOS on Apple silicon** (`arm64`, macOS 14+): full support, including desktop-level window placement and region clipping.
- **Linux** (`x86_64`, WebKitGTK 4.1, so for example Ubuntu 22.04, Debian 12, or newer): the widget lies on the desktop like on the others, under Wayland through Xwayland. Missing: it does not rest while other windows cover it, shows no temperatures, and does not adapt to the brightness of the wallpaper. **Continue** opens Ghostty, kitty or Alacritty; for another terminal set `launch.custom`. For other processors, [build it from source](../CONTRIBUTING.md#building).

## Install

**Mac** (Apple silicon, macOS 14 or newer) and **Linux** (`x86_64`), in a terminal:

```sh
curl -fsSL https://github.com/Noofr/HUD/releases/latest/download/install.sh | sh
```

On Linux it needs `curl`, `unzip` and WebKitGTK 4.1. If one is missing, it says which package to install, and stops.

**Windows 10 / 11**, in PowerShell:

```powershell
irm https://github.com/Noofr/HUD/releases/latest/download/install.ps1 | iex
```

A window then opens and sets the HUD up with you, one step at a time: which agents to show and whether to answer their requests in the HUD, plan limits, project folders, music, terminal, look, start at login, and pairing with another computer. Nothing is changed before you click, every step can be skipped, and it says what it does. You find the same window later under **Setup…** when you edit the dashboard. Restart sessions that were open.

No administrator rights are needed, except to install such a package on Linux; everything goes into your own folders. The first download is protected by HTTPS only. Later versions install themselves and are checked against the key that is built into the program.

You would rather not run a script? Download the zip for your system from the latest release, unpack it, open a terminal in that folder, and run `./hud-app --install` (Windows: `.\hud-app.exe --install`). On a Mac, first run `xattr -dr com.apple.quarantine .` there, because the programs are not notarized by Apple.

## Where things are

| | Windows | Mac | Linux |
|---|---|---|---|
| The program | `%LOCALAPPDATA%\Programs\HUD` | `~/Library/Application Support/HUD/app` | `~/.local/share/hud-app/app` |
| Start it by hand | Start menu, **HUD** | **HUD** in `~/Applications` | **HUD** among the applications |
| Your settings | `%USERPROFILE%\.hud-app` | `~/.hud-app` | `~/.hud-app` |

## Remove it

Windows: **Settings → Apps → HUD**. Mac:

```sh
"$HOME/Library/Application Support/HUD/app/hud-app" --uninstall
```

Linux:

```sh
~/.local/share/hud-app/app/hud-app --uninstall
```

This takes the hook out of the settings of every agent, then removes the program and everything that starts it. These stay, and you can delete them:

- `.hud-app` in your home folder: your settings and the logs;
- the copies of the agents' settings that were made before the hook went in or out: `~/.claude/settings.json.bak-*`, `~/.codex/hooks.json.bak-*`, `~/.qwen/settings.json.bak-*`;
- on a Mac, what the web view stored: `~/Library/WebKit/hud-app` and `~/Library/Caches/hud-app`;
- if you gave the HUD a GitHub token (`update.token`), the entry `claude-hud` in the Mac's keychain or in Windows' Credential Manager.

## Flags of the program

The installer does not put `hud-app` on your `PATH`: call it by its full path, which stands in the [table above](#where-things-are). Without a flag it runs the HUD. These change how it runs:

- `--setup`: open the setup window, also when the HUD runs already.
- `--dev`: use `~/.hud-app-dev/` and ports `47831` / `47832` instead of `~/.hud-app/` and `47821` / `47822`. Copies the live `config.json` once if the dev config does not exist.
- `--show-region`: diagnostic flag that paints the active window region.
- `--after-update`: used by the updater when it starts the new version.

These do one thing and end; each must be the only one:

- `--install`: install this copy, or replace the installed one with it.
- `--uninstall`: remove the installed copy and its hooks.
- `--start`: start the installed copy.
- `--version`: say which version this copy is.
- `--install-hook`, `--uninstall-hook`: add the permission hook to `~/.claude/settings.json`, or take it out.

Set `HUD_UI=/path/to/ui` if the `ui/` directory is not next to the binary or in the current working tree.
