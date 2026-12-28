//! Merge requests: the open ones, and a new one.

use crate::client::{Client, LIVE};
use crate::error::{optional, ForgeError};
use crate::field::{flag, list, number, text};
use crate::pipelines::RunState;
use reqwest::Method;
use serde::Serialize;
use serde_json::{json, Value};

const MAX_OPEN: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MergeRequest {
    pub number: u64,
    pub title: String,
    pub from: String,
    pub to: String,
    pub draft: bool,
    pub mine: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<RunState>,
    pub conflicts: bool,
    pub url: String,
}

/// A merge request that is open already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Existing {
    pub number: u64,
    pub to: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMergeRequest {
    pub from: String,
    pub to: String,
    pub title: String,
    pub description: Option<String>,
    pub remove_branch: bool,
    /// `None` leaves it to the project.
    pub squash: Option<bool>,
}

fn is_mine(value: &Value, user: Option<u64>) -> bool {
    let id = |person: &Value| number(person, "/id");
    user.is_some()
        && (id(&value["author"]) == user || list(value, "/assignees").any(|one| id(one) == user))
}

impl Client {
    /// The open merge requests, those of `user` first.
    pub async fn merge_requests(
        &self,
        project: u64,
        user: Option<u64>,
    ) -> Result<Vec<MergeRequest>, ForgeError> {
        let open = [("state", "opened"), ("order_by", "updated_at")];
        let open = self.at(project, &["merge_requests"], &open);
        // The list does not name the pipelines; the newest ones are found by their commit.
        let runs = self.at(project, &["pipelines"], &[("per_page", "100")]);
        let merged = [("source", "merge_request_event"), ("per_page", "100")];
        let merged = self.at(project, &["pipelines"], &merged);
        let (open, runs, merged) = tokio::join!(
            self.pages(open, MAX_OPEN, LIVE),
            self.pages(runs, MAX_OPEN, LIVE),
            self.pages(merged, MAX_OPEN, LIVE)
        );
        let mut runs = optional(runs)?.map(|(runs, _)| runs).unwrap_or_default();
        runs.extend(optional(merged)?.map(|(runs, _)| runs).unwrap_or_default());
        let request = |value: &Value| {
            let commit = value["sha"].as_str();
            let of_commit = |run: &&Value| commit.is_some() && run["sha"].as_str() == commit;
            let run = runs.iter().filter(of_commit);
            let run = run.max_by_key(|run| number(run, "/id"));
            Some(MergeRequest {
                number: number(value, "/iid")?,
                title: text(value, "/title").unwrap_or_default(),
                from: text(value, "/source_branch").unwrap_or_default(),
                to: text(value, "/target_branch").unwrap_or_default(),
                draft: flag(value, "/draft"),
                mine: is_mine(value, user),
                pipeline: run.map(RunState::of),
                conflicts: flag(value, "/has_conflicts"),
                url: text(value, "/web_url").unwrap_or_default(),
            })
        };
        let mut requests: Vec<MergeRequest> = open?.0.iter().filter_map(request).collect();
        requests.sort_by_key(|request| !request.mine);
        Ok(requests)
    }

    /// The open merge requests from the branch `from` of this project.
    pub async fn open_from(&self, project: u64, from: &str) -> Result<Vec<Existing>, ForgeError> {
        let query = [
            ("state", "opened"),
            ("source_branch", from),
            ("per_page", "100"),
        ];
        let url = self.at(project, &["merge_requests"], &query);
        let found = self.get_now(url).await?;
        // A fork may have a branch of the same name.
        let own = |value: &&Value| {
            number(value, "/source_project_id").is_none_or(|source| source == project)
        };
        let existing = |value: &Value| {
            Some(Existing {
                number: number(value, "/iid")?,
                to: text(value, "/target_branch")?,
                url: text(value, "/web_url").unwrap_or_default(),
            })
        };
        let found = list(&found, "").filter(own);
        Ok(found.filter_map(existing).collect())
    }

    /// Head commit, its title and whether it is protected; `None` without such a branch.
    pub async fn branch_head(
        &self,
        project: u64,
        name: &str,
    ) -> Result<Option<(String, String, bool)>, ForgeError> {
        let url = self.at(project, &["repository", "branches", name], &[]);
        match self.get_now(url).await {
            Ok(branch) => Ok(text(&branch, "/commit/id").map(|commit| {
                let title = text(&branch, "/commit/title").unwrap_or_default();
                (commit, title, flag(&branch, "/protected"))
            })),
            Err(ForgeError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn create_merge_request(
        &self,
        project: u64,
        wanted: &NewMergeRequest,
    ) -> Result<Existing, ForgeError> {
        let mut body = json!({
            "source_branch": wanted.from,
            "target_branch": wanted.to,
            "title": wanted.title,
            "remove_source_branch": wanted.remove_branch,
        });
        if let Some(description) = &wanted.description {
            body["description"] = json!(description);
        }
        if let Some(squash) = wanted.squash {
            body["squash"] = json!(squash);
        }
        let url = self.at(project, &["merge_requests"], &[]);
        let made = self.change(Method::POST, url, Some(&body)).await?;
        Ok(Existing {
            number: number(&made, "/iid").unwrap_or_default(),
            to: wanted.to.clone(),
            url: text(&made, "/web_url").unwrap_or_default(),
        })
    }
}
