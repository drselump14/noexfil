#!/usr/bin/env bash
# UserPromptSubmit hook entrypoint. Auto-fetches the noexfil binary into
# ${CLAUDE_PLUGIN_ROOT}/bin on first run if it isn't already on PATH.
# macOS (arm64 only) + Linux (x86_64/arm64) only; Windows isn't supported (see README).
set -euo pipefail

BIN_DIR="${CLAUDE_PLUGIN_ROOT}/bin"
BIN="${BIN_DIR}/noexfil"
REPO="drselump14/noexfil"
GITLEAKS_MSG=""
MODEL_MSG=""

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
  if [ "$os" = "macos" ] && [ "$arch" = "x86_64" ]; then
    echo "noexfil: no macOS x86_64 (Intel) release, build from source instead — see README" >&2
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

  if ! command -v gitleaks >/dev/null 2>&1; then
    GITLEAKS_MSG="noexfil: gitleaks not found on PATH (optional, adds 150+ secret-detection rules). Install: brew install gitleaks (macOS) or https://github.com/gitleaks/gitleaks/releases"
  fi

  local model_dir="${NOEXFIL_MODEL_DIR:-${NOEXFIL_HOME:-$HOME/.local/share/noexfil}/model}"
  if [ ! -f "$model_dir/model.onnx" ] && [ ! -f "$model_dir/model_quantized.onnx" ]; then
    MODEL_MSG="noexfil: no NER model installed (optional, catches names/addresses that regex misses). Run /noexfil:install-model [ja|en] to add one."
  fi
}

if command -v noexfil >/dev/null 2>&1; then
  RUN_BIN="$(command -v noexfil)"
else
  if [ ! -x "$BIN" ]; then
    install_binary
  fi
  RUN_BIN="$BIN"
fi

OUT="$("$RUN_BIN" --hook)"

# On a block, the binary already prints hook JSON on stdout — pass it through
# untouched (first-run notices below only matter when the prompt wasn't
# blocked, since a block already puts a message in front of the user).
if [ -n "$OUT" ]; then
  printf '%s\n' "$OUT"
  exit 0
fi

NOTICE="$GITLEAKS_MSG"
if [ -n "$MODEL_MSG" ]; then
  if [ -n "$NOTICE" ]; then NOTICE="${NOTICE}\n${MODEL_MSG}"; else NOTICE="$MODEL_MSG"; fi
fi

if [ -n "$NOTICE" ]; then
  printf '{"systemMessage":"%s"}\n' "$NOTICE"
fi
