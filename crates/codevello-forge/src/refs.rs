//! Branches and tags with what protects them.

use crate::client::{Client, STEADY};
use crate::error::{optional, ForgeError};
use crate::field::{flag, list, number, text};
use serde::Serialize;
use serde_json::Value;

const MAX_REFS: usize = 500;
const MAX_RULES: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProtectedRefs {
    pub branches: Vec<BranchRef>,
    pub tags: Vec<TagRef>,
    /// What could not be seen, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchRef {
    pub name: String,
    pub protected: bool,
    /// Who may push, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub push: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge: Option<String>,
    pub force_push: bool,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TagRef {
    pub name: String,
    pub commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    pub protected: bool,
    pub release: bool,
}

/// Whether the rule `pattern` covers `name`. GitLab knows only the wildcard `*`.
pub(crate) fn covers(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

/// Who is let in by the levels at `at` of the rules, in words: `Maintainers, Release team`.
pub(crate) fn who(rules: &[&Value], at: &str) -> String {
    let mut names: Vec<String> = Vec::new();
    for level in rules.iter().flat_map(|rule| list(rule, at)) {
        let described = text(level, "/access_level_description");
        let name = described.unwrap_or_else(|| match number(level, "/access_level") {
            Some(0) => "No one".into(),
            Some(30) => "Developers + Maintainers".into(),
            Some(40) => "Maintainers".into(),
            Some(60) => "Administrators".into(),
            _ => "Someone chosen by name".into(),
        });
        if !names.contains(&name) {
            names.push(name);
        }
    }
    // Of several rules the most permissive counts.
    if names.len() > 1 {
        names.retain(|name| name != "No one");
    }
    if names.is_empty() {
        "No one".to_owned()
    } else {
        names.join(", ")
    }
}

fn branch(value: &Value, rules: Option<&[Value]>) -> Option<BranchRef> {
    let name = text(value, "/name")?;
    let protected = flag(value, "/protected");
    let rules = rules.map(|rules| {
        let covering = rules.iter();
        let covering =
            covering.filter(|rule| rule["name"].as_str().is_some_and(|p| covers(p, &name)));
        covering.collect::<Vec<_>>()
    });
    // A protection may come from a group, whose rules are not listed here for everybody.
    let known = rules.filter(|rules| !rules.is_empty());
    let (push, merge) = match &known {
        _ if !protected => (None, None),
        Some(rules) => (
            Some(who(rules, "/push_access_levels")),
            Some(who(rules, "/merge_access_levels")),
        ),
        None if flag(value, "/can_push") => (Some("You, and perhaps others".to_owned()), None),
        None => (Some("Not you".to_owned()), None),
    };
    let force_push = match &known {
        _ if !protected => true,
        Some(rules) => rules.iter().any(|rule| flag(rule, "/allow_force_push")),
        None => false,
    };
    Some(BranchRef {
        protected,
        push,
        merge,
        force_push,
        default: flag(value, "/default"),
        name,
    })
}

fn tag(value: &Value) -> Option<TagRef> {
    Some(TagRef {
        name: text(value, "/name")?,
        commit: text(value, "/commit/id").or_else(|| text(value, "/target"))?,
        created: text(value, "/created_at").or_else(|| text(value, "/commit/created_at")),
        protected: flag(value, "/protected"),
        release: value["release"].is_object(),
    })
}

impl Client {
    /// The branches, protected ones first, and the newest tags.
    pub async fn refs(&self, project: u64) -> Result<ProtectedRefs, ForgeError> {
        let branches = self.at(project, &["repository", "branches"], &[]);
        let tags = self.at(project, &["repository", "tags"], &[]);
        let rules = self.at(project, &["protected_branches"], &[]);
        let (branches, tags, rules) = tokio::join!(
            self.pages(branches, MAX_REFS, STEADY),
            self.pages(tags, MAX_REFS, STEADY),
            self.pages(rules, MAX_RULES, STEADY)
        );
        let ((branches, more_branches), (tags, more_tags)) = (branches?, tags?);
        let rules = optional(rules)?.map(|(rules, _)| rules);
        let mut unknown = Vec::new();
        if rules.is_none() {
            unknown.push(
                "GitLab does not show you who may push and merge. It says which branches are \
                 protected and whether you may push to them."
                    .to_owned(),
            );
        }
        if more_branches || more_tags {
            unknown.push(format!(
                "Only the first {MAX_REFS} branches and tags are listed."
            ));
        }
        let branches = branches.iter();
        let branches = branches.filter_map(|value| branch(value, rules.as_deref()));
        let mut branches: Vec<BranchRef> = branches.collect();
        branches.sort_by_key(|branch| (!branch.default, !branch.protected));
        Ok(ProtectedRefs {
            branches,
            tags: tags.iter().filter_map(tag).collect(),
            unknown: (!unknown.is_empty()).then(|| unknown.join(" ")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wildcards_match_as_gitlab_does() {
        let cases = [
            ("main", "main", true),
            ("main", "maintenance", false),
            ("release/*", "release/1.4", true),
            ("release/*", "releases", false),
            ("*-stable", "1-4-stable", true),
            ("v*.*", "v1.2.3", true),
            ("v*.*", "v1", false),
            ("*", "anything", true),
            ("a*b*a", "aba", true),
            ("ab*b", "ab", false),
        ];
        for (pattern, name, expected) in cases {
            assert_eq!(covers(pattern, name), expected, "{pattern} {name}");
        }
    }

    #[test]
    fn without_the_rules_only_what_is_certain_is_said() {
        let main = json!({ "name": "main", "protected": true, "can_push": false, "default": true });
        let blind = branch(&main, None).unwrap();
        assert_eq!(blind.push.as_deref(), Some("Not you"));
        assert_eq!((blind.merge, blind.force_push), (None, false));

        let rules = [json!({
            "name": "ma*",
            "push_access_levels": [{ "access_level": 0, "access_level_description": "No one" }],
            "merge_access_levels": [{ "access_level": 40, "access_level_description": "Maintainers" }],
            "allow_force_push": false,
        })];
        let seen = branch(&main, Some(&rules)).unwrap();
        assert_eq!(seen.push.as_deref(), Some("No one"));
        assert_eq!(seen.merge.as_deref(), Some("Maintainers"));
    }
}
