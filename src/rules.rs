//! Deterministic detectors: regex + checksum validation, denylist, gitleaks.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use crate::Finding;

struct Rule {
    kind: &'static str,
    re: Regex,
    validate: Option<fn(&str) -> bool>,
}

fn rule(kind: &'static str, re: &str, validate: Option<fn(&str) -> bool>) -> Rule {
    Rule { kind, re: Regex::new(re).expect(kind), validate }
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        // --- secrets (fast path; gitleaks covers the long tail) ---
        rule("SECRET", r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----", None),
        rule("SECRET", r"(?-u:\b)eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}", None), // JWT
        rule("SECRET", r"(?-u:\b)(?:AKIA|ASIA)[0-9A-Z]{16}(?-u:\b)", None),
        rule("SECRET", r"(?-u:\b)(?:sk|pk|rk)-(?:ant-|proj-|live_|test_)?[A-Za-z0-9_-]{20,}", None),
        rule("SECRET", r"(?-u:\b)(?:ghp|gho|ghu|ghs|ghr|github_pat)_[A-Za-z0-9_]{20,}", None),
        rule("SECRET", r"(?-u:\b)glpat-[A-Za-z0-9_-]{20,}", None),
        rule("SECRET", r"(?-u:\b)xox[abprs]-[A-Za-z0-9-]{10,}", None),
        rule("SECRET", r"(?-u:\b)AIza[0-9A-Za-z_-]{35}(?-u:\b)", None),
        // --- contact ---
        rule("EMAIL", r"(?i)(?-u:\b)[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}(?-u:\b)", None),
        // JP phone: 0X-XXXX-XXXX, 090XXXXXXXX, +81 ...
        rule("PHONE", r"(?:\+81[-\s]?|(?-u:\b)0)\d{1,4}[-\s(（]\d{1,4}[-\s)）]\d{3,4}(?-u:\b)", None),
        rule("PHONE", r"(?-u:\b)0[5789]0\d{8}(?-u:\b)", None),
        rule("PHONE", r"\+\d{1,3}[-\s]?\(?\d{1,4}\)?(?:[-\s]?\d{2,4}){2,3}(?-u:\b)", None),
        rule("POSTAL", r"〒\s?\d{3}-?\d{4}", None),
        rule("POSTAL", r"(?:郵便番号|ZIP|zip)[:：\s]*\d{3}-\d{4}", None),
        // JP address fallback: prefecture + place names (kanji/katakana) + block numbers
        rule(
            "ADDRESS",
            r"(?:北海道|東京都|京都府|大阪府|\p{Han}{2,3}県)[\p{Han}\p{Katakana}ーヶケ々]{1,20}?[0-9０-９]+(?:(?:[-－‐ー−の]|丁目|番地?|号)[0-9０-９]+){0,3}(?:丁目|番地?|号)?",
            None,
        ),
        // romaji name + honorific: Smith-san, Tanaka-sama (whole token replaced)
        rule("PERSON", r"(?-u:\b)[A-Z][a-z]+-(?:san|sama|kun|chan|sensei)(?-u:\b)", None),
        // --- numbers with checksums ---
        rule("CARD", r"(?-u:\b)(?:\d[ -]?){12,18}\d(?-u:\b)", Some(luhn)),
        rule("MYNUMBER", r"(?-u:\b)\d{4}[ -]?\d{4}[ -]?\d{4}(?-u:\b)", Some(my_number)),
        rule("IP", r"(?-u:\b)(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)(?-u:\b)", Some(ip_ok)),
    ]
});

fn digits(s: &str) -> Vec<u32> {
    s.chars().filter_map(|c| c.to_digit(10)).collect()
}

fn luhn(s: &str) -> bool {
    let d = digits(s);
    if !(13..=19).contains(&d.len()) || d.iter().all(|&x| x == d[0]) {
        return false;
    }
    let sum: u32 = d
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &x)| if i % 2 == 1 { let y = x * 2; if y > 9 { y - 9 } else { y } } else { x })
        .sum();
    sum % 10 == 0
}

/// Japanese Individual Number (マイナンバー) check digit.
fn my_number(s: &str) -> bool {
    let d = digits(s);
    if d.len() != 12 || d.iter().all(|&x| x == d[0]) {
        return false;
    }
    let sum: u32 = (1..=11)
        .map(|n| {
            let p = d[11 - n];
            let q = if n <= 6 { n as u32 + 1 } else { n as u32 - 5 };
            p * q
        })
        .sum();
    let r = sum % 11;
    let check = if r <= 1 { 0 } else { 11 - r };
    check == d[11]
}

