---
description: Install the optional GLiNER NER model for redact (one-time, ~580MB)
allowed-tools: Bash
---

Install the optional GLiNER PII-NER model for the `redact` CLI. This is a one-time
step; without it `redact` already runs fine on regex/denylist/gitleaks detection alone.

1. Check `uv` is on `PATH` (`command -v uv`). If missing, tell the user to install it
   (https://docs.astral.sh/uv/) and stop.
2. Run:
   ```
   uv run --with gliner --with onnx --with onnxruntime "${CLAUDE_PLUGIN_ROOT}/scripts/export_model.py"
   ```
3. Report whether it succeeded. On success, remind the user NER is now active
   (drop `--no-ner` if they were passing it, and `redact --hook` will pick up the
   model automatically from the default model dir or `$REDACT_MODEL_DIR`).
