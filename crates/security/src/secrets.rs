//! Secret scanning and redaction.
//!
//! Scans text that may come from repository files, tool output, logs or the
//! network for credentials. Two detectors are combined:
//!
//! * well-known token shapes (OpenAI/Anthropic keys, GitHub tokens, AWS access
//!   keys, Slack tokens, JWTs, PEM private-key blocks),
//! * `key = value` assignments for generic names such as `api_key`, `token`,
//!   `password`, filtered by Shannon entropy and a placeholder denylist.
//!
//! Findings never carry the raw secret: [`SecretFinding::preview`] is masked.
//! [`mask_text`] replaces each secret with `[REDACTED:<Kind>]` while keeping the
//! surrounding text intact.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// Kind of secret that was detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretKind {
    OpenAiKey,
    AnthropicKey,
    GitHubToken,
    AwsAccessKey,
    SlackToken,
    Jwt,
    PrivateKeyBlock,
    GenericApiKey,
}

impl SecretKind {
    /// Short stable label used in redaction markers.
    pub const fn label(self) -> &'static str {
        match self {
            SecretKind::OpenAiKey => "OpenAiKey",
            SecretKind::AnthropicKey => "AnthropicKey",
            SecretKind::GitHubToken => "GitHubToken",
            SecretKind::AwsAccessKey => "AwsAccessKey",
            SecretKind::SlackToken => "SlackToken",
            SecretKind::Jwt => "Jwt",
            SecretKind::PrivateKeyBlock => "PrivateKeyBlock",
            SecretKind::GenericApiKey => "GenericApiKey",
        }
    }
}

/// A detected secret. `start`/`end` are byte offsets into the scanned text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretFinding {
    pub kind: SecretKind,
    pub start: usize,
    pub end: usize,
    /// Masked preview; never contains the full secret.
    pub preview: String,
    /// Shannon entropy (bits per character) of the matched token.
    pub entropy: f64,
}

/// Shannon entropy in bits per character.
pub fn shannon_entropy(input: &str) -> f64 {
    if input.is_empty() {
        return 0.0;
    }
    let mut counts: HashMap<u8, usize> = HashMap::new();
    for byte in input.as_bytes() {
        *counts.entry(*byte).or_insert(0) += 1;
    }
    let len = input.len() as f64;
    counts
        .values()
        .map(|&count| {
            let p = count as f64 / len;
            -p * p.log2()
        })
        .sum()
}

struct Patterns {
    anthropic: Regex,
    openai: Regex,
    github: Regex,
    aws: Regex,
    slack: Regex,
    jwt: Regex,
    private_key: Regex,
    generic: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| Patterns {
        anthropic: Regex::new(r"\bsk-ant-[A-Za-z0-9_-]{20,}\b").unwrap(),
        openai: Regex::new(r"\bsk-(?:proj-|svcacct-|admin-)?[A-Za-z0-9_-]{20,}\b").unwrap(),
        github: Regex::new(r"\b(?:gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{22,})\b")
            .unwrap(),
        aws: Regex::new(r"\b(?:AKIA|ASIA|AIDA|AROA)[A-Z0-9]{16}\b").unwrap(),
        slack: Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b").unwrap(),
        jwt: Regex::new(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b")
            .unwrap(),
        private_key: Regex::new(
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        )
        .unwrap(),
        generic: Regex::new(
            r#"(?i)\b(?:api[_-]?key|apikey|secret|client[_-]?secret|access[_-]?key|auth[_-]?token|token|password|passwd|pwd)\b\s*[:=]\s*["']?([A-Za-z0-9_\-+/=.\.]{8,})["']?"#,
        )
        .unwrap(),
    })
}

fn push_match(
    kind: SecretKind,
    text: &str,
    start: usize,
    end: usize,
    out: &mut Vec<SecretFinding>,
) {
    let token = &text[start..end];
    out.push(SecretFinding {
        kind,
        start,
        end,
        preview: mask_preview(token),
        entropy: shannon_entropy(token),
    });
}

/// Scan text and return the detected secrets, ordered by position.
pub fn scan_text(text: &str) -> Vec<SecretFinding> {
    let p = patterns();
    let mut findings = Vec::new();

    // Fixed-shape tokens first so they win ties against the generic detector.
    for (kind, regex) in [
        (SecretKind::AnthropicKey, &p.anthropic),
        (SecretKind::OpenAiKey, &p.openai),
        (SecretKind::GitHubToken, &p.github),
        (SecretKind::AwsAccessKey, &p.aws),
        (SecretKind::SlackToken, &p.slack),
        (SecretKind::Jwt, &p.jwt),
        (SecretKind::PrivateKeyBlock, &p.private_key),
    ] {
        for m in regex.find_iter(text) {
            push_match(kind, text, m.start(), m.end(), &mut findings);
        }
    }

    for caps in p.generic.captures_iter(text) {
        let Some(value) = caps.get(1) else { continue };
        let token = value.as_str();
        if token.len() < 8 || is_placeholder(token) {
            continue;
        }
        let entropy = shannon_entropy(token);
        if entropy < 3.0 {
            continue;
        }
        push_match(
            SecretKind::GenericApiKey,
            text,
            value.start(),
            value.end(),
            &mut findings,
        );
    }

    // Keep non-overlapping findings, preferring the earliest and then longest match.
    findings.sort_by_key(|f| (f.start, std::cmp::Reverse(f.end)));
    let mut deduped: Vec<SecretFinding> = Vec::new();
    let mut last_end = 0usize;
    for finding in findings {
        if finding.start >= last_end {
            last_end = finding.end;
            deduped.push(finding);
        }
    }
    deduped
}

