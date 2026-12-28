//! Credentials in a log. GitLab masks the variables it was told to mask, and nothing else.

use codevello_core::SecretRedactor;
use regex::{Captures, Regex};
use std::sync::LazyLock;

const HIDDEN: &str = "[REDACTED]";

/// On top of what the redactor of the program knows.
static SHAPES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        // The tokens of GitLab: personal, deploy, runner, job, trigger, feed, agent, OAuth.
        (r"\bgl(?:pat|dt|rt|rtr|cbt|ptt|ft|agent|oas|soat|imt|wt)-[\w\-.]{8,}", HIDDEN),
        (r"\bGR1348941[\w\-]{8,}", HIDDEN),
        // Package registries, clouds.
        (r"\b(?:npm_|pypi-|dckr_pat_|hf_|hvs\.)[\w\-]{16,}", HIDDEN),
        (r"\bASIA[0-9A-Z]{16}\b", HIDDEN),
        // `https://name:password@host`, `https://token@host`.
        (r"(\b[a-zA-Z][\w+.\-]*://)[^\s/@:]*:[^\s/@]+@", "$1[REDACTED]@"),
        (r"(\bhttps?://)[^\s/@:]{16,}@", "$1[REDACTED]@"),
        // Signatures and tokens in the query of an address.
        (
            r"(?i)([?&](?:x-amz-(?:signature|credential|security-token)|sig|signature|(?:\w+_)?token|key|password)=)[^\s&]+",
            "$1[REDACTED]",
        ),
        // Headers.
        (
            r"(?i)\b((?:private|job|deploy|x-[\w\-]*|x-vault)-token:\s*)[^\s'\x22]+",
            "$1[REDACTED]",
        ),
        (r"(?i)\b(authorization:\s*\w+\s+)[^\s'\x22]+", "$1[REDACTED]"),
        (r"(?i)(_auth(?:Token)?\s*=\s*)[^\s$]\S*", "$1[REDACTED]"),
        // Options of commands: `--password x`, `--token=x`.
        (
            r"(?i)(--(?:[\w\-]*-)?(?:password|passwd|token|secret)[= ])[^\s$\-\[][^\s]*",
            "$1[REDACTED]",
        ),
    ]
    .into_iter()
    .map(|(pattern, replacement)| {
        let regex = Regex::new(pattern).expect("redaction patterns are valid");
        (regex, replacement)
    })
    .collect()
});

/// `DEPLOY_PASSWORD=value`, `client_secret: value`: name, sign and value.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = r#"(?i)\b(\w*(?:token|secret|password|passwd|passphrase|private_key|access_key|credentials?)\w*["']?)(\s*[=:]\s*)(["']?)([^\s"',;]+)"#;
    Regex::new(pattern).expect("redaction patterns are valid")
});

/// Whether what is assigned to such a name is a value and not a word of a message, such as
/// `DEPLOY_TOKEN: unbound variable`, or a reference, such as `$TOKEN`.
fn is_value(sign: &str, value: &str) -> bool {
    if value.starts_with(['$', '%', '[', '*', '<', '{', '(']) || value.len() < 4 {
        return false;
    }
    let digit = value.bytes().any(|byte| byte.is_ascii_digit());
    sign == "=" || (value.len() >= 8 && digit)
}

pub(super) fn clean(redactor: &SecretRedactor, text: &str) -> String {
    let text = redactor.redact(text);
    let text = SHAPES.iter().fold(text, |text, (pattern, replacement)| {
        pattern.replace_all(&text, *replacement).into_owned()
    });
    let named = |found: &Captures| {
        if is_value(&found[2], &found[4]) {
            format!("{}{}{}{HIDDEN}", &found[1], &found[2], &found[3])
        } else {
            found[0].to_owned()
        }
    };
    NAMED.replace_all(&text, named).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_go_and_messages_stay() {
        // Joined here, so that the source holds nothing that looks like a leaked credential.
        let glued = |parts: &[&str]| parts.concat();
        let hidden = [
            glued(&["using glp", "at-abcDEF123456_xyz now"]),
            glued(&["remote: https://bot:s3", "cret@git.example.com/a/b.git"]),
            glued(&["curl --header 'PRIVATE-TOKEN: ", "abc123secret' x"]),
            glued(&["curl -H 'Authorization: Bea", "rer abc123secret456'"]),
            glued(&["DEPLOY_PASSWORD=", "hunter-secret"]),
            glued(&["  client_secret: \"", "abcd1234secret\""]),
            glued(&["twine upload --password ", "secret-word dist/*"]),
            glued(&["//registry.example.com/:_auth", "Token=secret-abc"]),
            glued(&["GET /x?X-Amz-Signature=", "secretabc&y=1"]),
        ];
        let redactor = SecretRedactor::new();
        for text in hidden {
            let cleaned = clean(&redactor, &text);
            assert!(cleaned.contains(HIDDEN), "{cleaned}");
            for part in [
                "secret-",
                "secret4",
                "s3cret",
                "secretabc",
                "123456",
                "1234secret",
                "123secret",
            ] {
                assert!(!cleaned.contains(part), "{cleaned}");
            }
        }
        for text in [
            "/bin/sh: DEPLOY_TOKEN: unbound variable",
            "KeyError: 'API_TOKEN'",
            "docker login -p $CI_REGISTRY_PASSWORD registry.example.com",
            "DB_PASSWORD=$SECRET",
            "Using password: [MASKED]",
            "tests/test_token.py::test_refresh PASSED",
            "https://git.example.com/platform/ci-modules.git",
            "error: unexpected token: ';'",
        ] {
            assert_eq!(clean(&redactor, text), text);
        }
    }
}
