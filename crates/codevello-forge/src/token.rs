//! What a token may do, so that the user can decide what to grant.

use crate::client::{Client, STEADY};
use crate::error::ForgeError;
use crate::field::{list, text};
use codevello_core::UtcTime;
use serde::Serialize;
use serde_json::Value;

/// How long before its end a token is worth a word.
const SOON_SECONDS: i64 = 7 * 24 * 60 * 60;

pub const READ: &str = "read_api";
pub const WRITE: &str = "api";

/// Something that can be done, what it needs and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Feature {
    pub id: &'static str,
    pub name: &'static str,
    pub why: &'static str,
    pub scope: &'static str,
    pub available: bool,
}

struct Need {
    id: &'static str,
    name: &'static str,
    why: &'static str,
    scope: &'static str,
    /// The permissions of a fine-grained token, which GitLab has since 18.10.
    permissions: &'static [&'static str],
}

const NEEDS: [Need; 7] = [
    Need {
        id: "pipelines",
        name: "See pipelines and jobs",
        why: "Reads their state, so that you see here what runs and what failed.",
        scope: READ,
        permissions: &["read_pipeline", "read_job"],
    },
    Need {
        id: "logs",
        name: "Read job logs",
        why: "Fetches the log of a job and shows the lines that matter.",
        scope: READ,
        permissions: &["read_job"],
    },
    Need {
        id: "refs",
        name: "See protected branches and tags",
        why: "Warns before a push or a tag that GitLab would refuse.",
        scope: READ,
        permissions: &["read_branch", "read_repository_tag"],
    },
    Need {
        id: "mergeRequests",
        name: "See merge requests",
        why: "Shows what is open, and finds one that exists before another is created.",
        scope: READ,
        permissions: &["read_merge_request"],
    },
    Need {
        id: "runJobs",
        name: "Retry, run and cancel jobs",
        why: "Starts or stops something on the server. GitLab has no smaller scope for that.",
        scope: WRITE,
        permissions: &["run_job", "update_pipeline"],
    },
    Need {
        id: "createMergeRequest",
        name: "Create merge requests",
        why: "Writes to the project. Without it the page of GitLab does the same.",
        scope: WRITE,
        permissions: &["create_merge_request"],
    },
    Need {
        id: "replaceVersion",
        name: "Replace a published version",
        why: "Deletes a package and moves its tag, for emergencies. Best left out until needed.",
        scope: WRITE,
        permissions: &[
            "delete_package",
            "delete_repository_tag",
            "create_repository_tag",
        ],
    },
];

/// The features of no token at all, to choose from before signing in.
pub fn features_without_token() -> Vec<Feature> {
    features(|_| false)
}

fn features(available: impl Fn(&Need) -> bool) -> Vec<Feature> {
    let feature = |need: &Need| Feature {
        id: need.id,
        name: need.name,
        why: need.why,
        scope: need.scope,
        available: available(need),
    };
    NEEDS.iter().map(feature).collect()
}

/// Who a token belongs to and what it may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIn {
    pub user: Option<String>,
    pub user_id: Option<u64>,
    /// The last day, as `2027-01-31`.
    pub expires: Option<String>,
    pub features: Vec<Feature>,
    /// What the user should know about it.
    pub notice: Option<String>,
}

impl SignIn {
    /// Whether everything can be done with it.
    pub fn is_complete(&self) -> bool {
        self.features.iter().all(|feature| feature.available)
    }
}

impl Client {
    /// Asks the server about the token. Fails if the server does not accept it.
    pub async fn sign_in(&self) -> Result<SignIn, ForgeError> {
        let about = ["personal_access_tokens", "self"];
        let about = self.get(self.address.api(&about, &[]), STEADY).await;
        let about = match about {
            Ok(about) => Some(about),
            // A fine-grained token may be good and still not allowed to look at itself.
            Err(ForgeError::Forbidden { .. } | ForgeError::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
        let user = self.get(self.address.api(&["user"], &[]), STEADY).await;
        let user = match user {
            Ok(user) => Some(user),
            Err(ForgeError::Forbidden { .. }) => None,
            Err(error) => return Err(error),
        };
        let user_id = user.as_ref().and_then(|user| user["id"].as_u64());
        let owner = about.as_ref().and_then(|about| about["user_id"].as_u64());
        let expires = about.as_ref().and_then(|about| text(about, "/expires_at"));
        let (features, notice) = match &about {
            Some(about) => (granted(about), expiry_notice(expires.as_deref())),
            None => (
                features(|_| true),
                Some(
                    "GitLab does not say what this token may do. If something is missing, it is \
                     named when you need it."
                        .to_owned(),
                ),
            ),
        };
        Ok(SignIn {
            user: user.as_ref().and_then(|user| text(user, "/username")),
            user_id: user_id.or(owner),
            expires,
            features,
            notice,
        })
    }
}

fn granted(about: &Value) -> Vec<Feature> {
    let scopes: Vec<&str> = list(about, "/scopes").filter_map(Value::as_str).collect();
    let fine: Vec<&str> = list(about, "/granular_scopes")
        .flat_map(|scope| list(scope, "/permissions"))
        .filter_map(Value::as_str)
        .collect();
    features(|need| {
        let by_scope = scopes.contains(&WRITE) || (need.scope == READ && scopes.contains(&READ));
        by_scope || need.permissions.iter().all(|one| fine.contains(one))
    })
}

fn expiry_notice(expires: Option<&str>) -> Option<String> {
    let expires = expires?;
    let limit = UtcTime::in_seconds(SOON_SECONDS).to_string();
    // Both are written year first, so they compare as text.
    (expires < limit.as_str())
        .then(|| format!("The token expires on {expires}. Create a new one before that."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn available(about: &Value) -> Vec<&'static str> {
        let granted = granted(about).into_iter();
        granted
            .filter(|one| one.available)
            .map(|one| one.id)
            .collect()
    }

    #[test]
    fn features_follow_the_scopes() {
        let reading = ["pipelines", "logs", "refs", "mergeRequests"];
        assert_eq!(available(&json!({ "scopes": ["read_api"] })), reading);
        assert_eq!(available(&json!({ "scopes": ["api"] })).len(), NEEDS.len());
        assert_eq!(available(&json!({ "scopes": ["read_user"] })), [""; 0]);
        let fine = json!({ "scopes": [], "granular_scopes": [
            { "access": "selected_memberships", "permissions": ["read_job"] },
            { "access": "selected_memberships", "permissions": ["read_pipeline"] },
        ] });
        assert_eq!(available(&fine), ["pipelines", "logs"]);
    }

    #[test]
    fn a_token_that_ends_soon_is_worth_a_word() {
        assert!(expiry_notice(Some("2020-01-01")).is_some());
        assert_eq!(expiry_notice(Some("2999-01-01")), None);
        assert_eq!(expiry_notice(None), None);
    }
}
