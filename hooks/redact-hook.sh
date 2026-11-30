#!/usr/bin/env bash
# UserPromptSubmit hook entrypoint. Auto-fetches the redact binary into
# ${CLAUDE_PLUGIN_ROOT}/bin on first run if it isn't already on PATH.
# macOS + Linux (x86_64/arm64) only; Windows users install the release zip
# manually and point the hook command in settings.json at redact.exe directly.
set -euo pipefail

BIN_DIR="${CLAUDE_PLUGIN_ROOT}/bin"
BIN="${BIN_DIR}/redact"
REPO="drselump14/redact"

install_binary() {
  mkdir -p "$BIN_DIR"

  local os arch asset url tmp
  case "$(uname -s)" in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    *) echo "redact: unsupported OS $(uname -s), install manually from https://github.com/${REPO}/releases" >&2; exit 1 ;;
  esac
  case "$(uname -m)" in
    arm64|aarch64) arch=arm64 ;;
    x86_64|amd64) arch=x86_64 ;;
    *) echo "redact: unsupported arch $(uname -m), install manually from https://github.com/${REPO}/releases" >&2; exit 1 ;;
  esac
  if [ "$os" = "linux" ] && [ "$arch" = "arm64" ]; then
    echo "redact: no linux arm64 release yet, install manually from https://github.com/${REPO}/releases" >&2
    exit 1
  fi

  asset="redact-${os}-${arch}.tar.gz"
  url="https://github.com/${REPO}/releases/latest/download/${asset}"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  if ! curl -fsSL "$url" -o "$tmp/$asset"; then
    echo "redact: failed to download ${url}" >&2
    exit 1
  fi
  tar -xzf "$tmp/$asset" -C "$tmp"
  mv "$tmp/redact/redact" "$BIN"
  for lib in "$tmp"/redact/*.dylib "$tmp"/redact/*.so*; do
    [ -f "$lib" ] || continue
    cp "$lib" "$BIN_DIR/"
  done
  chmod +x "$BIN"
}

if command -v redact >/dev/null 2>&1; then
  exec redact --hook
fi

if [ ! -x "$BIN" ]; then
  install_binary
fi

exec "$BIN" --hook
