//! noexfil — offline PII / secret redaction before sending text to an LLM.
//!
//! Detectors: regex + checksums, denylist, gitleaks (if installed), GLiNER NER (Japanese PII model).
//! Placeholders are reversible: the mapping lives in a local store (`--restore` puts originals back).

mod ner;
mod rules;
mod store;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};

use clap::Parser;

#[derive(Debug, Clone)]
pub struct Finding {
    pub start: usize,
    pub end: usize,
    pub kind: String,
    pub source: &'static str,
    pub score: f32,
}

// "secret" omitted: the model flags ordinary identifiers (feature-flag names, slash commands).
// Secrets are covered by regex + gitleaks + the keyword-password rule instead.
const DEFAULT_LABELS: &str = "person name,address,phone number,email address,account number";

#[derive(Parser)]
#[command(version, about = "Offline PII/secret redaction (regex + gitleaks + GLiNER). Reads FILE or stdin.")]
struct Cli {
    /// Input file (default: stdin)
    file: Option<PathBuf>,
    /// Only report findings (stderr); exit 1 if any found
    #[arg(long)]
    check: bool,
    /// Replace placeholders with originals from the store
    #[arg(long)]
    restore: bool,
    /// Claude Code UserPromptSubmit hook mode (JSON on stdin)
    #[arg(long)]
    hook: bool,
    /// Wipe the placeholder store
    #[arg(long)]
    reset: bool,
    /// Print findings table to stderr while redacting
    #[arg(short, long)]
    verbose: bool,
    /// Disable GLiNER model (regex/denylist/gitleaks only)
    #[arg(long)]
    no_ner: bool,
    /// Disable gitleaks
    #[arg(long)]
    no_gitleaks: bool,
    /// NER probability threshold
    #[arg(long, default_value_t = 0.5)]
    threshold: f32,
    /// Comma-separated GLiNER labels (also available: date, url)
    #[arg(long, default_value = DEFAULT_LABELS)]
    labels: String,
    /// Model dir with model(_quantized).onnx + tokenizer.json [env: NOEXFIL_MODEL_DIR]
    #[arg(long)]
    model_dir: Option<PathBuf>,
}

fn data_dir() -> PathBuf {
    std::env::var_os("NOEXFIL_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share/noexfil"))
}

fn config_dir() -> PathBuf {
    std::env::var_os("NOEXFIL_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config/noexfil"))
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// `term` or `KIND<TAB>term` per line; `#` comments.
fn load_list(name: &str) -> Vec<(String, String)> {
    let Ok(s) = std::fs::read_to_string(config_dir().join(name)) else { return Vec::new() };
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.split_once('\t') {
            Some((k, t)) => (k.trim().to_uppercase(), t.trim().to_string()),
            None => ("NAME".to_string(), l.to_string()),
        })
        .collect()
}

struct Detector {
    morph: Option<ner::JaSplitter>,
    ner: Option<ner::Ner>,
    gitleaks: bool,
    deny: Vec<(String, String)>,
    allow: Vec<String>,
}

impl Detector {
    fn new(cli: &Cli) -> Self {
        let morph = ner::JaSplitter::new().map_err(|e| eprintln!("noexfil: dictionary load failed: {e}")).ok();
        let ner = if cli.no_ner || morph.is_none() {
            None
        } else {
            let dir = cli
                .model_dir
                .clone()
                .or_else(|| std::env::var_os("NOEXFIL_MODEL_DIR").map(PathBuf::from))
                .unwrap_or_else(|| data_dir().join("model"));
            let labels = cli.labels.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            match ner::Ner::load(&dir, morph.clone().unwrap(), cli.threshold, labels) {
                Ok(n) => Some(n),
                Err(e) => {
                    eprintln!("noexfil: NER disabled ({e}); regex/denylist/gitleaks only");
                    None
                }
            }
        };
        Self {
            morph,
            ner,
            gitleaks: !cli.no_gitleaks,
            deny: load_list("deny.txt"),
            allow: load_list("allow.txt").into_iter().map(|(_, t)| t.to_lowercase()).collect(),
        }
    }

