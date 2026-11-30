---
description: View or edit noexfil's allow.txt/deny.txt (terms to always skip/always redact)
allowed-tools: Read, Write, Edit, Bash
argument-hint: "[allow|deny] [term or KIND<TAB>term to add]"
---

Edit noexfil's per-user term lists. Config dir: `$NOEXFIL_CONFIG` if set, else
`~/.config/noexfil`.

Files:
- `allow.txt` — terms noexfil will never redact.
- `deny.txt` — terms noexfil always redacts, one per line as `term` (tagged
  `NAME` by default) or `KIND<TAB>term` (e.g. `ORG<TAB>Acme Corp`).

Both files: blank lines and lines starting with `#` are ignored.

Arguments: `$ARGUMENTS` — first word is `allow` or `deny` (if missing, ask the
user which one they mean before doing anything else). Anything after that is
a term to add, verbatim or as `KIND<TAB>term`.

1. Resolve the config dir (`$NOEXFIL_CONFIG` or `~/.config/noexfil`) and the
   target file path; `mkdir -p` the dir if it doesn't exist.
2. If the file doesn't exist yet, treat it as empty rather than erroring.
3. Read it and show the user the current contents.
4. If a term was given in `$ARGUMENTS`, append it as a new line — skip if an
   identical line is already present — and write the file back.
5. If no term was given, ask the user what to add or remove, then edit the
   file to match.
6. Confirm the final file contents back to the user.
