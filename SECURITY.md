# Security Policy

## Reporting a Vulnerability

Please report security issues using GitHub private vulnerability reporting on this repository:

1. Open the repository on GitHub.
2. Go to the **Security** tab and select **Report a vulnerability**.
3. Include reproduction steps, the platform (Windows, macOS, or Linux), and the impact.

Do not open a public issue for unpatched security vulnerabilities.

## Threat Model

HUD runs locally on your machine and reads the session transcripts of your coding agents (`~/.claude/projects/`, `~/.codex/sessions/`, `~/.gemini/antigravity-cli/brain/`). Its security boundaries are:

- **Local HTTP API**: The core server binds only to loopback (`127.0.0.1`, default port `47821`, dev port `47831`). Requests require a per-launch random token (`X-HUD-Token`) written to `~/.hud-app/server.json`. The desktop window restricts WebView navigation to that local origin and `about:blank`.
- **Permission hook**: `hud-hook` never auto-approves requests. If the HUD is not running, returns an error, or times out (after 110 s), the hook exits `0` without printing a decision so the agent asks in its own window. The HUD answers only an event that says that the agent is about to ask, and only the agent whose hook called.
- **Described agents**: a file in `~/.hud-app/agents/` can add an agent. Every field is checked, and a file with anything unexpected is left out. **Continue** starts the program that such a file names, with a session id of letters, digits, `-` and `_` only. A paired computer can say which agent a session belongs to, never which command to run.
- **Sandboxed dashboard modules**: Custom and built-in frame modules run in `<iframe sandbox="allow-scripts" referrerpolicy="no-referrer">` without `allow-same-origin` (opaque origin), under a `Content-Security-Policy` that sets `connect-src 'none'`. Data arrives only through a read-only `postMessage` bridge limited to topics declared in `module.json`, with permission payloads reduced to count, tool name, project, machine, and age (no request ID, command text, or card). The `feed` topic only fetches loopback HTTP URLs configured in the module's saved options on non-HUD ports, without redirects, within a 3 s timeout and 256 KB cap. If a module frame navigates away from its entry file, the host unloads it. The app also closes what page rules do not cover, video calls (WebRTC) and early connections, in its web view; an ordinary browser does not, see the known limits in [docs/modules.md](docs/modules.md#security-model-and-known-limits).
- **Add-ons**: Nothing of an add-on runs before the user presses **Install**, and the copy that was checked and shown is the one installed. Archives are unpacked with limits (200 files, 5 MB) and without links or names that lead elsewhere. An add-on may read only the websites the user approved, through the HUD: `https`, `GET`, public addresses, checked again at every connection and redirect. One that names websites gets topics without prompts, titles, task texts, paths or commands. An update that wants more asks first. Install only add-ons you trust.
- **Peer sync**: When enabled, the peer server (`47822`, dev `47832`) binds to the machine's Tailscale IP by default (or `sync.listen`), accepts connections only from loopback, Tailscale (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`), and configured `sync.allowed_cidrs`, and checks the shared pairing key (`X-HUD-Peer`) in constant time.
- **Updates**: Release archives are verified with `zipsign` against the Ed25519 public key embedded in `crates/hud-app/update-key.pub` before replacing local binaries.
