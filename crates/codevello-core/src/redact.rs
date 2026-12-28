//! Scrubs credentials from everything that is logged, stored or displayed.

use regex::{Captures, Regex};
use serde_json::Value;
use std::cmp::Reverse;
use std::fmt;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

const PLACEHOLDER: &str = "[REDACTED]";
/// Anything shorter is too likely to be an ordinary word to blank out everywhere.
const MIN_SECRET_LEN: usize = 6;

/// `(pattern, replacement)`. `$1` keeps the non-secret prefix so logs stay readable.
static PATTERNS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (
            r"(?i)\b((?:Bearer|Basic)\s+)[A-Za-z0-9\-._~+/]{8,}=*",
            "$1[REDACTED]",
        ),
        // JSON Web Tokens.
        (
            r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
            PLACEHOLDER,
        ),
        (
            r"(?x)\b(?:
                sk-[A-Za-z0-9_\-]{16,}          # OpenAI, Anthropic
              | gh[pousr]_[A-Za-z0-9]{20,}      # GitHub
              | github_pat_\w{20,}
              | xox[abprs]-[A-Za-z0-9\-]{10,}   # Slack
              | AKIA[0-9A-Z]{16}                # AWS
              | AIza[A-Za-z0-9_\-]{35}          # Google
            )",
            PLACEHOLDER,
        ),
        (
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----",
            PLACEHOLDER,
        ),
    ]
    .into_iter()
    .map(|(pattern, replacement)| {
        let regex = Regex::new(pattern).expect("redaction patterns are valid");
        (regex, replacement)
    })
    .collect()
});

/// Header dumps and assignments such as `api_key = "..."`: group 1 is kept, group 2 is the value.
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)((?:api[_-]?key|authorization)["']?\s*[:=]\s*["']?)([^\s"',;]+)"#)
        .expect("redaction patterns are valid")
});

/// Tells a literal credential from code such as `os.environ[...]`. Redacting the latter would
/// hand the model source text that no longer matches the file it wants to edit.
fn looks_like_credential(value: &str) -> bool {
    value.len() >= 8
        && value.bytes().any(|byte| byte.is_ascii_digit())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+/=_-".contains(&byte))
}

/// Shared, thread-safe redactor.
///
/// Knows the live secrets read from the credential store and additionally
/// recognises common credential formats it has never seen.
#[derive(Clone, Default)]
pub struct SecretRedactor {
    known: Arc<RwLock<Vec<String>>>,
}

/// Deliberately opaque: a derived `Debug` would print every registered secret.
impl fmt::Debug for SecretRedactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretRedactor").finish_non_exhaustive()
    }
}

