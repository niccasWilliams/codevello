//! Where a state is kept, to find out which stack writes the one that another reads.
//!
//! Only the settings that say where it is are kept. The others can be access keys.

use crate::hcl::{Expression, Value};

/// What a setting says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
    Known(String),
    /// With a variable in it, `*` where that stands.
    Pattern(String),
}

/// A backend, and the settings that tell one state from another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keeps {
    pub kind: String,
    settings: Vec<(String, Setting)>,
}

/// How sure it is that two mean the same state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    Maybe,
    Sure,
}

/// The settings that say where a state is, the one that names it first.
fn telling(kind: &str) -> &'static [&'static str] {
    match kind {
        "azurerm" => &["key", "container_name", "storage_account_name"],
        "s3" | "oss" | "cos" => &["key", "bucket"],
        "gcs" => &["prefix", "bucket"],
        "http" => &["address"],
        "local" | "consul" => &["path"],
        "remote" => &["name", "organization", "hostname"],
        "kubernetes" => &["secret_suffix", "namespace"],
        "pg" => &["schema_name"],
        _ => &["key"],
    }
}

/// `*` for everything between `${` and `}`.
fn pattern(template: &str) -> String {
    let mut pattern = String::new();
    let mut rest = template;
    while let Some(at) = rest.find("${") {
        pattern.push_str(&rest[..at]);
        pattern.push('*');
        let mut depth = 0usize;
        let end = rest[at..].char_indices().find(|(_, c)| {
            match c {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                _ => return false,
            }
            depth == 0
        });
        rest = end.map_or("", |(end, _)| &rest[at + end + 1..]);
    }
    pattern + rest
}

/// An address without the name and password before its host, which say nothing about the place.
fn without_user(text: &str) -> String {
    let Some((scheme, rest)) = text.split_once("://") else {
        return text.to_owned();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit('@').next().unwrap_or(host);
    format!("{scheme}://{host}{path}")
}

/// Whether `text` fits a pattern in which `*` stands for anything.
pub(crate) fn fits(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let Some(last) = parts.next_back() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

impl Keeps {
    pub(crate) fn new<'a>(
        kind: &str,
        settings: impl Iterator<Item = (&'a str, &'a Expression)>,
    ) -> Self {
        let mut keeps = Self {
            kind: kind.to_owned(),
            settings: Vec::new(),
        };
        for (name, value) in settings {
            // `workspaces = { name = … }` of the backend `remote`.
            if name == "workspaces" {
                if let Some(name) = value.entry("name") {
                    keeps.add("name", name);
                }
            }
            keeps.add(name, value);
        }
        keeps
    }

    fn add(&mut self, name: &str, value: &Expression) {
        if !telling(&self.kind).contains(&name) {
            return;
        }
        let setting = match &value.value {
            Value::Text(text) => Setting::Known(without_user(text)),
            Value::Template(text) => Setting::Pattern(pattern(&without_user(text))),
            _ => Setting::Pattern("*".to_owned()),
        };
        self.settings.retain(|(known, _)| known != name);
        self.settings.push((name.to_owned(), setting));
    }

    fn get(&self, name: &str) -> Option<&Setting> {
        let mut settings = self.settings.iter();
        settings.find(|(known, _)| known == name).map(|(_, v)| v)
    }

    /// The same with the settings of a file for `-backend-config`, which win.
    pub(crate) fn with<'a>(
        &self,
        settings: impl Iterator<Item = (&'a str, &'a Expression)>,
    ) -> Self {
        let mut keeps = self.clone();
        for (name, value) in settings {
            keeps.add(name, value);
        }
        keeps
    }

    /// What the state is called, with `*` for a variable. Of an address on a GitLab server only
    /// the name behind it.
    pub fn name(&self) -> Option<&str> {
        let (Setting::Known(text) | Setting::Pattern(text)) =
            self.get(telling(&self.kind).first()?)?;
        let short = text.rsplit("/terraform/state/").next().unwrap_or(text);
        Some(short.split('?').next().unwrap_or(short)).filter(|name| *name != "*")
    }

    /// The project whose states GitLab keeps at this address, with its host, as far as it is named
    /// by its path. An id says nothing without asking.
    pub fn gitlab_project(&self) -> Option<(String, String)> {
        let (Setting::Known(address) | Setting::Pattern(address)) = self.get("address")?;
        let (before, rest) = address.split_once("/projects/")?;
        let (project, _) = rest.split_once("/terraform/state/")?;
        let host = before.split_once("://")?.1.split('/').next()?;
        let host = host.rsplit('@').next()?.to_ascii_lowercase();
        let path = project.replace("%2F", "/").replace("%2f", "/");
        (path.contains('/') && !path.contains('*')).then_some((host, path))
    }

    /// Whether both mean the same state, as far as it is written.
    pub fn matches(&self, other: &Self) -> Option<Match> {
        if self.kind != other.kind || self.kind == "local" {
            return None;
        }
        let mut sure = Match::Sure;
        for (place, name) in telling(&self.kind).iter().enumerate() {
            let is_same = match (self.get(name), other.get(name)) {
                (Some(Setting::Known(one)), Some(Setting::Known(two))) => one == two,
                (Some(Setting::Known(one)), Some(Setting::Pattern(two)))
                | (Some(Setting::Pattern(two)), Some(Setting::Known(one))) => {
                    sure = Match::Maybe;
                    // The name itself has to say something, not only that there is one.
                    fits(two, one) && (place > 0 || says_enough(two))
                }
                (Some(Setting::Pattern(one)), Some(Setting::Pattern(two))) => {
                    sure = Match::Maybe;
                    place > 0 || one == two && says_enough(one)
                }
                // The public server is meant where none is named, and that is not worth a doubt.
                _ if *name == "hostname" => true,
                _ => {
                    sure = Match::Maybe;
                    place > 0
                }
            };
            if !is_same {
                return None;
            }
        }
        Some(sure)
    }
}

