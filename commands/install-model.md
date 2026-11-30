---
description: Install the optional GLiNER NER model for noexfil, ja (default) or en (one-time, ~580MB)
allowed-tools: Bash
argument-hint: "[ja|en]"
---

Install the optional GLiNER PII-NER model for the `noexfil` CLI. This is a one-time
step; without it `noexfil` already runs fine on regex/denylist/gitleaks detection alone.

Language: `$ARGUMENTS` (default `ja` if empty; only `ja` or `en` are valid).

1. Check `uv` is on `PATH` (`command -v uv`). If missing, tell the user to install it
   (https://docs.astral.sh/uv/) and stop.
2. Run, with the chosen language:
   ```
   uv run --with gliner --with onnx --with onnxruntime "${CLAUDE_PLUGIN_ROOT}/scripts/export_model.py" --lang <ja|en>
   ```
3. Report whether it succeeded. The script prints the output dir.
   - `ja` writes to the default model dir `noexfil --hook` already looks at — nothing
     else to do, NER is now active (drop `--no-ner` if the user was passing it).
   - `en` writes to a separate dir (`~/.local/share/noexfil/model-en`) and needs
     `--model-dir ~/.local/share/noexfil/model-en` (or `$NOEXFIL_MODEL_DIR`) passed to
     `noexfil`/the hook to actually use it — tell the user this explicitly, it isn't
     picked up automatically.