    fn detect(&self, text: &str) -> anyhow::Result<Vec<Finding>> {
        let mut all = rules::regex_findings(text);
        all.extend(rules::deny_findings(text, &self.deny));
        if let Some(m) = &self.morph {
            all.extend(m.honorific_persons(text));
        }
        if self.gitleaks {
            all.extend(rules::gitleaks_findings(text));
        }
        if let Some(n) = &self.ner {
            all.extend(n.detect(text)?);
        }
        // never re-redact our own placeholders
        let ph: Vec<(usize, usize)> = store::PLACEHOLDER.find_iter(text).map(|m| (m.start(), m.end())).collect();
        all.retain(|f| {
            let s = text[f.start..f.end].trim();
            // pure punctuation ("??", "...") is never PII; model fires on `label: ??` forms
            s.chars().any(char::is_alphanumeric)
                && !self.allow.contains(&s.to_lowercase())
                && !ph.iter().any(|&(a, b)| f.start < b && a < f.end)
        });
        Ok(resolve(all))
    }
}

/// Drop overlaps: longest span wins, then deterministic sources over NER.
fn resolve(mut v: Vec<Finding>) -> Vec<Finding> {
    let rank = |s: &str| match s { "deny" => 0, "regex" => 1, "gitleaks" => 2, "dict" => 3, _ => 4 };
    v.sort_by(|a, b| {
        (b.end - b.start).cmp(&(a.end - a.start)).then(rank(a.source).cmp(&rank(b.source))).then(a.start.cmp(&b.start))
    });
    let mut kept: Vec<Finding> = Vec::new();
    for f in v {
        if !kept.iter().any(|k| f.start < k.end && k.start < f.end) {
            kept.push(f);
        }
    }
    kept.sort_by_key(|f| f.start);
    kept
}

fn apply(text: &str, found: &[Finding], st: &mut store::Store) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for f in found {
        out.push_str(&text[last..f.start]);
        out.push_str(&st.placeholder(&f.kind, &text[f.start..f.end]));
        last = f.end;
    }
    out.push_str(&text[last..]);
    out
}

fn mask(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    match c.len() {
        0..=2 => "*".repeat(c.len()),
        n => format!("{}{}{}", c[0], "*".repeat(n - 2), c[n - 1]),
    }
}

fn report(text: &str, found: &[Finding]) {
    for f in found {
        let v = text[f.start..f.end].replace('\n', " ");
        eprintln!("{:<9} {:<8} {:>4.2}  {}", f.kind, f.source, f.score, mask(&v));
    }
}

fn summary(found: &[Finding]) -> String {
    let mut c: BTreeMap<&str, usize> = BTreeMap::new();
    for f in found {
        *c.entry(&f.kind).or_default() += 1;
    }
    c.iter().map(|(k, n)| format!("{k}×{n}")).collect::<Vec<_>>().join(", ")
}

fn read_input(cli: &Cli) -> anyhow::Result<String> {
    Ok(match &cli.file {
        Some(p) => std::fs::read_to_string(p)?,
        None => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            s
        }
    })
}

fn pbcopy(s: &str) -> bool {
    let Ok(mut c) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() else { return false };
    let ok = c.stdin.take().map(|mut i| i.write_all(s.as_bytes()).is_ok()).unwrap_or(false);
    ok && c.wait().map(|s| s.success()).unwrap_or(false)
}

/// Bypass marker for the hook: prompt sent as-is when it contains this.
const BYPASS: &str = "#allow-pii";

/// Pending redacted prompt awaiting a `y` confirmation (per session, short-lived).
const PENDING_TTL_SECS: u64 = 600;

