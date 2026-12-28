//! One job: what it is, where it deploys to, and starting or stopping it.

use crate::client::{Client, LIVE, STEADY};
use crate::error::{optional, ForgeError};
use crate::field::{flag, list, number, text};
use crate::pipelines::RunState;
use regex::Regex;
use reqwest::Method;
use serde_json::Value;
use std::sync::LazyLock;

const MAX_DEPLOYMENTS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: u64,
    pub name: String,
    pub stage: String,
    pub state: RunState,
    pub reference: String,
    pub commit: String,
    pub pipeline: Option<u64>,
    /// As GitLab names it: `script_failure`.
    pub failure: Option<String>,
    pub tags: Vec<String>,
    pub archived: bool,
    pub url: String,
}

/// Where a job deploys to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub name: String,
    pub production: bool,
}

/// Whether a name is that of the place real users are.
pub fn sounds_like_production(name: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[^a-z])(?:prod|prd|production|live)(?:[^a-z]|$)")
            .expect("the pattern is valid")
    });
    // `pre-prod` and `non-production` are what comes before it.
    let name = name.to_ascii_lowercase();
    let name = ["pre-", "pre_", "non-", "non_", "not-"]
        .iter()
        .fold(name, |name, before| name.replace(before, "pre"));
    NAMES.is_match(&name)
}

impl Client {
    pub async fn job(&self, project: u64, id: u64) -> Result<Job, ForgeError> {
        self.read_job(project, id, false).await
    }

    pub async fn job_now(&self, project: u64, id: u64) -> Result<Job, ForgeError> {
        self.read_job(project, id, true).await
    }

    async fn read_job(&self, project: u64, id: u64, now: bool) -> Result<Job, ForgeError> {
        let url = self.at(project, &["jobs", &id.to_string()], &[]);
        let job = if now {
            self.get_now(url).await?
        } else {
            self.get(url, LIVE).await?
        };
        let tags = list(&job, "/tag_list").filter_map(Value::as_str);
        Ok(Job {
            id,
            name: text(&job, "/name").unwrap_or_default(),
            stage: text(&job, "/stage").unwrap_or_default(),
            state: RunState::of(&job),
            reference: text(&job, "/ref").unwrap_or_default(),
            commit: text(&job, "/commit/id").unwrap_or_default(),
            pipeline: number(&job, "/pipeline/id"),
            failure: text(&job, "/failure_reason"),
            tags: tags.map(str::to_owned).collect(),
            archived: flag(&job, "/archived"),
            url: text(&job, "/web_url").unwrap_or_default(),
        })
    }

    /// The environment of a job. A job does not name it, but its deployment does, or that of an
    /// earlier job of the same name. `None` if there is none or it cannot be seen.
    pub async fn environment_of(
        &self,
        project: u64,
        job: &Job,
    ) -> Result<Option<Environment>, ForgeError> {
        let url = self.at(project, &["deployments"], &[("sort", "desc")]);
        let deployments = self.pages(url, MAX_DEPLOYMENTS, LIVE).await;
        let Some((deployments, _)) = optional(deployments)? else {
            return Ok(None);
        };
        let own = deployments
            .iter()
            .find(|one| number(one, "/deployable/id") == Some(job.id));
        let same = || {
            let named =
                |one: &&Value| one.pointer("/deployable/name") == Some(&job.name.clone().into());
            deployments.iter().find(named)
        };
        let Some(name) = own
            .or_else(same)
            .and_then(|one| text(one, "/environment/name"))
        else {
            return Ok(None);
        };
        let known = self.at(project, &["environments"], &[("name", &name)]);
        let known = optional(self.get(known, STEADY).await)?;
        let tier = known.and_then(|known| text(&known, "/0/tier"));
        // The tier is guessed by GitLab from the name if nobody set it, so either is enough.
        let production = tier.as_deref() == Some("production") || sounds_like_production(&name);
        Ok(Some(Environment { name, production }))
    }

    /// Runs a finished job again. Answers with the new job.
    pub async fn retry_job(&self, project: u64, id: u64) -> Result<(u64, String), ForgeError> {
        self.start(project, id, "retry").await
    }

    /// Starts a job that waits for a click.
    pub async fn play_job(&self, project: u64, id: u64) -> Result<(u64, String), ForgeError> {
        self.start(project, id, "play").await
    }

    async fn start(&self, project: u64, id: u64, how: &str) -> Result<(u64, String), ForgeError> {
        let url = self.at(project, &["jobs", &id.to_string(), how], &[]);
        let started = self.change(Method::POST, url, None).await?;
        let new = number(&started, "/id").unwrap_or(id);
        Ok((new, text(&started, "/web_url").unwrap_or_default()))
    }

    /// Asks to cancel what still runs in a pipeline. GitLab says yes whatever its state is, so
    /// the state afterwards is what counts.
    pub async fn cancel_pipeline(&self, project: u64, id: u64) -> Result<RunState, ForgeError> {
        let number = id.to_string();
        let url = self.at(project, &["pipelines", &number, "cancel"], &[]);
        let answer = self.change(Method::POST, url, None).await?;
        let after = self.at(project, &["pipelines", &number], &[]);
        let after = self.get_now(after).await;
        Ok(after.map_or_else(|_| RunState::of(&answer), |after| RunState::of(&after)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_is_recognised_by_its_usual_names() {
        for name in [
            "production",
            "prod",
            "eu/prod-1",
            "PRD",
            "deploy:live",
            "deploy_prod",
        ] {
            assert!(sounds_like_production(name), "{name}");
        }
        for name in [
            "product-api",
            "staging",
            "pre-prod",
            "non-production",
            "delivery",
            "test",
        ] {
            assert!(!sounds_like_production(name), "{name}");
        }
    }
}