fn ip_ok(s: &str) -> bool {
    !matches!(s, "127.0.0.1" | "0.0.0.0" | "255.255.255.255")
}

/// Value after a password keyword: `パスワードは X`, `password: X`, `pwd=X`. Only the value is redacted.
static PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:password|passwd|pwd|passcode|パスワード|暗証番号|パスコード)\s*(?:は|:|：|=|is)\s*["'「]?([^\s"'」、。,]{4,})"#).unwrap()
});

/// Canonical UUID shape (8-4-4-4-12 hex). Its digit-only groups can coincidentally match
/// PHONE/CARD/MYNUMBER/IP shapes; session ids, task ids and scratch-dir names are full of
/// these and are never PII, so a finding entirely inside one is dropped.
static UUID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap());

fn inside_uuid(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    spans.iter().any(|&(s, e)| s <= start && end <= e)
}

pub fn regex_findings(text: &str) -> Vec<Finding> {
    let uuid_spans: Vec<(usize, usize)> = UUID.find_iter(text).map(|m| (m.start(), m.end())).collect();
    let mut out = Vec::new();
    for c in PASSWORD.captures_iter(text) {
        let m = c.get(1).unwrap();
        out.push(Finding { start: m.start(), end: m.end(), kind: "SECRET".into(), source: "regex", score: 1.0 });
    }
    for r in RULES.iter() {
        for m in r.re.find_iter(text) {
            if inside_uuid(&uuid_spans, m.start(), m.end()) {
                continue;
            }
            if r.validate.is_none_or(|f| f(m.as_str())) {
                out.push(Finding { start: m.start(), end: m.end(), kind: r.kind.into(), source: "regex", score: 1.0 });
            }
        }
    }
    out
}

/// Denylist entries: `term` or `KIND<TAB>term`. Matched literally (case-insensitive for ASCII).
pub fn deny_findings(text: &str, deny: &[(String, String)]) -> Vec<Finding> {
    let mut out = Vec::new();
    for (kind, term) in deny {
        let re = Regex::new(&format!("(?i){}", regex::escape(term))).unwrap();
        for m in re.find_iter(text) {
            out.push(Finding { start: m.start(), end: m.end(), kind: kind.clone(), source: "deny", score: 1.0 });
        }
    }
    out
}

/// Run `gitleaks stdin` if installed; map each reported secret back to its byte ranges.
pub fn gitleaks_findings(text: &str) -> Vec<Finding> {
    let child = Command::new("gitleaks")
        .args(["stdin", "--no-banner", "--log-level", "error", "--exit-code", "0", "-f", "json", "-r", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return Vec::new() };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let Ok(output) = child.wait_with_output() else { return Vec::new() };
    let Ok(reports) = serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout) else { return Vec::new() };
    let mut out = Vec::new();
    for r in reports {
        let Some(secret) = r.get("Secret").and_then(|v| v.as_str()).filter(|s| s.len() >= 6) else { continue };
        for (i, _) in text.match_indices(secret) {
            out.push(Finding { start: i, end: i + secret.len(), kind: "SECRET".into(), source: "gitleaks", score: 1.0 });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums() {
        assert!(luhn("4111 1111 1111 1111"));
        assert!(!luhn("4111 1111 1111 1112"));
        assert!(my_number("123456789018"));
        assert!(!my_number("123456789012"));
    }

    #[test]
    fn regexes() {
        let t = "mail a.b@example.co.jp tel 090-1234-5678 〒980-0021 ip 10.0.0.5 v1.2.3";
        let kinds: Vec<_> = regex_findings(t).into_iter().map(|f| f.kind).collect();
        assert_eq!(kinds.iter().filter(|k| *k == "EMAIL").count(), 1);
        assert!(kinds.contains(&"PHONE".to_string()));
        assert!(kinds.contains(&"POSTAL".to_string()));
        assert!(kinds.contains(&"IP".to_string()));
    }

    #[test]
    fn uuid_not_phone() {
        let t = "/tmp/claude-501/9b5d5775-0123-4567-0890-c6a04487c3d8/tasks/out.json";
        let kinds: Vec<_> = regex_findings(t).into_iter().map(|f| f.kind).collect();
        assert!(!kinds.contains(&"PHONE".to_string()), "false positive: {kinds:?}");
    }
}