/// Whether the text contains at least one secret.
pub fn contains_secret(text: &str) -> bool {
    !scan_text(text).is_empty()
}

/// Replace every detected secret with `[REDACTED:<Kind>]`.
///
/// Returns the masked text and the findings that were used for masking.
pub fn mask_text(text: &str) -> (String, Vec<SecretFinding>) {
    let findings = scan_text(text);
    let mut masked = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for finding in &findings {
        masked.push_str(&text[cursor..finding.start]);
        masked.push_str("[REDACTED:");
        masked.push_str(finding.kind.label());
        masked.push(']');
        cursor = finding.end;
    }
    masked.push_str(&text[cursor..]);
    (masked, findings)
}

fn mask_preview(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 8 {
        return "\u{2022}\u{2022}\u{2022}\u{2022}".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 2..].iter().collect();
    format!("{head}\u{2026}{tail}")
}

fn is_placeholder(value: &str) -> bool {
    let lower = value.to_lowercase();
    const PLACEHOLDERS: &[&str] = &[
        "example",
        "your",
        "placeholder",
        "changeme",
        "change_me",
        "dummy",
        "fake",
        "redacted",
        "xxxx",
        "****",
        "todo",
        "sample",
        "insert",
        "here",
        "<",
        ">",
        "...",
    ];
    if PLACEHOLDERS.iter().any(|p| lower.contains(p)) {
        return true;
    }
    // A value made of one repeated character carries no entropy.
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => chars.all(|c| c == first),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(prefix: &str, len: usize) -> String {
        // Deterministic, clearly fake token material (never a real key).
        let alphabet = b"aB3dE5fG7hJ9kLmN2pQ4rS6tU8vW0xYzC1";
        let mut out = String::from(prefix);
        for i in 0..len {
            out.push(alphabet[i % alphabet.len()] as char);
        }
        out
    }

    #[test]
    fn detects_openai_key() {
        let key = fake("sk-", 40);
        let text = format!("export OPENAI_API_KEY={key}");
        let findings = scan_text(&text);
        assert!(findings.iter().any(|f| f.kind == SecretKind::OpenAiKey));
    }

    #[test]
    fn detects_anthropic_key_as_anthropic() {
        let key = fake("sk-ant-", 40);
        let findings = scan_text(&key);
        assert_eq!(findings[0].kind, SecretKind::AnthropicKey);
    }

    #[test]
    fn detects_github_and_aws_and_slack() {
        let github = format!("ghp_{}", fake("", 36));
        // Built at runtime so repository secret scanners do not flag the fixtures.
        let aws = format!("AKIA{}", "7Q2WX9PLMN4RTUVZ");
        let slack = format!("xoxb-{}", fake("", 20));
        assert!(contains_secret(&github));
        assert!(contains_secret(&aws));
        assert!(contains_secret(&slack));
    }

    #[test]
    fn detects_pem_private_key_block() {
        let pem = format!(
            "{} RSA PRIVATE KEY{}\nMIIEowIBAAKCAQEA1234567890abcdef\n{} RSA PRIVATE KEY{}",
            "-----BEGIN", "-----", "-----END", "-----"
        );
        let findings = scan_text(&pem);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, SecretKind::PrivateKeyBlock);
        assert!(findings[0].preview.starts_with("----"));
    }

    #[test]
    fn detects_jwt() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dBjftJeZ4CVPmB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let findings = scan_text(jwt);
        assert!(findings.iter().any(|f| f.kind == SecretKind::Jwt));
    }

    #[test]
    fn detects_env_assignment() {
        let text = "API_KEY=Zx9Qw2Er7Ty4Ui6Op1As3Df5G";
        let findings = scan_text(text);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, SecretKind::GenericApiKey);
        // The finding covers only the value, not the variable name.
        assert_eq!(
            &text[findings[0].start..findings[0].end],
            "Zx9Qw2Er7Ty4Ui6Op1As3Df5G"
        );
    }

    #[test]
    fn ignores_placeholders() {
        for text in [
            "api_key = YOUR_KEY_HERE",
            "password = example-password",
            "token = xxxxxxxxxxxxxxxx",
            "secret = changeme",
        ] {
            assert!(scan_text(text).is_empty(), "false positive for {text:?}");
        }
    }

    #[test]
    fn ignores_ordinary_prose() {
        let prose = "The secret to good code is simplicity. A token of appreciation, \
                     and the password is not stored anywhere.";
        assert!(scan_text(prose).is_empty());
    }

    #[test]
    fn ignores_low_entropy_assignment() {
        assert!(scan_text("password=aaaaaaaaaaaaaaaa").is_empty());
    }

    #[test]
    fn masking_preserves_surrounding_text() {
        let key = fake("sk-", 40);
        let text = format!("before {key} after");
        let (masked, findings) = mask_text(&text);
        assert_eq!(findings.len(), 1);
        assert!(!masked.contains(&key));
        assert!(masked.starts_with("before "));
        assert!(masked.ends_with(" after"));
        assert!(masked.contains("[REDACTED:OpenAiKey]"));
    }

    #[test]
    fn preview_never_contains_raw_secret() {
        let key = fake("sk-", 40);
        let findings = scan_text(&key);
        let preview = &findings[0].preview;
        assert!(!preview.contains(&key));
        assert!(preview.chars().count() < key.chars().count());
    }

    #[test]
    fn entropy_of_random_looking_token_is_higher_than_repeated() {
        assert!(shannon_entropy("aB3dE5fG7hJ9") > shannon_entropy("aaaaaaaaaaaa"));
    }
}
