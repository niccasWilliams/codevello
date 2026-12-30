//! What a user can tell this crate that no file says.

use crate::images::is_allowed;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The settings as an editor sends them.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[expect(clippy::struct_excessive_bools, reason = "each is a switch of its own")]
pub struct Settings {
    /// Folders to look for checkouts in, besides the open workspace.
    pub roots: Vec<PathBuf>,
    /// Folders by the project path they are a checkout of, for what their remotes do not say.
    pub projects: BTreeMap<String, PathBuf>,
    /// Variables that exist only in the settings of GitLab.
    pub variables: BTreeMap<String, KnownVariable>,
    /// Checks not to run, by the code a finding carries.
    pub disabled_checks: BTreeSet<String>,
    /// The registries a runner can reach, each a host or a host with a path. None means any.
    pub registries: Vec<String>,
    /// Whether to suggest and explain keywords. Another extension may already do that.
    pub keywords: bool,
    /// Another extension explains keywords, but only in files called `….gitlab-ci.yml`.
    pub keywords_elsewhere: bool,
    /// Whether to suggest the variables GitLab sets itself.
    pub predefined_variables: bool,
    /// Another extension suggests them in files called `….gitlab-ci.yml`.
    pub predefined_elsewhere: bool,
    /// Whether to read from the GitLab server what this machine lacks.
    pub ask_server: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            projects: BTreeMap::new(),
            variables: BTreeMap::new(),
            disabled_checks: BTreeSet::new(),
            registries: Vec::new(),
            keywords: true,
            keywords_elsewhere: false,
            predefined_variables: true,
            predefined_elsewhere: false,
            ask_server: true,
        }
    }
}

impl Settings {
    /// Whether `image` lies in a registry a runner can reach, as far as anybody can tell.
    pub fn is_reachable(&self, image: &str) -> bool {
        self.registries.is_empty() || is_allowed(image, &self.registries)
    }

    /// The settings for one file, without what another extension does in it.
    #[must_use]
    pub fn for_file(&self, path: &Path) -> Self {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let by_name = [".gitlab-ci.yml", ".gitlab-ci.yaml"];
        let is_known = by_name.iter().any(|end| name.ends_with(end));
        Self {
            keywords: self.keywords && !(is_known && self.keywords_elsewhere),
            predefined_variables: self.predefined_variables
                && !(is_known && self.predefined_elsewhere),
            ..self.clone()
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

    #[test]
    fn what_another_extension_does_is_left_to_it_where_it_does_it() {
        let settings = Settings {
            keywords_elsewhere: true,
            ..Settings::default()
        };
        assert!(!settings.for_file(Path::new("a/.gitlab-ci.yml")).keywords);
        assert!(settings.for_file(Path::new("a/python.yml")).keywords);
        assert!(
            settings
                .for_file(Path::new("a/.gitlab-ci.yml"))
                .predefined_variables
        );
    }
}
