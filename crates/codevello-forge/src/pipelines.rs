//! Pipelines and their jobs, as they run.

use crate::client::{Client, LIVE, STEADY};
use crate::error::{optional, ForgeError};
use crate::field::{flag, list, number, seconds, text};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::Ordering;

const DEFAULT_RUNS: usize = 20;
const MAX_RUNS: usize = 100;
/// Jobs of one pipeline with all their attempts.
const MAX_JOBS: usize = 2_000;
const MAX_DOWNSTREAM: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunState {
    Created,
    Waiting,
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    Skipped,
    Manual,
}

impl RunState {
    pub(crate) fn read(status: &str) -> Self {
        match status {
            "waiting_for_resource" | "waiting_for_callback" | "scheduled" => Self::Waiting,
            "pending" | "preparing" => Self::Pending,
            // While it is being cancelled, `after_script` still runs.
            "running" | "canceling" => Self::Running,
            "success" => Self::Success,
            "failed" => Self::Failed,
            "canceled" => Self::Canceled,
            "skipped" => Self::Skipped,
            "manual" => Self::Manual,
            _ => Self::Created,
        }
    }

    pub(crate) fn of(value: &Value) -> Self {
        Self::read(value["status"].as_str().unwrap_or_default())
    }

    /// Nothing more happens unless somebody does something.
    pub fn is_over(self) -> bool {
        matches!(
            self,
            Self::Success | Self::Failed | Self::Canceled | Self::Skipped
        )
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Waiting => "waiting",
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Success => "successful",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Skipped => "skipped",
            Self::Manual => "waiting for a click",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PipelineRun {
    pub id: u64,
    pub state: RunState,
    #[serde(rename = "ref")]
    pub reference: String,
    pub tag: bool,
    pub commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub created: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    pub url: String,
    /// What started it, as GitLab names it: `push`, `web`, `schedule`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Who started it. GitLab says so only for a single pipeline, not in a list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PipelineDetail {
    #[serde(flatten)]
    pub run: PipelineRun,
    pub stages: Vec<Stage>,
    pub downstream: Vec<Downstream>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stage {
    pub name: String,
    pub jobs: Vec<JobRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Downstream {
    #[serde(flatten)]
    pub run: PipelineRun,
    pub project: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRun {
    pub id: u64,
    pub name: String,
    pub state: RunState,
    pub allow_failure: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    /// When it began to run, for a job that still does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// Why it has not run, as far as the other jobs of the pipeline tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    pub artifacts: Vec<String>,
    pub url: String,
}

pub(crate) fn run(value: &Value) -> Option<PipelineRun> {
    Some(PipelineRun {
        id: number(value, "/id")?,
        state: RunState::of(value),
        reference: text(value, "/ref").unwrap_or_default(),
        tag: flag(value, "/tag"),
        commit: text(value, "/sha").unwrap_or_default(),
        title: text(value, "/name"),
        created: text(value, "/created_at").unwrap_or_default(),
        seconds: seconds(value, "/duration"),
        url: text(value, "/web_url").unwrap_or_default(),
        source: text(value, "/source"),
        by: text(value, "/user/name").or_else(|| text(value, "/user/username")),
    })
}

fn job(value: &Value) -> Option<JobRun> {
    let state = RunState::of(value);
    let runner = text(value, "/runner/description").or_else(|| text(value, "/runner/name"));
    let artifacts = list(value, "/artifacts");
    let artifacts = artifacts.filter(|one| one["file_type"] != "trace");
    let reason = text(value, "/failure_reason");
    Some(JobRun {
        id: number(value, "/id")?,
        name: text(value, "/name")?,
        state,
        allow_failure: flag(value, "/allow_failure"),
        seconds: seconds(value, "/duration"),
        started: text(value, "/started_at").filter(|_| state == RunState::Running),
        failure: reason
            .filter(|_| state == RunState::Failed)
            .map(|reason| failure_text(&reason)),
        why: None,
        runner,
        artifacts: artifacts.filter_map(|one| text(one, "/filename")).collect(),
        url: text(value, "/web_url").unwrap_or_default(),
    })
}

/// The reasons GitLab documents for `retry:when`, in words. An unknown one stays as it is.
pub(crate) fn failure_text(reason: &str) -> String {
    let text = match reason {
        "script_failure" => "A command in the script failed.",
        "api_failure" => "GitLab had a problem of its own.",
        "stuck_or_timeout_failure" => "The job was stuck, or took too long.",
        "stuck_pending_no_matching_runners" => "No runner fits the tags of this job.",
        "stuck_pending_with_matching_runners" => "No runner had time for this job.",
        "no_updates_running" => "The runner was not heard of for too long.",
        "runner_system_failure" => "The runner could not set up the job.",
        "runner_configuration_error" => "The image or the configuration of the runner is wrong.",
        "runner_external_dependency_failure" => {
            "The runner could not reach something it needs, such as the registry."
        }
        "runner_interrupted" => "The runner was stopped while the job ran.",
        "runner_unsupported" => "The runner is too old for this job.",
        "job_execution_timeout" | "server_timeout_running" => "The job took longer than allowed.",
        "missing_dependency_failure" => "Artifacts of an earlier job are missing.",
        "unmet_prerequisites" => "Something the job needs could not be prepared.",
        "archived_failure" => "The job is too old to run again.",
        "unknown_failure" => "It failed, and GitLab does not say why.",
        other => return format!("GitLab says: {}.", other.replace('_', " ")),
    };
    text.to_owned()
}

/// The jobs by stage. GitLab does not name the order of the stages, but creates the jobs in it,
/// so the first attempt of each job tells. Of several attempts the last one counts.
fn stages(jobs: &[Value]) -> Vec<Stage> {
    struct Attempts<'a> {
        first: u64,
        last: u64,
        job: &'a Value,
    }
    let mut by_name: HashMap<(&str, &str), Attempts> = HashMap::new();
    for job in jobs {
        let (Some(id), Some(name)) = (number(job, "/id"), job["name"].as_str()) else {
            continue;
        };
        let stage = job["stage"].as_str().unwrap_or("test");
        let known = by_name.entry((stage, name)).or_insert(Attempts {
            first: id,
            last: id,
            job,
        });
        known.first = known.first.min(id);
        if id > known.last {
            (known.last, known.job) = (id, job);
        }
    }
    let mut ordered: BTreeMap<u64, (&str, &Value)> = BTreeMap::new();
    for ((stage, _), attempts) in &by_name {
        ordered.insert(attempts.first, (stage, attempts.job));
    }
    let mut stages: Vec<Stage> = Vec::new();
    for (stage, value) in ordered.into_values() {
        let Some(job) = job(value) else { continue };
        match stages.iter_mut().find(|known| known.name == stage) {
            Some(known) => known.jobs.push(job),
            None => stages.push(Stage {
                name: stage.to_owned(),
                jobs: vec![job],
            }),
        }
    }
    explain(&mut stages);
    stages
}

/// Says of every job that has not run why that is, from the jobs of the stages before it. With
/// `needs` a job may wait for less than a whole stage, so this names what is in its way at
/// most, never something that is not.
fn explain(stages: &mut [Stage]) {
    for at in 0..stages.len() {
        let (before, rest) = stages.split_at_mut(at);
        let earlier = || before.iter().flat_map(|stage| &stage.jobs);
        let stops = |job: &&JobRun| !job.allow_failure;
        let in_state = |state: RunState| {
            let names = earlier().filter(|job| job.state == state).filter(stops);
            let names: Vec<&str> = names.map(|job| job.name.as_str()).collect();
            (!names.is_empty()).then(|| names.join(", "))
        };
        let at_work = |stage: &&Stage| {
            let moves = |job: &JobRun| !job.state.is_over() && job.state != RunState::Manual;
            stage.jobs.iter().any(moves)
        };
        let failed = in_state(RunState::Failed);
        let waits_for_click = in_state(RunState::Manual);
        let canceled = earlier().any(|job| job.state == RunState::Canceled);
        let going = before.iter().rev().find(at_work).map(|stage| &stage.name);
        for job in &mut rest[0].jobs {
            job.why = match job.state {
                RunState::Manual => Some("Waits for somebody to start it.".to_owned()),
                RunState::Pending => Some("Waits for a runner.".to_owned()),
                RunState::Waiting => Some(
                    "Waits for its time, or for something only one job may use at once.".to_owned(),
                ),
                RunState::Skipped => match (&failed, canceled) {
                    (Some(names), _) => {
                        Some(format!("Skipped after a failure before it: {names}."))
                    }
                    (None, true) => {
                        Some("Skipped: the pipeline was canceled before it.".to_owned())
                    }
                    (None, false) => None,
                },
                RunState::Created => match (&waits_for_click, going) {
                    (Some(names), _) => Some(format!("Waits for {names} to be started by hand.")),
                    (None, Some(stage)) => Some(format!("Waits for the stage {stage}.")),
                    (None, None) => None,
                },
                _ => None,
            };
        }
    }
}

/// `group/project` from the address of a pipeline: `https://host/group/project/-/pipelines/5`.
pub(crate) fn project_of(address: &str, server_path: &str) -> String {
    let path = url::Url::parse(address).map(|url| url.path().to_owned());
    let path = path.unwrap_or_default();
    let before = path.split("/-/").next().unwrap_or_default();
    let before = before.split("/pipelines/").next().unwrap_or_default();
    let before = before.trim_matches('/');
    let below = before.strip_prefix(server_path).unwrap_or(before);
    below.trim_matches('/').to_owned()
}

impl Client {
    /// The newest pipelines of a project, of one branch or tag if `reference` names it.
    pub async fn pipelines(
        &self,
        project: u64,
        reference: Option<&str>,
        limit: Option<usize>,
    ) -> Result<Vec<PipelineRun>, ForgeError> {
        let limit = limit.unwrap_or(DEFAULT_RUNS).clamp(1, MAX_RUNS);
        let count = limit.to_string();
        let mut query = vec![("per_page", count.as_str())];
        query.extend(reference.map(|reference| ("ref", reference)));
        let url = self.at(project, &["pipelines"], &query);
        // The list names neither the title of the commit nor whether a ref is a tag.
        let (listed, tags, titles) = tokio::join!(
            self.pages(url, limit, LIVE),
            self.newest_tags(project),
            self.titles(project)
        );
        let (tags, titles) = (optional(tags)?, optional(titles)?);
        let (tags, titles) = (tags.unwrap_or_default(), titles.unwrap_or_default());
        let (listed, _) = listed?;
        let mut runs: Vec<PipelineRun> = listed.iter().filter_map(run).collect();
        for run in &mut runs {
            run.tag |= tags.contains(&(run.reference.clone(), run.commit.clone()));
            run.title = run
                .title
                .take()
                .or_else(|| titles.get(&run.commit).cloned());
        }
        Ok(runs)
    }

    async fn newest_tags(&self, project: u64) -> Result<HashSet<(String, String)>, ForgeError> {
        let url = self.at(project, &["repository", "tags"], &[]);
        let (tags, _) = self.pages(url, MAX_RUNS, STEADY).await?;
        let tag = |tag: &Value| Some((text(tag, "/name")?, text(tag, "/commit/id")?));
        Ok(tags.iter().filter_map(tag).collect())
    }

    async fn titles(&self, project: u64) -> Result<HashMap<String, String>, ForgeError> {
        let url = self.at(project, &["repository", "commits"], &[("all", "true")]);
        let (commits, _) = self.pages(url, MAX_RUNS, STEADY).await?;
        let title = |commit: &Value| Some((text(commit, "/id")?, text(commit, "/title")?));
        Ok(commits.iter().filter_map(title).collect())
    }

    /// One pipeline with its stages in order, the last attempt of each job, and what it started.
    pub async fn pipeline(&self, project: u64, id: u64) -> Result<PipelineDetail, ForgeError> {
        let number = id.to_string();
        let one = self.at(project, &["pipelines", &number], &[]);
        let jobs = self.at(
            project,
            &["pipelines", &number, "jobs"],
            &[("include_retried", "true")],
        );
        let (one, jobs, bridges) = tokio::join!(
            self.get(one, LIVE),
            self.pages(jobs, MAX_JOBS, LIVE),
            self.bridges(project, &number)
        );
        let one = one?;
        let mut run = run(&one).ok_or_else(|| {
            ForgeError::Server("GitLab answers without the pipeline that was asked for.".into())
        })?;
        let (mut jobs, _) = jobs?;
        run.title = run
            .title
            .or_else(|| jobs.iter().find_map(|job| text(job, "/commit/title")));
        let bridges = optional(bridges)?.unwrap_or_default();
        let downstream = bridges.iter().filter_map(|bridge| self.downstream(bridge));
        let downstream = downstream.collect();
        jobs.extend(bridges);
        Ok(PipelineDetail {
            run,
            stages: stages(&jobs),
            downstream,
        })
    }

    fn downstream(&self, bridge: &Value) -> Option<Downstream> {
        let mut run = run(&bridge["downstream_pipeline"])?;
        run.title = text(bridge, "/name");
        let project = project_of(&run.url, self.address.path());
        Some(Downstream { run, project })
    }

    /// The jobs that start other pipelines.
    pub(crate) async fn bridges(
        &self,
        project: u64,
        pipeline: &str,
    ) -> Result<Vec<Value>, ForgeError> {
        let list = async |name: &str| {
            let url = self.at(project, &["pipelines", pipeline, name], &[]);
            Ok::<_, ForgeError>(self.pages(url, MAX_DOWNSTREAM, LIVE).await?.0)
        };
        if !self.old_bridges.load(Ordering::Relaxed) {
            match list("trigger_jobs").await {
                Err(ForgeError::NotFound(_)) => {}
                answer => return answer,
            }
        }
        let bridges = list("bridges").await?;
        self.old_bridges.store(true, Ordering::Relaxed);
        Ok(bridges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retries_collapse_and_stages_keep_their_order() {
        let job = |id: u64, stage: &str, name: &str, status: &str| json!({ "id": id, "stage": stage, "name": name, "status": status });
        // Newest first, as GitLab lists them; `build` ran again after everything else.
        let jobs = [
            job(14, "build", "build", "success"),
            job(13, "deploy", "deploy", "manual"),
            job(12, "test", "unit", "success"),
            job(11, "test", "lint", "failed"),
            job(10, "build", "build", "failed"),
        ];
        let stages = stages(&jobs);
        let waits = &stages[2].jobs[0].why;
        assert_eq!(waits.as_deref(), Some("Waits for somebody to start it."));
        let shape: Vec<_> = stages
            .iter()
            .map(|stage| {
                let jobs = stage.jobs.iter().map(|job| (job.id, job.name.as_str()));
                (stage.name.as_str(), jobs.collect::<Vec<_>>())
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("build", vec![(14, "build")]),
                ("test", vec![(11, "lint"), (12, "unit")]),
                ("deploy", vec![(13, "deploy")]),
            ]
        );
    }

    #[test]
    fn a_job_that_has_not_run_says_what_is_in_its_way() {
        let job = |id: u64, stage: &str, name: &str, status: &str, allowed: bool| json!({ "id": id, "stage": stage, "name": name, "status": status, "allow_failure": allowed });
        let why = |jobs: &[Value]| -> Vec<(String, Option<String>)> {
            let stages = stages(jobs);
            let jobs = stages.iter().flat_map(|stage| &stage.jobs);
            jobs.map(|job| (job.name.clone(), job.why.clone()))
                .collect()
        };
        let told = why(&[
            job(1, "build", "compile", "success", false),
            job(2, "test", "unit", "failed", false),
            job(3, "test", "flaky", "failed", true),
            job(4, "test", "slow", "pending", false),
            job(5, "deploy", "ship", "skipped", false),
        ]);
        let of = |name: &str| told.iter().find(|(job, _)| job == name).unwrap().1.clone();
        assert_eq!(of("compile"), None);
        assert_eq!(of("unit"), None);
        assert_eq!(of("slow").as_deref(), Some("Waits for a runner."));
        // What is allowed to fail stops nothing, and is not named as the reason.
        let skipped = "Skipped after a failure before it: unit.";
        assert_eq!(of("ship").as_deref(), Some(skipped));

        let told = why(&[
            job(1, "build", "compile", "running", false),
            job(2, "approve", "release", "manual", false),
            job(3, "approve", "preview", "manual", true),
            job(4, "deploy", "ship", "created", false),
            job(5, "test", "unit", "created", false),
        ]);
        let of = |name: &str| told.iter().find(|(job, _)| job == name).unwrap().1.clone();
        // Stages are in the order their first jobs were created: build, approve, deploy, test.
        let by_hand = "Waits for release to be started by hand.";
        assert_eq!(of("ship").as_deref(), Some(by_hand));
        assert_eq!(
            of("release").as_deref(),
            Some("Waits for somebody to start it.")
        );
        assert_eq!(of("compile"), None);
    }

    #[test]
    fn who_and_what_started_a_pipeline_is_read_where_gitlab_says_it() {
        let listed =
            json!({ "id": 7, "status": "running", "ref": "main", "sha": "abc", "source": "push" });
        let listed = run(&listed).unwrap();
        assert_eq!((listed.source.as_deref(), listed.by), (Some("push"), None));
        let one = json!({ "id": 7, "status": "running", "source": "web", "user": { "name": "Robin Example", "username": "robin" } });
        assert_eq!(run(&one).unwrap().by.as_deref(), Some("Robin Example"));
    }

    #[test]
    fn the_project_of_a_pipeline_is_read_from_its_address() {
        let cases = [
            ("https://git.example.com/a/b/c/-/pipelines/5", "", "a/b/c"),
            (
                "https://example.com/gitlab/a/b/-/pipelines/5",
                "gitlab",
                "a/b",
            ),
            ("https://git.example.com/a/b/pipelines/5", "", "a/b"),
        ];
        for (address, below, project) in cases {
            assert_eq!(project_of(address, below), project);
        }
    }
}
