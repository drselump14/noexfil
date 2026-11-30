# noexfil

Offline PII / secret redaction before text goes to an LLM. Single Rust binary, no network at runtime.

Detectors (overlaps resolved longest-span-first):

| Source | Catches |
|---|---|
| regex + checksums | email, JP/intl phone, 〒 postal, JP address (prefecture…番地), credit card (Luhn), My Number (check digit), IPv4, AWS/GitHub/GitLab/Slack/Anthropic/OpenAI keys, JWT, private keys |
| IPADIC dictionary | 人名 + honorific (田中さん, 鈴木部長) |
| gitleaks (if on PATH) | 150+ secret rules |
| GLiNER NER (optional model) | person name, address, phone, email, account number — Japanese + English (shape-checked to cut false positives) |
| keyword rule | `パスワードは X`, `password: X` |
| `~/.config/noexfil/deny.txt` | your own terms (`term` or `KIND<TAB>term`) |
| `~/.config/noexfil/allow.txt` | never redact these |

Edit either list from inside Claude Code with `/noexfil:edit-list allow|deny [term]` (plugin only).

NER model, ja (default): [DataSign/gliner-ja-pii-v1](https://huggingface.co/DataSign/gliner-ja-pii-v1) (Apache-2.0), run via ONNX Runtime with a lindera (IPADIC) word splitter, matching the Janome splitter it was trained with. Without the model, everything else still runs.

### Why GLiNER

Regex/checksums/gitleaks catch structured secrets fine, but names and
addresses aren't structured — that needs NER. GLiNER (Generalist and
Lightweight NER) fits this tool specifically because:

- **Offline**: the whole point is catching PII *before* it reaches an LLM;
  a cloud NER API would defeat that. GLiNER is small enough to run locally
  as an ONNX model, no server round-trip.
- **Lightweight**: a small transformer, not a full LLM — fast enough
  (~1.6s/prompt) to sit in a blocking `UserPromptSubmit` hook.
- **Zero-shot labels**: unlike classic NER (spaCy, Presidio's default),
  which bakes a fixed label set in at training time, GLiNER takes label
  names as input and matches spans to them live — that's what makes
  `--labels` a runtime flag instead of a retraining job.
- **Japanese coverage**: plain regex can't isolate 人名 inside unsegmented
  Japanese sentences, and English-centric NER stacks (spaCy, Presidio) are
  weak here. A GLiNER model fine-tuned specifically for Japanese PII closes
  that gap.

### Using a different model

`--model-dir DIR` (or `$NOEXFIL_MODEL_DIR`) points at any directory with a
`model.onnx`/`model_quantized.onnx` + `tokenizer.json` — swap in another
GLiNER-architecture model (different weights/training data) without rebuilding.
`--labels` picks which categories it tags, `--threshold` tunes sensitivity.
Only the GLiNER pipeline is supported today; a genuinely different
algorithm/architecture would need a detector-backend interface that doesn't
exist yet.

`scripts/export_model.py --lang ja|en` installs either model:
- `ja` (default) — [DataSign/gliner-ja-pii-v1](https://huggingface.co/DataSign/gliner-ja-pii-v1), writes to the default model dir, picked up automatically.
- `en` — [urchade/gliner_multi_pii-v1](https://huggingface.co/urchade/gliner_multi_pii-v1) (Apache-2.0, multilingual incl. English), writes to `~/.local/share/noexfil/model-en` — pass `--model-dir` (or `$NOEXFIL_MODEL_DIR`) to use it, not picked up by default. Quantization accuracy is verified for `ja` only; untested for `en`.

## Install

Download a binary from [Releases](https://github.com/drselump14/noexfil/releases) (macOS arm64/x86_64, Linux x86_64), unpack, put `noexfil` on your `PATH`. Windows isn't supported yet (onnxruntime/tokenizer CRT linkage conflict on MSVC); building from source works if you drop the NER path.

Or build from source:

```sh
cargo build --release && cp target/release/noexfil ~/.local/bin/
```

NER model is optional and not bundled in releases (runs fine without it, see `--no-ner`).
Install it with `/noexfil:install-model [ja|en]` if you have the Claude Code plugin, or run
directly:

```sh
uv run --with gliner --with onnx --with onnxruntime scripts/export_model.py   # one-time, ~580 MB
```

## Use

```sh
pbpaste | noexfil | pbcopy          # redact clipboard
noexfil -v notes.txt                # redact file, findings (masked) on stderr
noexfil --check file.txt            # exit 1 if anything found
pbpaste | noexfil --restore         # put originals back into Claude's answer
noexfil --reset                     # wipe placeholder map
```

Placeholders are stable (`[PERSON_1]` always maps to the same value) and stored in
`~/.local/share/noexfil/map.json` (mode 0600, contains originals — local only).

## Claude Code hook

Easiest install, as a plugin (macOS/Linux, auto-fetches the binary on first use):

```
/plugin marketplace add drselump14/noexfil
/plugin install noexfil
```

### Example

You paste a support ticket into Claude Code:

> customer 田中太郎さん (〒100-0001) phone 090-1234-5678 can't log in. Their key is AKIAIOSFODNN7EXAMPLE.

noexfil blocks it before Claude ever sees it, shows:

```
noexfil: PII detected (PERSON×1, PHONE×1, POSTAL×1, SECRET×1). Prompt blocked.

customer [PERSON_1]さん ([POSTAL_1]) phone [PHONE_1] can't log in. Their key is [SECRET_1].

→ y: send redacted · e: copy original to clipboard to edit · #allow-pii: send original as-is · expires in 10 min
```

Reply `y` — Claude gets the redacted version with placeholders attached as context and can debug the login issue normally; the real name, postal code, phone number, and AWS key never left your machine. `noexfil --restore` can swap placeholders back to originals later (e.g. pasting Claude's final answer back into the actual ticket).

Or wire the hook manually:

Blocks prompts containing PII and shows the redacted version (the original text is not echoed back). Then reply:

- `y` (or `yes`/`はい`): send the redacted version. The `y` goes through with the redacted prompt attached as context, so the original never reaches the model.
- `e` (or `edit`): copy the original prompt to the clipboard. Paste it with ⌘V, edit, and send again. `y` still works afterwards.
- anything else: discard it. It also expires after 10 min.

Add `#allow-pii` to send the original as-is. The redacted text is copied to the clipboard when the prompt is blocked.

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "noexfil --hook", "timeout": 30 }] }
    ]
  }
}
```

Latency: ~1.6 s per prompt with the model (load + inference), ~0.05 s without (`noexfil --hook --no-ner`).

Limits: hooks can only block, not rewrite. Files Claude reads with tools are not covered. Company/organization names are not detected; use `deny.txt`.
