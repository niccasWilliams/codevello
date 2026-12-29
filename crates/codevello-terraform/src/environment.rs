//! Names that sound like an environment, and what a pipeline says about them.

use crate::state::fits;
use regex::Regex;
use std::sync::LazyLock;

const NAMES: [&str; 34] = [
    "acc",
    "acceptance",
    "canary",
    "demo",
    "dev",
    "develop",
    "development",
    "dr",
    "int",
    "integration",
    "live",
    "nonprod",
    "perf",
    "poc",
    "prd",
    "pre",
    "preprod",
    "preview",
    "prod",
    "production",
    "qa",
    "qas",
    "sandbox",
    "sbx",
    "stag",
    "stage",
    "staging",
    "stg",
    "test",
    "testing",
    "tst",
    "uat",
    "shared",
    "global",
];

/// The environment `text` sounds like: `prod` of `plan:prod` or `eu-prod-1`.
pub fn environment_in(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    // These are one word, whatever stands in the middle.
    for (before, after) in [("pre", "prod"), ("non", "prod")] {
        for sign in ["-", "_"] {
            if lower.contains(&format!("{before}{sign}{after}")) {
                return Some(format!("{before}{sign}{after}"));
            }
        }
    }
    let mut words = lower.split(|c: char| !c.is_ascii_alphanumeric());
    let found = words.find(|word| {
        let bare = word.trim_end_matches(|c: char| c.is_ascii_digit());
        NAMES.contains(&bare) && !bare.is_empty()
    });
    found.map(str::to_owned)
}

/// What tells environments apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum By {
    Folder,
    Variables,
    Workspace,
    Backend,
}

/// Something a command names, with `*` where a variable stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub by: By,
    pub what: String,
}

/// The files, folders and workspaces a line of a pipeline or script names for Terraform.
pub fn mentions(line: &str) -> Vec<Mention> {
    static ALL: LazyLock<Vec<(By, Regex)>> = LazyLock::new(|| {
        [
            (By::Variables, r#"-var-file[= ]["']?([^\s"']+)"#),
            (By::Backend, r#"-backend-config[= ]["']?([^\s"']+)"#),
            (
                By::Workspace,
                r#"\bworkspace\s+(?:select|new)\s+(?:-\S+\s+)*["']?([^\s"']+)"#,
            ),
            (
                By::Workspace,
                r#"\bTF_WORKSPACE["']?\s*[:=]\s*["']?([^\s"']+)"#,
            ),
            (By::Folder, r#"-chdir=["']?([^\s"']+)"#),
            (By::Folder, r#"\bTF_ROOT["']?\s*[:=]\s*["']?([^\s"']+)"#),
            (By::Folder, r#"\bcd\s+["']?([^\s"'&;]+)"#),
        ]
        .map(|(by, pattern)| (by, Regex::new(pattern).expect("the pattern is valid")))
        .into()
    });
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\$\[\[[^\]]*\]\]|\$\{[^}]*\}|\$\w+").expect("the pattern is valid")
    });
    let mut found = Vec::new();
    // Nearly every line has none of them, and all lines of all pipelines come by here.
    let words = [
        "-var-file",
        "-backend-config",
        "workspace",
        "TF_",
        "-chdir",
        "cd ",
    ];
    if !words.iter().any(|word| line.contains(word)) {
        return found;
    }
    for (by, pattern) in ALL.iter() {
        for one in pattern.captures_iter(line) {
            let what = VARIABLE.replace_all(&one[1], "*").into_owned();
            // `-backend-config=key=…` is a setting and no file.
            if what != "*" && !what.contains('=') {
                found.push(Mention { by: *by, what });
            }
        }
    }
    found
}

impl Mention {
    /// Whether it means the file or folder at `path`: from the end, because nobody knows where
    /// the command was started.
    pub(crate) fn means(&self, path: &str) -> bool {
        let is_named = |part: &&str| !["", ".", "..", "*"].contains(part);
        let wanted: Vec<&str> = self.what.split('/').filter(is_named).collect();
        let parts: Vec<&str> = path.split('/').collect();
        !wanted.is_empty()
            && wanted.len() <= parts.len()
            && wanted
                .iter()
                .rev()
                .zip(parts.iter().rev())
                .all(|(pattern, part)| fits(pattern, part))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_is_recognised_by_its_usual_names() {
        for (text, name) in [
            ("plan:prod", Some("prod")),
            ("eu-test2", Some("test2")),
            ("deploy pre-prod", Some("pre-prod")),
            ("plan: [staging]", Some("staging")),
            ("product", None),
            ("plan", None),
        ] {
            assert_eq!(environment_in(text).as_deref(), name, "{text}");
        }
    }

    #[test]
    fn a_pipeline_names_files_with_variables_in_them() {
        let line =
            "terraform -chdir=infra plan -var-file=\"env/${ENV}.tfvars\" -backend-config=key=x";
        let found = mentions(line);
        let expected = [(By::Variables, "env/*.tfvars"), (By::Folder, "infra")];
        let shown: Vec<_> = found
            .iter()
            .map(|one| (one.by, one.what.as_str()))
            .collect();
        assert_eq!(shown, expected);
        assert!(found[0].means("infra/env/prod.tfvars"));
        assert!(!found[0].means("infra/prod.tfvars"));
        assert!(found[1].means("infra") && !found[1].means("a/infra/b"));
        let words = mentions("  TF_WORKSPACE: prod");
        assert_eq!(
            (words[0].by, words[0].what.as_str()),
            (By::Workspace, "prod")
        );
        assert_eq!(
            mentions("cd $TF_ROOT && terraform workspace select $ENV"),
            []
        );
    }
}
