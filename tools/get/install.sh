#!/bin/sh
# Installs HUD on this Mac or Linux computer, or replaces the installed one with the newest version:
#
#   curl -fsSL https://github.com/__REPO__/releases/latest/download/install.sh | sh
#
# It downloads the newest release into a new folder, runs the installer in it, and removes that folder again. The program
# then keeps itself up to date. To remove it: hud-app --uninstall (see the README).
#
# HUD_FROM names another place to download from.
set -eu

fail() {
  echo "HUD: $1" >&2
  exit 1
}

mac() {
  [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] || fail "it needs a Mac with Apple silicon."
  [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 14 ] || fail "it needs macOS 14 or newer."
}

linux() {
  [ "$(uname -m)" = x86_64 ] || fail "releases are for x86_64 processors. For others, build it: https://github.com/__REPO__#build-from-source"
  for tool in curl unzip; do
    command -v "$tool" >/dev/null || fail "it needs $tool. Install the package of that name, then try again."
  done
}

# Whether this Linux has what the program at $1 needs, as its own loader sees it. Nothing is installed here.
libraries() {
  missing="$(ldd "$1" 2>&1 | grep 'not found' || true)"
  case "$missing" in
    '') return ;;
    *GLIBC_* | *symbol*) ;;
    *libwebkit2gtk-4.1*) fail "it needs WebKitGTK 4.1. Install it, then try again:
  Debian, Ubuntu:  sudo apt install libwebkit2gtk-4.1-0
  Fedora:          sudo dnf install webkit2gtk4.1
  Arch:            sudo pacman -S webkit2gtk-4.1" ;;
  esac
  fail "this Linux is too old for it, or lacks something:
$(echo "$missing" | head -n 5)"
}

# All in one function, so that a download that breaks off in the middle runs nothing.
main() {
  [ "$(id -u)" != 0 ] || fail "run it as yourself, without sudo. It goes into your own folders."
  case "$(uname -s)" in
    Darwin) mac; zip=hud-macos-arm64.zip ;;
    Linux) linux; zip=hud-linux-x86_64.zip ;;
    *) fail "this installs on a Mac or on Linux. For Windows see https://github.com/__REPO__#install" ;;
  esac
  from="${HUD_FROM:-https://github.com/__REPO__/releases/latest/download}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' INT TERM
  echo "Downloading HUD..."
  curl -fsSL -o "$tmp/hud.zip" "$from/$zip" || fail "the download failed."
  unzip -q "$tmp/hud.zip" -d "$tmp/app" || fail "the download is damaged."
  chmod 755 "$tmp/app/hud-app" "$tmp/app/hud-hook"
  [ "$(uname -s)" = Darwin ] || libraries "$tmp/app/hud-app"
  "$tmp/app/hud-app" --install
}

main
