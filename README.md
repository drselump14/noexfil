# noexfil

Offline PII / secret redaction before text goes to an LLM. Single Rust binary, no network at runtime.

## Example

You paste a support ticket into Claude Code:

> customer 田中太郎さん (〒100-0001) phone 090-1234-5678 can't log in. Their key is AKIAIOSFODNN7EXAMPLE.

noexfil blocks it before Claude ever sees it, shows:

```
noexfil: PII detected (PERSON×1, PHONE×1, POSTAL×1, SECRET×1). Prompt blocked.

customer [PERSON_1]さん ([POSTAL_1]) phone [PHONE_1] can't log in. Their key is [SECRET_1].

→ y: send redacted · #allow-pii: send original as-is · expires in 10 min
```

Reply `y` — Claude gets the redacted version with placeholders attached as context and can debug the login issue normally; the real name, postal code, phone number, and AWS key never left your machine. `noexfil --restore` can swap placeholders back to originals later (e.g. pasting Claude's final answer back into the actual ticket).

Also useful if your org already has its own DLP/PII filter in front of Claude: a raw prompt like the one above might get flat-out rejected or flagged by that filter, costing you a round trip. Redacting locally first removes real PII values before anything leaves your machine, which clears a **value-based** org filter (one that scans for actual PII shapes). It won't help against a **keyword/topic-based** filter — one that flags messages merely discussing phone numbers, addresses, etc. by their surrounding words, regardless of whether the actual value is still there. Which kind your org runs is worth checking before relying on this.

## Install

### Plugin (Claude Code)

Auto-fetches the binary on first use (macOS arm64, Linux x86_64/arm64). On that
first run it also checks for two other optional things and prints a one-time
reminder if either is missing — neither is required, everything still works
without them:

- [gitleaks](https://github.com/gitleaks/gitleaks) on `PATH` (150+ extra secret-detection rules) — `brew install gitleaks`.
- the NER model (catches names/addresses that regex misses) — `/noexfil:install-model [ja|en]`.

```
/plugin marketplace add drselump14/noexfil
/plugin install noexfil@drselump14
```

Edit `allow.txt`/`deny.txt` from inside Claude Code with `/noexfil:edit-list allow|deny [term]` (plugin only).

### Binary

Download a binary from [Releases](https://github.com/drselump14/noexfil/releases) (macOS arm64 only — no Intel/x86_64 Mac build, see Limits below — and Linux x86_64), unpack, put `noexfil` on your `PATH`. Windows isn't supported yet (onnxruntime/tokenizer CRT linkage conflict on MSVC); building from source works if you drop the NER path.

Also optional: [gitleaks](https://github.com/gitleaks/gitleaks) on your `PATH` adds 150+ secret-detection rules on top of the built-in regex rules (`brew install gitleaks` on macOS). Not required — everything else still runs without it.

### From source

```sh
cargo build --release && cp target/release/noexfil ~/.local/bin/
```

### NER model

Optional, not bundled in releases (runs fine without it, see `--no-ner`).
Install it with `/noexfil:install-model [ja|en]` if you have the Claude Code plugin, or run
`scripts/export_model.py --lang ja|en` directly:

```sh
uv run --with gliner --with onnx --with onnxruntime scripts/export_model.py --lang ja   # one-time, ~580 MB
```

- `ja` (default) — [DataSign/gliner-ja-pii-v1](https://huggingface.co/DataSign/gliner-ja-pii-v1), writes to the default model dir, picked up automatically.
- `en` — [urchade/gliner_multi_pii-v1](https://huggingface.co/urchade/gliner_multi_pii-v1) (Apache-2.0, multilingual incl. English), writes to `~/.local/share/noexfil/model-en` — pass `--model-dir` (or `$NOEXFIL_MODEL_DIR`) to use it, not picked up by default. Quantization accuracy is verified for `ja` only; untested for `en`.

## CLI usage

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

### Recommended setup

1. Install the plugin (`/plugin install noexfil@drselump14`) so it runs on every prompt automatically, instead of wiring the hook by hand.
2. Install the NER model for your language (`/noexfil:install-model ja` or `en`) — regex/gitleaks alone miss unstructured PII like names and addresses; see Why GLiNER below.
3. **Keep your org's own DLP/PII policy turned on too.** noexfil is a local first pass, not a replacement — see Not a guarantee below for why.
4. Add anything org-specific — company name, internal codenames, project names — to `deny.txt` via `/noexfil:edit-list deny`. These aren't detected automatically (see Limits below).

### How blocking works

Blocks prompts containing PII and shows the redacted version. Claude Code's own
UI puts your original text back in the input box after any blocked prompt
(this is Claude Code's behavior, not something the hook controls) — edit it
there directly if you want to change it before resending. Then reply:

- `y` (or `yes`/`はい`): send the redacted version. The `y` goes through with the redacted prompt attached as context, so the original never reaches the model.
- anything else: discard it.

Add `#allow-pii` to send the original as-is. The redacted text is copied to the clipboard when the prompt is blocked.

A blocked prompt also expires after 10 minutes if left unanswered — this
stops a later, unrelated message that happens to start with `y` from
accidentally confirming a stale block. Only the redacted text is kept in the
pending entry on disk; the original isn't stored anywhere by noexfil.

### Manual setup

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "noexfil --hook", "timeout": 30 }] }
    ]
  }
}
```

### Limits

Latency: ~1.6 s per prompt with the model (load + inference), ~0.05 s without (`noexfil --hook --no-ner`).

**Not a guarantee.** Detection is regex/NER/gitleaks pattern-matching — it will miss things (unusual name formats, PII with no fixed shape, anything not matching a rule or label). Don't treat a clean pass as proof a prompt has no PII. If your organization has its own DLP/PII policy or filter, keep that in place too — this tool is a local first pass to catch obvious cases early and reduce round trips, not a replacement for org-level controls. It also won't satisfy a keyword/topic-based org filter (see Example above) even when it correctly redacts everything — only a value-based one.

Beyond detection accuracy, the hook mechanism itself has limits: hooks can only block, not rewrite. Files Claude reads with tools are not covered. Company/organization names are not detected; use `deny.txt`.

No prebuilt binary for Intel Macs (x86_64-apple-darwin) — dropped from the release matrix since it wasn't being used; build from source there instead (see From source above).

## Detectors

Overlaps resolved longest-span-first:

| Source | Catches |
|---|---|
| regex + checksums | email, JP/intl phone, 〒 postal, JP address (prefecture…番地), credit card (Luhn), My Number (check digit), IPv4, AWS/GitHub/GitLab/Slack/Anthropic/OpenAI keys, JWT, private keys |
| IPADIC dictionary | 人名 + honorific (田中さん, 鈴木部長) |
| gitleaks (if on PATH) | 150+ secret rules |
| GLiNER NER (optional model) | person name, address, phone, email, account number — Japanese + English (shape-checked to cut false positives) |
| keyword rule | `パスワードは X`, `password: X` |
| `~/.config/noexfil/deny.txt` | your own terms (`term` or `KIND<TAB>term`) |
| `~/.config/noexfil/allow.txt` | never redact these |

## Model

NER model, ja (default): [DataSign/gliner-ja-pii-v1](https://huggingface.co/DataSign/gliner-ja-pii-v1) (Apache-2.0), run via ONNX Runtime with a lindera (IPADIC) word splitter, matching the Janome splitter it was trained with. Without the model, everything else still runs.

An English/multilingual option is also available: [urchade/gliner_multi_pii-v1](https://huggingface.co/urchade/gliner_multi_pii-v1) (Apache-2.0, covers English plus French/German/Spanish/Portuguese/Italian) — see Using a different model below for how to install and use it.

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

To actually install a model (`ja` or `en`), see Install above.
