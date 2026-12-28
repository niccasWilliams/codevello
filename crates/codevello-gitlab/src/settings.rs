//! What a user can tell this crate that no file says.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// The settings as an editor sends them.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Folders to look for checkouts in, besides the open workspace.
    pub roots: Vec<PathBuf>,
    /// Folders by the project path they are a checkout of, for what their remotes do not say.
    pub projects: BTreeMap<String, PathBuf>,
    /// Variables that exist only in the settings of GitLab.
    pub variables: BTreeMap<String, KnownVariable>,
    /// Checks not to run, by the code a finding carries.
    pub disabled_checks: BTreeSet<String>,
    /// Whether to suggest and explain keywords. Another extension may already do that.
    pub keywords: bool,
    /// Whether to suggest the variables GitLab sets itself.
    pub predefined_variables: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            projects: BTreeMap::new(),
            variables: BTreeMap::new(),
            disabled_checks: BTreeSet::new(),
            keywords: true,
            predefined_variables: true,
        }
    }
}

/// A variable of a project, a group or the instance: what it is for, and where it matters for
/// finding an included file, its value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "Written")]
pub struct KnownVariable {
    pub description: String,
    pub value: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Written {
    Description(String),
    Full {
        #[serde(default)]
        description: String,
        value: Option<String>,
    },
}

impl From<Written> for KnownVariable {
    fn from(written: Written) -> Self {
        match written {
            Written::Description(description) => Self {
                description,
                value: None,
            },
            Written::Full { description, value } => Self { description, value },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variable_is_a_sentence_or_has_a_value() {
        let settings: Settings = serde_json::from_str(
            r#"{"variables": {"A": "Where it goes", "B": {"value": "group/ci"}}, "unknown": 1}"#,
        )
        .unwrap();
        assert_eq!(settings.variables["A"].description, "Where it goes");
        assert_eq!(settings.variables["B"].value.as_deref(), Some("group/ci"));
        assert!(settings.keywords);
    }
}