fn pending_path() -> PathBuf {
    data_dir().join("pending.json")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Pending {
    redacted: String,
    original: String,
}

fn save_pending(session: &str, p: &Pending) -> anyhow::Result<()> {
    let path = pending_path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let body = serde_json::json!({
        "session": session, "at": now_secs(), "prompt": p.redacted, "original": p.original
    });
    let p = path;
    std::fs::write(&p, serde_json::to_vec(&body)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Consume the pending prompt (always removed). Returns it if same session and fresh.
fn take_pending(session: &str) -> Option<Pending> {
    let p = pending_path();
    let raw = std::fs::read(&p).ok()?;
    let _ = std::fs::remove_file(&p);
    let v: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let fresh = now_secs().saturating_sub(v["at"].as_u64().unwrap_or(0)) <= PENDING_TTL_SECS;
    if !fresh || v["session"].as_str() != Some(session) {
        return None;
    }
    Some(Pending {
        redacted: v["prompt"].as_str()?.to_string(),
        original: v["original"].as_str().unwrap_or_default().to_string(),
    })
}

fn is_yes(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes" | "はい")
}

fn is_edit(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "e" | "edit")
}

/// Block the prompt. `suppressOriginalPrompt` keeps Claude Code from echoing the
/// submitted text back in the block message.
fn print_block(reason: &str) {
    let out = serde_json::json!({
        "decision": "block",
        "reason": reason,
        "hookSpecificOutput": { "hookEventName": "UserPromptSubmit", "suppressOriginalPrompt": true }
    });
    println!("{out}");
}

fn run_hook(cli: &Cli) -> anyhow::Result<ExitCode> {
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let v: serde_json::Value = serde_json::from_str(&raw)?;
    let prompt = v.get("prompt").and_then(|p| p.as_str()).unwrap_or_default();
    let session = v.get("session_id").and_then(|p| p.as_str()).unwrap_or_default();

    // Any new prompt resolves a pending one: `y` sends the redacted version, `e` copies the original back to the clipboard, anything else discards it.
    if let Some(pend) = take_pending(session) {
        if is_yes(prompt) {
            let ctx = format!(
                "The user's previous prompt was blocked by their local PII filter (noexfil). \
                 They confirmed sending the redacted version below. Treat it as \
                 their actual message and respond to it. Placeholders like [PERSON_1] stand for \
                 redacted values; keep them as-is in your reply.\n\n<redacted_prompt>\n{}\n</redacted_prompt>",
                pend.redacted
            );
            let out = serde_json::json!({
                "hookSpecificOutput": { "hookEventName": "UserPromptSubmit", "additionalContext": ctx }
            });
            println!("{out}");
            return Ok(ExitCode::SUCCESS);
        }
        if is_edit(prompt) && !pend.original.is_empty() {
            let msg = if pbcopy(&pend.original) {
                "noexfil: original prompt copied to clipboard. Paste (⌘V), edit, and send again."
            } else {
                "noexfil: could not copy to clipboard (pbcopy failed)."
            };
            save_pending(session, &pend)?; // keep `y` available
            print_block(msg);
            return Ok(ExitCode::SUCCESS);
        }
    }

    if prompt.contains(BYPASS) || prompt.trim().is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let det = Detector::new(cli);
    let found = det.detect(prompt)?;
    if found.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let mut st = store::Store::load(&data_dir())?;
    let red = apply(prompt, &found, &mut st);
    st.save()?;
    save_pending(session, &Pending { redacted: red.clone(), original: prompt.to_string() })?;
    pbcopy(&red);
    let reason = format!(
        "noexfil: PII detected ({}). Prompt blocked.\n\n{}\n\n→ y: send redacted · \
         e: copy original to clipboard to edit · {BYPASS}: send original as-is · expires in {} min",
        summary(&found),
        red,
        PENDING_TTL_SECS / 60
    );
    print_block(&reason);
    Ok(ExitCode::SUCCESS)
}

fn run() -> anyhow::Result<ExitCode> {
    let cli = Cli::parse();
    if cli.reset {
        store::Store::reset(&data_dir())?;
        eprintln!("noexfil: store cleared");
        return Ok(ExitCode::SUCCESS);
    }
    if cli.hook {
        return run_hook(&cli);
    }
    let text = read_input(&cli)?;
    if cli.restore {
        let st = store::Store::load(&data_dir())?;
        print!("{}", st.restore(&text));
        return Ok(ExitCode::SUCCESS);
    }
    let det = Detector::new(&cli);
    let found = det.detect(&text)?;
    if cli.check {
        report(&text, &found);
        return Ok(if found.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(1) });
    }
    if cli.verbose {
        report(&text, &found);
    }
    let mut st = store::Store::load(&data_dir())?;
    let out = apply(&text, &found, &mut st);
    st.save()?;
    print!("{out}");
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("noexfil: {e:#}");
            ExitCode::from(2)
        }
    }
}