fn says_enough(pattern: &str) -> bool {
    let bare = pattern.replace(".tfstate", "");
    bare.chars().filter(|c| c.is_alphanumeric()).count() >= 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hcl::parse;

    fn keeps(kind: &str, text: &str) -> Keeps {
        let document = parse(text);
        let settings = document.body.attributes.iter();
        Keeps::new(kind, settings.map(|one| (one.name.as_str(), &one.value)))
    }

    #[test]
    fn two_states_are_the_same_only_as_far_as_it_is_written() {
        let full = "key = \"net/prod.tfstate\"\ncontainer_name = \"state\"\nstorage_account_name = \"shop\"\naccess_key = \"hidden\"";
        let own = keeps("azurerm", full);
        assert_eq!(own.matches(&own), Some(Match::Sure));
        assert_eq!(own.name(), Some("net/prod.tfstate"));
        assert!(!format!("{own:?}").contains("hidden"));
        for (text, expected) in [
            ("key = \"net/prod.tfstate\"", Some(Match::Maybe)),
            ("key = \"net/${var.env}.tfstate\"", Some(Match::Maybe)),
            ("key = \"${var.env}.tfstate\"", None),
            ("key = var.key", None),
            ("key = \"app/prod.tfstate\"", None),
            (
                "key = \"net/prod.tfstate\"\nstorage_account_name = \"other\"",
                None,
            ),
            ("", None),
        ] {
            assert_eq!(own.matches(&keeps("azurerm", text)), expected, "{text}");
        }
        assert_eq!(own.matches(&keeps("s3", full)), None);
    }

    #[test]
    fn a_state_on_gitlab_is_called_by_its_name() {
        let address = "address = \"https://git.example.com/api/v4/projects/7/terraform/state/net-${local.x[\"}\"]}-x\"";
        assert!(keeps("http", address)
            .name()
            .is_some_and(|name| name.starts_with("net-*")));
        assert!(fits("a*c*e", "abcde") && !fits("a*c*e", "abde") && fits("*", ""));
        assert!(!fits("ab*b", "ab") && fits("x", "x") && !fits("x", "xy"));
    }
}
