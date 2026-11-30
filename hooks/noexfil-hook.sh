#!/usr/bin/env bash
# UserPromptSubmit hook entrypoint. Auto-fetches the noexfil binary into
# ${CLAUDE_PLUGIN_ROOT}/bin on first run if it isn't already on PATH.
# macOS + Linux (x86_64/arm64) only; Windows users install the release zip
# manually and point the hook command in settings.json at noexfil.exe directly.
set -euo pipefail

BIN_DIR="${CLAUDE_PLUGIN_ROOT}/bin"
BIN="${BIN_DIR}/noexfil"
REPO="drselump14/noexfil"

install_binary() {
  mkdir -p "$BIN_DIR"

  local os arch asset url tmp
  case "$(uname -s)" in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    *) echo "noexfil: unsupported OS $(uname -s), install manually from https://github.com/${REPO}/releases" >&2; exit 1 ;;
  esac
  case "$(uname -m)" in
    arm64|aarch64) arch=arm64 ;;
    x86_64|amd64) arch=x86_64 ;;
    *) echo "noexfil: unsupported arch $(uname -m), install manually from https://github.com/${REPO}/releases" >&2; exit 1 ;;
  esac
  if [ "$os" = "linux" ] && [ "$arch" = "arm64" ]; then
    echo "noexfil: no linux arm64 release yet, install manually from https://github.com/${REPO}/releases" >&2
    exit 1
  fi

  asset="noexfil-${os}-${arch}.tar.gz"
  url="https://github.com/${REPO}/releases/latest/download/${asset}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  if ! curl -fsSL "$url" -o "$tmp/$asset"; then
    echo "noexfil: failed to download ${url}" >&2
    exit 1
  fi
  tar -xzf "$tmp/$asset" -C "$tmp"
  mv "$tmp/noexfil/noexfil" "$BIN"
  for lib in "$tmp"/noexfil/*.dylib "$tmp"/noexfil/*.so*; do
    [ -f "$lib" ] || continue
    cp "$lib" "$BIN_DIR/"
  done
  chmod +x "$BIN"
}

if command -v noexfil >/dev/null 2>&1; then
  exec noexfil --hook
fi

if [ ! -x "$BIN" ]; then
  install_binary
fi

exec "$BIN" --hook
