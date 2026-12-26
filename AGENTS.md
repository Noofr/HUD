# For coding agents

HUD is a desktop widget and dashboard for coding agents: a Rust core and Tauri app with plain HTML, CSS and JavaScript pages. [CONTRIBUTING.md](CONTRIBUTING.md) has the layout of the repository, how to build, and the commit style.

Before you call a change finished, these must pass:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test ui/tests/*.test.mjs
```

- Don't run `cargo fmt --all`. Format only the lines you touch.
- Don't weaken a lint or a test to make it pass.
- No `unwrap` or `expect` outside tests. Every `unsafe` block says in a `// SAFETY:` comment why it holds.
- Code that differs between Windows, macOS and Linux belongs in `src/platform/`. A test fails when it is elsewhere.
- Nothing may approve a request without the user's click, and the permission hook must fail silently so that the agent asks by itself. [SECURITY.md](SECURITY.md) lists the other boundaries.
- Try things out with `--dev`. Without it you use the settings and ports of the installed HUD.
- The pages have no build step and load nothing from the internet. Libraries lie in `ui/vendor/`, fetched by `tools/fetch_vendor.py`.