impl SecretRedactor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_secret(&self, secret: &str) {
        let secret = secret.trim();
        if secret.len() < MIN_SECRET_LEN {
            return;
        }
        // A poisoned lock must not switch redaction off, so it is recovered.
        let mut known = self.known.write().unwrap_or_else(PoisonError::into_inner);
        if !known.iter().any(|existing| existing == secret) {
            known.push(secret.to_owned());
            // Longest first, so a secret that contains another is replaced as a whole.
            known.sort_by_key(|secret| Reverse(secret.len()));
        }
    }

    pub fn redact(&self, input: &str) -> String {
        let known = self.known.read().unwrap_or_else(PoisonError::into_inner);
        let literal = known.iter().fold(input.to_owned(), |text, secret| {
            text.replace(secret.as_str(), PLACEHOLDER)
        });
        let scrubbed = PATTERNS
            .iter()
            .fold(literal, |text, (pattern, replacement)| {
                pattern.replace_all(&text, *replacement).into_owned()
            });
        ASSIGNMENT
            .replace_all(&scrubbed, |found: &Captures| {
                if looks_like_credential(&found[2]) {
                    format!("{}{PLACEHOLDER}", &found[1])
                } else {
                    found[0].to_owned()
                }
            })
            .into_owned()
    }

    /// Scrubs every text in `value`. A text is judged together with the name of its field,
    /// since `"api_key"` beside it is what gives some credentials away.
    pub fn redact_json(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.redact(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact_json(item)),
            Value::Object(fields) => {
                for (name, value) in std::mem::take(fields) {
                    let value = self.redact_field(&name, value);
                    fields.insert(self.redact(&name), value);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    fn redact_field(&self, name: &str, mut value: Value) -> Value {
        self.redact_json(&mut value);
        let Value::String(text) = &value else {
            return value;
        };
        let assigned = format!("{name}={text}");
        let scrubbed = self.redact(&assigned);
        if scrubbed == assigned {
            value
        } else {
            PLACEHOLDER.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Joins the fragments of a made-up credential. The samples below are split so that the
    /// source never holds one in a single piece: a secret scanner cannot tell an invented key
    /// from a leaked one, and neither can someone who finds it in the history.
    fn sample(fragments: &[&str]) -> String {
        fragments.concat()
    }

    #[test]
    fn credential_formats_are_recognised() {
        // (input, expected output)
        let cases = [
            (
                sample(&["Authorization: Bearer ", "abcdef", "123456"]),
                "Authorization: Bearer [REDACTED]",
            ),
            (
                sample(&["authorization: basic ", "dXNlcjpw", "YXNzd29yZA=="]),
                "authorization: basic [REDACTED]",
            ),
            (
                sample(&[
                    "jwt ",
                    "eyJhbGci",
                    "OiJIUzI1NiJ9",
                    ".",
                    "eyJzdWIi",
                    "OiIxMjM0In0",
                    ".",
                    "dBjftJeZ4C",
                    "VPmB92K27u",
                    " ok",
                ]),
                "jwt [REDACTED] ok",
            ),
            (
                sample(&[
                    "key ",
                    "sk-",
                    "proj-",
                    "1234567890",
                    "abcdef123456",
                    " used",
                ]),
                "key [REDACTED] used",
            ),
            (
                sample(&["sk-", "ant-", "api03-", "abcdefghijk", "lmnopqrstuv"]),
                "[REDACTED]",
            ),
            (
                sample(&["ghp", "_", "abcdefghijklmnopqr", "stuvwxyz0123456789"]),
                "[REDACTED]",
            ),
            (
                sample(&[
                    "github",
                    "_pat_",
                    "11ABCDEFG0",
                    "abcdefghijkl",
                    "_mnopqrstuv",
                ]),
                "[REDACTED]",
            ),
            (
                sample(&["xox", "b-", "123456789012", "-abcdefghijkl"]),
                "[REDACTED]",
            ),
            (
                sample(&["aws ", "AKIA", "IOSFODNN", "7EXAMPLE"]),
                "aws [REDACTED]",
            ),
            (
                sample(&[
                    "-----BEGIN RSA ",
                    "PRIVATE KEY-----\nMIIEow\nIBAAKCAQ\n",
                    "-----END RSA ",
                    "PRIVATE KEY-----",
                ]),
                "[REDACTED]",
            ),
            (
                sample(&["x-api-key: ", "01234567", "89abcdef"]),
                "x-api-key: [REDACTED]",
            ),
            (
                sample(&[r#"{"api_key": ""#, "01234567", "89abcdef", r#""}"#]),
                r#"{"api_key": "[REDACTED]"}"#,
            ),
            (
                sample(&["API-KEY=", "01234567", "89abcdef", ";"]),
                "API-KEY=[REDACTED];",
            ),
        ];
        let redactor = SecretRedactor::new();
        for (input, expected) in cases {
            assert_eq!(redactor.redact(&input), expected, "{input}");
        }
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        let cases = [
            "the bearer of bad news",
            "fn api_key() -> Key",
            "risk-based authorization checks",
            "see docs/skills.md and task-1234",
            "commit 4f9d2c1a8b7e6f5d4c3b2a1908f7e6d5c4b3a291",
            r#"api_key = os.environ["OPENAI_API_KEY"]"#,
            "apiKey: process.env.API_KEY,",
            "client = Client(api_key=settings.api_key)",
        ];
        let redactor = SecretRedactor::new();
        for input in cases {
            assert_eq!(redactor.redact(input), input);
        }
    }

    #[test]
    fn registered_secrets_are_removed_wherever_they_appear() {
        let redactor = SecretRedactor::new();
        redactor.register_secret("corp-token");
        redactor.register_secret("  corp-token-with-suffix\n");
        redactor.register_secret("abc");

        let scrubbed = redactor.redact("a=corp-token-with-suffix b=corp-token c=abc");
        assert_eq!(scrubbed, "a=[REDACTED] b=[REDACTED] c=abc");
    }

    #[test]
    fn json_is_scrubbed_in_every_text_and_judged_by_its_field_names() {
        let redactor = SecretRedactor::new();
        redactor.register_secret("corp-token-12345");
        let mut value = serde_json::json!({
            "path": "src/main.rs",
            "lines": 7,
            "nested": [{ "text": "use corp-token-12345 here" }],
            "api_key": sample(&["01234567", "89abcdef"]),
            "corp-token-12345": true,
        });

        redactor.redact_json(&mut value);

        let expected = serde_json::json!({
            "path": "src/main.rs",
            "lines": 7,
            "nested": [{ "text": "use [REDACTED] here" }],
            "api_key": "[REDACTED]",
            "[REDACTED]": true,
        });
        assert_eq!(value, expected);
    }

    #[test]
    fn debug_output_never_contains_secrets() {
        let redactor = SecretRedactor::new();
        redactor.register_secret("corp-token-12345");
        assert!(!format!("{redactor:?}").contains("corp-token"));
    }

    #[test]
    fn clones_share_registered_secrets() {
        let redactor = SecretRedactor::new();
        redactor.clone().register_secret("corp-token-12345");
        assert_eq!(redactor.redact("corp-token-12345"), "[REDACTED]");
    }
}
