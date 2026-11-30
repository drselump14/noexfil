# redact

Offline PII / secret redaction before text goes to an LLM. Single Rust binary, no network at runtime.

Detectors (overlaps resolved longest-span-first):

| Source | Catches |
|---|---|
| regex + checksums | email, JP/intl phone, 〒 postal, JP address (prefecture…番地), credit card (Luhn), My Number (check digit), IPv4, AWS/GitHub/GitLab/Slack/Anthropic/OpenAI keys, JWT, private keys |
| IPADIC dictionary | 人名 + honorific (田中さん, 鈴木部長) |
| gitleaks (if on PATH) | 150+ secret rules |
| GLiNER NER (optional model) | person name, address, phone, email, account number — Japanese + English (shape-checked to cut false positives) |
| keyword rule | `パスワードは X`, `password: X` |
| `~/.config/redact/deny.txt` | your own terms (`term` or `KIND<TAB>term`) |
| `~/.config/redact/allow.txt` | never redact these |

NER model: [DataSign/gliner-ja-pii-v1](https://huggingface.co/DataSign/gliner-ja-pii-v1) (Apache-2.0), run via ONNX Runtime with a lindera (IPADIC) word splitter, matching the Janome splitter it was trained with. Without the model, everything else still runs.

### Using a different model

`--model-dir DIR` (or `$REDACT_MODEL_DIR`) points at any directory with a
`model.onnx`/`model_quantized.onnx` + `tokenizer.json` — swap in another
GLiNER-architecture model (different weights/training data) without rebuilding.
`--labels` picks which categories it tags, `--threshold` tunes sensitivity.
Only the GLiNER pipeline is supported today; a genuinely different
algorithm/architecture would need a detector-backend interface that doesn't
exist yet.

## Install

Download a binary from [Releases](https://github.com/drselump14/redact/releases) (macOS arm64/x86_64, Linux x86_64, Windows x86_64), unpack, put `redact` on your `PATH`.

Or build from source:

```sh
cargo build --release && cp target/release/redact ~/.local/bin/
```

NER model is optional and not bundled in releases (runs fine without it, see `--no-ner`).
Install it with `/redact:install-model` if you have the Claude Code plugin, or run
directly:

```sh
uv run --with gliner --with onnx --with onnxruntime scripts/export_model.py   # one-time, ~580 MB
```

## Use

```sh
pbpaste | redact | pbcopy          # redact clipboard
redact -v notes.txt                # redact file, findings (masked) on stderr
redact --check file.txt            # exit 1 if anything found
pbpaste | redact --restore         # put originals back into Claude's answer
redact --reset                     # wipe placeholder map
```

Placeholders are stable (`[PERSON_1]` always maps to the same value) and stored in
`~/.local/share/redact/map.json` (mode 0600, contains originals — local only).

## Claude Code hook

Easiest install, as a plugin (macOS/Linux, auto-fetches the binary on first use):

```
/plugin marketplace add drselump14/redact
/plugin install redact
```

Or wire the hook manually (also what's needed on Windows, point `command` at `redact.exe` from a downloaded release):

Blocks prompts containing PII and shows the redacted version (the original text is not echoed back). Then reply:

- `y` (or `yes`/`はい`): send the redacted version. The `y` goes through with the redacted prompt attached as context, so the original never reaches the model.
- `e` (or `edit`): copy the original prompt to the clipboard. Paste it with ⌘V, edit, and send again. `y` still works afterwards.
- anything else: discard it. It also expires after 10 min.

Add `#allow-pii` to send the original as-is. The redacted text is copied to the clipboard when the prompt is blocked.

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "redact --hook", "timeout": 30 }] }
    ]
  }
}
```

Latency: ~1.6 s per prompt with the model (load + inference), ~0.05 s without (`redact --hook --no-ner`).

Limits: hooks can only block, not rewrite. Files Claude reads with tools are not covered. Company/organization names are not detected; use `deny.txt`.
