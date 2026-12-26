# Contributing to HUD

Bug reports, ideas and pull requests are welcome. For a bigger change, open an issue first, so that nobody works on something that will not fit. Everyone here follows the [code of conduct](CODE_OF_CONDUCT.md); security problems go [another way](SECURITY.md).

## Prerequisites

- Stable Rust toolchain (`rustup` with `cargo` and `clippy`)
- Node.js 22.7 or newer (for `ui/tests/`)
- Platform WebView runtime: WebView2 on Windows, WebKit on macOS, WebKitGTK 4.1 on Linux (packages: under Building)

## Building

Build the desktop app and the permission hook:

```sh
cargo build --release -p hud-app -p hud-hook
```

On Linux, first install a C compiler and what belongs to WebKitGTK 4.1:

```sh
sudo apt install build-essential libwebkit2gtk-4.1-dev   # Debian, Ubuntu
sudo dnf install gcc webkit2gtk4.1-devel                 # Fedora
sudo pacman -S base-devel webkit2gtk-4.1                 # Arch
```

Outputs are placed in `target/release/hud-app` and `target/release/hud-hook` (with `.exe` on Windows). To also build the windowless server binary:

```sh
cargo build --release -p hud-headless
```

Local builds have the version `0.0.0` and do not update themselves. To install one, put `hud-app`, `hud-hook` and the folder `ui` next to each other and run `./hud-app --install` there (Windows: `.\hud-app.exe --install`).

## Checks

Run these three checks before opening a pull request:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test ui/tests/*.test.mjs
```

Do not run `cargo fmt --all`. The repository is not rustfmt-clean yet; format only the code you touch.

## Repository Layout

- `crates/hud-core`: everything without a window. Each feature has its own folder in `src/features/` (sessions, usage, media, projects, brain, git, setup, …) and says there which data it offers and which clicks it answers. Around them: config, permission requests, the local HTTP API and its live line, add-ons (`src/addons/`), sync between computers.
- `crates/hud-app`: Tauri v2 desktop application (`hud-app`), with the window layering, the installer and the self-updater for Windows, macOS and Linux.
- `src/platform/` in both: all code that differs between the systems. `crates/hud-core/tests/one_place.rs` fails when another file asks which system it runs on.
- `crates/hud-hook`: standalone `hud-hook` binary that an agent's `PermissionRequest` hook starts. What the HUD knows of each agent is in `crates/hud-core/src/agents/`; see [docs/agents.md](docs/agents.md).
- `crates/hud-headless`: windowless server (`hud-headless`) that runs the local API and serves `ui/`.
- `ui/`: the pages, plain HTML, CSS and ES modules without a build step. `shell.html` holds the window, `index.html` is the widget, `dashboard.html` with `ui/dashboard/` the dashboard, `setup.html` with `ui/setup/` the setup window, and `brain.html` the Brain. The tiles are in `ui/modules/`, other people's libraries in `ui/vendor/`, tests in `ui/tests/`.
- `tools/`: `licenses` writes the licence list of the Rust libraries, `frozen` serves the pages with made-up data for pictures, `get` holds the install scripts, `ways-out` tries every way out of an add-on's frame in a real browser.
- `examples/`: two add-ons and a complete `config.json`.
- `tests/`: golden snapshots (`tests/golden/`) and transcript/tracker fixtures (`tests/fixtures/`).

## Adding a Built-in Module

Built-in frame modules follow the same contract as custom modules (see [docs/modules.md](docs/modules.md)):

1. Create `ui/modules/<id>/module.json` and `ui/modules/<id>/index.html`.
2. Load `/modules/base.css` and `/modules/sdk.js`, and subscribe only to the read-only topics declared in `module.json`.
3. Keep all state mutations on the server side out of the bridge; frame modules are read-only apart from `HUD.store(...)`.
4. Add unit tests under `ui/tests/` for any pure helper logic and verify `node --test ui/tests/*.test.mjs` passes.

## Commit Style

Use short, plain prose commit subjects describing what changed and why. Keep commits focused, and verify all three checks pass on your branch before submitting a pull request.

## Releases

[docs/releasing.md](docs/releasing.md) describes the checks on pull requests and how a version is built, signed and published.
