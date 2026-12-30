//! Every branch and tag of a project with the commit it names, as the server has them right
//! now: what a checkout is compared with.

use crate::client::{Client, Project};
use crate::error::{optional, ForgeError};
use crate::field::{flag, text};
use crate::refs::{covers, who};
use crate::replace::{protection, Protection};
use serde_json::Value;
use std::time::Duration;

/// Beyond this a list is cut. A name that is missing from a cut list counts as unknown, never
/// as absent.
const MAX_LISTED: usize = 3_000;
const MAX_RULES: usize = 300;
/// No answer kept from before counts: a push a moment ago has to show. The server is still
/// only asked whether anything changed, which costs it little.
const NOW: Duration = Duration::ZERO;

/// A branch or a tag on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    /// The commit, also for a tag with a message of its own.
    pub commit: String,
    /// The first line of that commit.
    pub title: Option<String>,
    pub date: Option<String>,
    /// `None` if nothing protects it.
    pub protection: Option<Protection>,
}

#[derive(Debug, Clone)]
pub struct Listing {
    pub branches: Vec<Listed>,
    pub tags: Vec<Listed>,
    /// The server has more branches than are listed here.
    pub more_branches: bool,
    pub more_tags: bool,
    /// `None` where GitLab does not show the rules to this user.
    branch_rules: Option<Vec<Value>>,
    tag_rules: Option<Vec<Value>>,
    project: Project,
    user: Option<u64>,
}

impl Listing {
    /// What protects a branch of this name, also one that is not there yet: a rule with a
    /// wildcard covers names nobody has used. Whether the user may push is known only for a
    /// branch that exists.
    pub fn branch_protection(&self, name: &str) -> Option<Protection> {
        let rules = self.branch_rules.as_deref()?;
        let covering = rules.iter();
        let covering =
            covering.filter(|rule| rule["name"].as_str().is_some_and(|p| covers(p, name)));
        let covering: Vec<&Value> = covering.collect();
        (!covering.is_empty()).then(|| Protection {
            who: Some(who(&covering, "/push_access_levels")),
            allowed: None,
        })
    }

    /// What protects a tag of this name, also one that is not there yet.
    pub fn tag_protection(&self, name: &str) -> Option<Protection> {
        let rules = self.tag_rules.as_deref()?;
        let found = protection(Some(rules), name, &self.project, self.user);
        found.map(|found| self.careful(found))
    }

    /// Without knowing who asks, a rule that names people cannot say no.
    fn careful(&self, mut found: Protection) -> Protection {
        if self.user.is_none() && found.allowed == Some(false) {
            found.allowed = None;
        }
        found
    }

    fn branch(&self, value: &Value) -> Option<Listed> {
        let name = text(value, "/name")?;
        let protection = flag(value, "/protected").then(|| Protection {
            who: self.branch_protection(&name).and_then(|rule| rule.who),
            // GitLab says this for whoever asks.
            allowed: value.pointer("/can_push").and_then(Value::as_bool),
        });
        Some(Listed {
            commit: text(value, "/commit/id")?,
            title: text(value, "/commit/title"),
            date: text(value, "/commit/committed_date"),
            protection,
            name,
        })
    }

    fn tag(&self, value: &Value) -> Option<Listed> {
        let name = text(value, "/name")?;
        let by_rule = self.tag_protection(&name);
        let unseen = || Protection {
            who: None,
            allowed: None,
        };
        Some(Listed {
            commit: text(value, "/commit/id").or_else(|| text(value, "/target"))?,
            title: text(value, "/commit/title"),
            date: text(value, "/commit/committed_date")
                .or_else(|| text(value, "/commit/created_at")),
            protection: by_rule.or_else(|| flag(value, "/protected").then(unseen)),
            name,
        })
    }
}

impl Client {
    /// All branches and tags of `project`, asked now and not taken from an answer kept before.
    /// `user` is the id of whoever the token belongs to.
    pub async fn listing(
        &self,
        project: &Project,
        user: Option<u64>,
    ) -> Result<Listing, ForgeError> {
        let id = project.id;
        let branches = self.at(id, &["repository", "branches"], &[]);
        let tags = self.at(id, &["repository", "tags"], &[]);
        let branch_rules = self.at(id, &["protected_branches"], &[]);
        let tag_rules = self.at(id, &["protected_tags"], &[]);
        let (branches, tags, branch_rules, tag_rules) = tokio::join!(
            self.pages(branches, MAX_LISTED, NOW),
            self.pages(tags, MAX_LISTED, NOW),
            self.pages(branch_rules, MAX_RULES, NOW),
            self.pages(tag_rules, MAX_RULES, NOW)
        );
        let ((branches, more_branches), (tags, more_tags)) = (branches?, tags?);
        let mut listing = Listing {
            branches: Vec::new(),
            tags: Vec::new(),
            more_branches,
            more_tags,
            branch_rules: optional(branch_rules)?.map(|(rules, _)| rules),
            tag_rules: optional(tag_rules)?.map(|(rules, _)| rules),
            project: project.clone(),
            user,
        };
        listing.branches = (branches.iter())
            .filter_map(|one| listing.branch(one))
            .collect();
        listing.tags = tags.iter().filter_map(|one| listing.tag(one)).collect();
        Ok(listing)
    }
}
