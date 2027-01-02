//! Removes credentials from text before it enters the index. Transcripts
//! hold whatever tools printed, keys included.
//!
//! This knows common formats by their fixed prefixes. It cannot recognise a
//! password or a key without one, so it lowers the risk of handing a secret
//! to another agent and does not remove it. The vault keeps the original.

use std::borrow::Cow;

const REMOVED: &str = "[secret removed]";

/// (prefix, fewest characters after it). What follows must be one unbroken
/// run of key characters holding a letter and a digit.
const PREFIXES: &[(&str, usize)] = &[
    ("sk-", 20),
    ("sk_live_", 16),
    ("rk_live_", 16),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("github_pat_", 20),
    ("glpat-", 16),
    ("AKIA", 16),
    ("ASIA", 16),
    ("AIza", 30),
    ("xoxb-", 10),
    ("xoxp-", 10),
    ("xoxa-", 10),
    ("xoxr-", 10),
    ("xoxs-", 10),
    ("xapp-", 10),
    ("hf_", 30),
    ("npm_", 30),
    ("eyJ", 40),
    ("AGE-SECRET-KEY-1", 20),
];
const BEARER: &str = "Bearer ";
const BEARER_MIN: usize = 20;
const PEM_BEGIN: &str = "-----BEGIN ";
const PEM_KEY: &str = "PRIVATE KEY-----";
const PEM_END: &str = "-----END ";

fn key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

fn token_char(b: u8) -> bool {
    key_char(b) || matches!(b, b'.' | b'~' | b'+' | b'/' | b'=')
}

/// Length of the secret that starts at the beginning of `s`, and how much of
/// it to keep as is (a header's `Bearer `).
fn secret_at(s: &str) -> Option<(usize, usize)> {
    if let Some(rest) = s.strip_prefix(BEARER) {
        let n = rest.bytes().take_while(|&b| token_char(b)).count();
        return (n >= BEARER_MIN).then_some((BEARER.len() + n, BEARER.len()));
    }
    if let Some(rest) = s.strip_prefix(PEM_BEGIN) {
        let head = rest.find(PEM_KEY).filter(|&i| i <= 24 && !rest[..i].contains('\n'))?;
        let body = PEM_BEGIN.len() + head + PEM_KEY.len();
        // Cut off before its end, it is a key all the same.
        let end = s[body..].find(PEM_END).map_or(s.len(), |i| {
            let after = body + i + PEM_END.len();
            s[after..].find("-----").map_or(s.len(), |j| after + j + 5)
        });
        return Some((end, 0));
    }
    let (prefix, min) = PREFIXES.iter().find(|(p, _)| s.starts_with(p))?;
    // A JWT is three such runs joined by dots.
    let in_key: fn(u8) -> bool = if *prefix == "eyJ" { |b| key_char(b) || b == b'.' } else { key_char };
    let run = &s.as_bytes()[prefix.len()..];
    let n = run.iter().take_while(|&&b| in_key(b)).count();
    let run = &run[..n];
    let mixed = run.iter().any(u8::is_ascii_digit) && run.iter().any(u8::is_ascii_alphabetic);
    (n >= *min && mixed).then_some((prefix.len() + n, 0))
}

/// `text` with every recognised credential replaced.
pub fn redact(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut out = String::new();
    let (mut copied, mut i) = (0, 0);
    while i < bytes.len() {
        let starts = matches!(bytes[i], b's' | b'r' | b'g' | b'A' | b'x' | b'h' | b'n' | b'e' | b'B' | b'-');
        // Inside a longer word it is not a prefix ("task-…").
        let boundary = i == 0 || !key_char(bytes[i - 1]) || bytes[i] == b'-';
        if starts && boundary {
            if let Some((len, keep)) = secret_at(&text[i..]) {
                out.push_str(&text[copied..i + keep]);
                out.push_str(REMOVED);
                i += len;
                copied = i;
                continue;
            }
        }
        i += 1;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test keys are assembled here so that no file holds one whole.
    fn key(prefix: &str, n: usize) -> String {
        format!("{prefix}{}", "a1B2c3D4e5F6g7H8i9J0".repeat(4).chars().take(n).collect::<String>())
    }

    #[test]
    fn removes_known_formats_and_nothing_else() {
        for k in [key("sk-", 40), key("ghp_", 36), key("AKIA", 16), key("xoxb-", 24), key("github_pat_", 50), key("eyJ", 60)] {
            let text = format!("export KEY=\"{k}\" && run");
            assert_eq!(redact(&text), "export KEY=\"[secret removed]\" && run", "{k}");
        }
        assert_eq!(redact(&format!("Authorization: Bearer {}", key("", 32))), "Authorization: Bearer [secret removed]");
        let pem = "-----BEGIN ".to_string() + "RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----";
        assert_eq!(redact(&format!("a {pem} b")), "a [secret removed] b");
        assert_eq!(redact(&pem[..40]), "[secret removed]");
        for plain in [
            "a task-force-of-forty-two-people-meets-in-2027",
            "sk-learn is short",
            "Bearer of news",
            "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----",
            "每周升数 ghp_ 标记",
        ] {
            assert!(matches!(redact(plain), Cow::Borrowed(_)), "{plain}");
        }
    }
}
