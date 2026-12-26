# Public CI and Release Setup

`ci.yml` and `release.yml` in `.github/workflows/` run on GitHub's own machines. Actions from elsewhere are named by commit, because a tag can be moved to other code; the comment behind each says which version it is.

## Pull Request Checks (`ci.yml`)

`ci.yml` runs on `pull_request`, pushes to `main`, and `workflow_dispatch` across `windows-latest`, `macos-15` (Apple silicon) and `ubuntu-22.04`:

1. `cargo clippy --workspace --all-targets -- -D warnings`
2. `cargo test --workspace`, on the Mac also the one test that uses the real `launchd`, on Linux the one that uses a real session bus
3. `node --test ui/tests/*.test.mjs`

## Tag Releases (`release.yml`)

Pushing a tag of three numbers, for example `v0.2.0`, runs `release.yml`. Tag only a commit whose checks are green: this workflow does not test again. A tag like `v0.3.0-beta` starts nothing, because the updater cannot compare it.

- **`windows` (`windows-latest`)**: builds `hud-app` and `hud-hook` with `HUD_VERSION` set to the tag without the leading `v`, stages `hud-app.exe`, `hud-hook.exe`, and `ui/` (without `ui/tests/`), asks the program for its version, and creates `hud-windows.zip` with files at the zip root.
- **`macos` (`macos-15`)**: builds `hud-app` and `hud-hook` with `HUD_VERSION`, checks that `hud-app` is `arm64` and says its version, stages `hud-app`, `hud-hook`, and `ui/` (without `ui/tests/`), and creates `hud-macos-arm64.zip` with files at the zip root.
- **`linux` (`ubuntu-22.04`)**: builds `hud-app` and `hud-hook` with `HUD_VERSION`, checks that `hud-app` is `x86-64` and says its version without a display, stages `hud-app`, `hud-hook`, and `ui/` (without `ui/tests/`), and creates `hud-linux-x86_64.zip` with files at the zip root.
- **`release` (`ubuntu-latest`)**: installs `zipsign` `0.3.0`, signs the three zips with an empty signing context (`zipsign sign zip -c ""`), verifies them against `crates/hud-app/update-key.pub`, and creates the GitHub release with the zips, `install.sh` and `install.ps1`.

Each zip also carries the licences of the libraries in it: `ui/vendor/LICENSES.txt` for the pages, and `ui/vendor/LICENSES-RUST.txt`, which `cargo run -p licenses -- <target>` writes from the exact versions that were built.

The asset names (`hud-windows.zip`, `hud-macos-arm64.zip`, `hud-linux-x86_64.zip`) must match `ASSET` in `crates/hud-app/src/platform/`, and the empty signing context `crates/hud-app/src/update.rs`, so the in-app self-updater accepts them.

A program for Linux runs on the system that it was built on and on newer ones. `ubuntu-22.04` is the oldest runner with WebKitGTK 4.1. GitHub removes it on 2027-04-17, and lets its jobs fail for some hours on 23 and 30 March and on 6 and 13 April. From then on, `runs-on: ubuntu-latest` with `container: ubuntu:22.04` builds the same program; the job then has to install `sudo`, `curl`, `git`, `build-essential`, `zip`, `unzip` and `file` first.

## Signing Key Secret

`release.yml` expects a repository secret named `ZIPSIGN_PRIVATE_KEY` containing the base64-encoded Ed25519 private key whose matching 32-byte public key is committed at `crates/hud-app/update-key.pub`:

```sh
cargo install zipsign --version 0.3.0 --locked
zipsign gen-key zipsign.key update-key.pub
base64 < zipsign.key
```

Store the base64 output in GitHub Actions secret `ZIPSIGN_PRIVATE_KEY`, commit `crates/hud-app/update-key.pub`, and delete the local `zipsign.key`.

## Unsolved: macOS Code Signing and Notarization

GitHub-hosted `macos-15` builds are unsigned (or ad-hoc) and are not notarized by Apple.

- An Apple Developer ID certificate, team credentials, and `notarytool` workflow setup are required for signed and notarized releases.
- Without Developer ID signing and notarization, users downloading `hud-macos-arm64.zip` must remove the Gatekeeper quarantine attribute (`xattr -dr com.apple.quarantine ...`), and macOS Automation permissions (such as controlling Spotify or Music) may prompt again after updates because the code signature changes.
