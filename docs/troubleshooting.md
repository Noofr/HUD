# Troubleshooting

- **Logs**: check `~/.hud-app/hud.log` and `~/.hud-app/ui.log` (or `~/.hud-app-dev/` when running with `--dev`). On macOS with the LaunchAgent installed, stdout and stderr also go to `~/Library/Logs/HUD.log`.
- **No sessions are shown**: look at **Setup…**, **Agents**. The HUD sees only agents that keep their folder at its usual place in your account (`~/.claude`, `~/.codex`, `~/.gemini`), not one inside WSL or with another `CLAUDE_CONFIG_DIR`.
- **Hook not firing or falling back immediately**: verify `~/.hud-app/server.json` exists while the HUD is running, look at **Setup…**, **Agents**, and restart the agent. Codex also asks whether you trust the hook.
- **Window placement or clipping issues**: launch with `--show-region` to inspect the active window region.
