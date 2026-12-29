//! What Terraform would change, as the jobs of a pipeline planned it.
//!
//! The whole plan is an artifact if the pipeline keeps one, and it holds every secret of the
//! stack in clear text. It is read in memory, reduced to names by `codevello-terraform`, and
//! neither kept nor handed on. Without one, the log of the job says nearly the same.

use crate::client::{Client, LIVE};
use crate::error::{optional, ForgeError};
use crate::field::{list, number, text};
use crate::jobs::sounds_like_production;
use crate::log::clean;
use crate::pipelines::{project_of, RunState};
use codevello_core::SecretRedactor;
use codevello_terraform::environment::environment_in;
use codevello_terraform::plan::{parse_json, parse_text, Change, Counts, Plan, Report};
use futures_util::{stream, StreamExt};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::cmp::Reverse;
use std::sync::LazyLock;

const MAX_JOBS: usize = 1_000;
/// Jobs that are looked into for one question.
const MAX_LOOKED_AT: usize = 15;
/// At once, to go easy on the server.
const AT_ONCE: usize = 4;
const MAX_PIPELINES: usize = 12;
const MAX_LISTED: usize = 1_000;
/// Files of one job that are opened to see whether they are a plan.
const MAX_OPENED: usize = 6;
const MAX_PLAN_BYTES: u64 = 64 * 1024 * 1024;
/// Where a plan usually is, for servers that do not list the files of a job.
const USUAL: [&str; 3] = ["plan.json", "tfplan.json", "plan-full.json"];

/// Whose plans to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlansOf {
    Pipeline(u64),
    /// Its newest pipeline.
    MergeRequest(u64),
    Job(u64),
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<u64>,
    /// The commit it ran for. What came later is not in the plans.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The most dangerous first.
    pub plans: Vec<PipelinePlan>,
    /// Why a job that looks like a plan has none here, or only part of one.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelinePlan {
    pub id: String,
    pub job: PlanJob,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<PlanEnvironment>,
    pub source: PlanSource,
    pub counts: Counts,
    pub dangers: usize,
    pub changes: Vec<Change>,
    pub outputs: Vec<String>,
    pub complete: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanJob {
    pub id: u64,
    pub name: String,
    pub state: RunState,
    pub url: String,
}

/// What the name of a job sounds like.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanEnvironment {
    pub name: String,
    pub production: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanSource {
    Json,
    Log,
    Counts,
}

/// A pipeline, with the path of its project if that is another one.
struct Run {
    project: u64,
    path: Option<String>,
    id: u64,
    commit: Option<String>,
}

/// What a pipeline and those it started have that can be a plan.
struct Looked {
    candidates: Vec<Candidate>,
    notes: Vec<String>,
    commit: Option<String>,
}

struct Candidate {
    project: u64,
    path: Option<String>,
    job: PlanJob,
    stage: String,
    has_report: bool,
    has_archive: bool,
    /// Its name says that it plans, so without a plan something is worth a word.
    is_named: bool,
}

/// What was found in one job.
#[derive(Default)]
struct Found {
    plans: Vec<PipelinePlan>,
    notes: Vec<String>,
    /// Would be the same for every other job.
    stop: Option<ForgeError>,
}

fn matches(pattern: &'static LazyLock<Regex>, text: &str) -> bool {
    pattern.is_match(text)
}

static PLAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z])(?:tf|dry)?-?plan(?:s|ning)?(?:[^a-z]|$)")
        .expect("the pattern is valid")
});
static TERRAFORM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^a-z])(?:tf|terraform|opentofu|tofu|infra(?:structure)?)(?:[^a-z]|$)")
        .expect("the pattern is valid")
});

fn candidate(run: &Run, value: &Value) -> Option<Candidate> {
    let name = text(value, "/name")?;
    let stage = text(value, "/stage").unwrap_or_default();
    let has = |kind: &str| list(value, "/artifacts").any(|one| one["file_type"] == kind);
    let is_named = matches(&PLAN, &name) || matches(&PLAN, &stage);
    let has_report = has("terraform");
    let counts =
        has_report || is_named || matches(&TERRAFORM, &name) || matches(&TERRAFORM, &stage);
    counts.then_some(Candidate {
        project: run.project,
        path: run.path.clone(),
        job: PlanJob {
            id: number(value, "/id")?,
            name,
            state: RunState::of(value),
            url: text(value, "/web_url").unwrap_or_default(),
        },
        stage,
        has_report,
        has_archive: has("archive"),
        is_named,
    })
}

fn commit_of(job: &Value) -> Option<String> {
    text(job, "/pipeline/sha").or_else(|| text(job, "/commit/id"))
}

/// Files of a job that can be a plan, the likely ones first, and how many more there are. Their
/// names come from the job, so one that leads out of its folder is not asked for.
fn likely(files: &[Value]) -> (Vec<String>, usize) {
    let mut large = 0;
    let mut paths: Vec<String> = files
        .iter()
        .filter(|one| one["type"] == "file")
        .filter_map(|one| Some((text(one, "/path")?, number(one, "/size"))))
        .map(|(path, size)| (path, size.is_some_and(|size| size > MAX_PLAN_BYTES)))
        .filter(|(path, _)| can_be_plan(path))
        .filter(|(_, is_large)| {
            large += usize::from(*is_large);
            !is_large
        })
        .map(|(path, _)| path)
        .collect();
    paths.sort_by_key(|path| {
        let name = path.rsplit('/').next().unwrap_or(path);
        (!name.contains("plan"), path.matches('/').count())
    });
    let more = large + paths.len().saturating_sub(MAX_OPENED);
    paths.truncate(MAX_OPENED);
    (paths, more)
}

fn can_be_plan(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.strip_suffix(".json").is_some()
        && !path.split('/').any(|part| ["..", ".", ""].contains(&part))
        && (matches(&PLAN, path) || matches(&TERRAFORM, name))
}

/// Whether the report of a job has more changes than the plans found in it. What is replaced
/// counts as created and deleted there.
fn is_more(report: &Counts, plans: &[PipelinePlan]) -> bool {
    let sum = |of: fn(&Counts) -> usize| plans.iter().map(|plan| of(&plan.counts)).sum::<usize>();
    report.create > sum(|one| one.create + one.replace)
        || report.update > sum(|one| one.update)
        || report.delete > sum(|one| one.delete + one.replace)
}

/// Names come from files anybody may have written, such as the key of a `for_each`.
fn cleaned(redactor: &SecretRedactor, mut plan: Plan) -> Plan {
    let clean = |text: &mut String| *text = clean(redactor, text);
    for change in &mut plan.changes {
        clean(&mut change.address);
        clean(&mut change.group.name);
        change.module.iter_mut().for_each(clean);
        change.moved_from.iter_mut().for_each(clean);
        for one in &mut change.attributes {
            clean(&mut one.name);
        }
    }
    plan.outputs.iter_mut().for_each(clean);
    plan
}

impl Candidate {
    /// `file` is where the plan was, which can name the environment as well.
    fn environment(&self, file: &str) -> Option<PlanEnvironment> {
        let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
        let places = [self.job.name.as_str(), folder, self.stage.as_str()];
        let name = places.into_iter().find_map(environment_in)?;
        Some(PlanEnvironment {
            production: sounds_like_production(&name),
            name,
        })
    }

    fn plan(&self, source: PlanSource, file: &str, plan: Plan) -> PipelinePlan {
        PipelinePlan {
            // Numbered when all of a job are known.
            id: String::new(),
            job: self.job.clone(),
            project: self.path.clone(),
            environment: self.environment(file),
            source,
            counts: plan.counts,
            dangers: plan.dangers,
            changes: plan.changes,
            outputs: plan.outputs,
            complete: plan.is_complete,
        }
    }
}

impl Client {
    /// The plans of a pipeline and of those it started, of the newest pipeline of a merge
    /// request, or of one job.
    pub async fn plans(&self, project: u64, of: PlansOf) -> Result<PlanAnswer, ForgeError> {
        let (pipeline, looked) = match of {
            PlansOf::Job(id) => {
                let url = self.at(project, &["jobs", &id.to_string()], &[]);
                let job = self.get(url, LIVE).await?;
                let run = Run {
                    project,
                    path: None,
                    id: number(&job, "/pipeline/id").unwrap_or_default(),
                    commit: commit_of(&job),
                };
                // Asked for by its number, so whatever its name says.
                let mut named = job.as_ref().clone();
                if candidate(&run, &named).is_none() {
                    named["stage"] = Value::from("plan");
                }
                let candidates = candidate(&run, &named).into_iter().collect();
                let looked = Looked {
                    candidates,
                    notes: Vec::new(),
                    commit: run.commit,
                };
                (Some(run.id).filter(|id| *id > 0), looked)
            }
            PlansOf::Pipeline(id) => {
                let run = Run {
                    project,
                    path: None,
                    id,
                    commit: None,
                };
                (Some(id), self.candidates(run).await?)
            }
            PlansOf::MergeRequest(id) => {
                let (run, is_old) = self.head_pipeline(project, id).await?;
                let id = run.id;
                let mut looked = self.candidates(run).await?;
                if is_old {
                    looked.notes.insert(0, "The newest pipeline of this merge request is of an older commit. What was pushed since is not planned yet.".to_owned());
                }
                (Some(id), looked)
            }
        };
        let Looked {
            mut candidates,
            mut notes,
            commit,
        } = looked;
        candidates.sort_by_key(|one| (!one.has_report, !one.is_named));
        if candidates.len() > MAX_LOOKED_AT {
            let more = candidates.len() - MAX_LOOKED_AT;
            notes.push(format!(
                "{more} more jobs look like Terraform and were not looked into. Ask for them one by one."
            ));
            candidates.truncate(MAX_LOOKED_AT);
        }
        let looked = stream::iter(candidates).map(|one| async move { self.plans_of(&one).await });
        let looked: Vec<Found> = looked.buffered(AT_ONCE).collect().await;
        let mut plans = Vec::new();
        let mut stop = None;
        for found in looked {
            plans.extend(found.plans);
            notes.extend(found.notes);
            stop = stop.or(found.stop);
        }
        match stop {
            Some(error) if plans.is_empty() => return Err(error),
            Some(error) => notes.push(format!("Not every job could be looked into. {error}")),
            None => {}
        }
        plans.sort_by_key(|plan: &PipelinePlan| {
            let lost = plan.counts.delete + plan.counts.replace;
            let is_production = plan.environment.as_ref().is_some_and(|one| one.production);
            (Reverse(plan.dangers), Reverse(lost), Reverse(is_production))
        });
        if plans.is_empty() && notes.is_empty() {
            notes.push("No job here looks like it plans with Terraform.".to_owned());
        }
        // Names of jobs and files are in them, which can hold a line break.
        for note in &mut notes {
            *note = note.replace(char::is_control, " ");
        }
        Ok(PlanAnswer {
            pipeline,
            commit,
            plans,
            notes,
        })
    }

    /// The newest pipeline of a merge request, and whether there are commits it did not run for.
    async fn head_pipeline(&self, project: u64, request: u64) -> Result<(Run, bool), ForgeError> {
        let url = self.at(project, &["merge_requests", &request.to_string()], &[]);
        let request = self.get(url, LIVE).await?;
        let id = number(&request, "/head_pipeline/id").ok_or_else(|| {
            ForgeError::NotFound("This merge request has no pipeline yet.".to_owned())
        })?;
        // That of a fork runs in the fork.
        let own = number(&request, "/head_pipeline/project_id").unwrap_or(project);
        let path = text(&request, "/head_pipeline/web_url").filter(|_| own != project);
        let commit = text(&request, "/head_pipeline/sha");
        // One for the result of the merge has a commit of its own, which nobody pushed.
        let reference = text(&request, "/head_pipeline/ref").unwrap_or_default();
        let is_merged =
            reference.starts_with("refs/merge-requests/") && !reference.ends_with("/head");
        let newest = text(&request, "/sha");
        let is_old = !is_merged && commit.is_some() && newest.is_some() && commit != newest;
        let run = Run {
            project: own,
            path: path.map(|url| project_of(&url, self.address.path())),
            id,
            commit,
        };
        Ok((run, is_old))
    }

    /// The jobs that can have a plan, in this pipeline and all it started.
    async fn candidates(&self, first: Run) -> Result<Looked, ForgeError> {
        let (own, own_path) = (first.project, first.path.clone());
        let mut commit = first.commit.clone();
        let mut waiting = vec![first];
        let (mut candidates, mut notes) = (Vec::new(), Vec::new());
        let mut next = 0;
        while let Some(run) = waiting.get(next) {
            let id = run.id.to_string();
            let url = self.at(run.project, &["pipelines", &id, "jobs"], &[]);
            let (jobs, bridges) = tokio::join!(
                self.pages(url, MAX_JOBS, LIVE),
                self.bridges(run.project, &id)
            );
            let jobs = match jobs {
                Ok((jobs, is_cut)) => {
                    if is_cut {
                        notes.push(format!(
                            "A pipeline has more than {MAX_JOBS} jobs, and only so many were looked at."
                        ));
                    }
                    jobs
                }
                Err(error) if next == 0 => return Err(error),
                // Another project, which this user may not see.
                Err(error) => {
                    let path = run.path.as_deref().unwrap_or("this project");
                    notes.push(format!("The pipeline in {path} cannot be read. {error}"));
                    Vec::new()
                }
            };
            if next == 0 && commit.is_none() {
                commit = jobs.iter().find_map(commit_of);
            }
            candidates.extend(jobs.iter().filter_map(|job| candidate(run, job)));
            let bridges = optional(bridges)?.unwrap_or_default();
            let mut started = Vec::new();
            for bridge in &bridges {
                let below = &bridge["downstream_pipeline"];
                let Some(id) = number(below, "/id") else {
                    continue;
                };
                let url = text(below, "/web_url").unwrap_or_default();
                let path = project_of(&url, self.address.path());
                let project = match number(below, "/project_id") {
                    Some(project) => project,
                    None => match self.project(&path).await {
                        Ok(project) => project.id,
                        Err(error) => {
                            notes.push(format!("The pipeline in {path} cannot be read. {error}"));
                            continue;
                        }
                    },
                };
                let path = if project == own {
                    own_path.clone()
                } else {
                    Some(path)
                };
                started.push(Run {
                    project,
                    path,
                    id,
                    commit: None,
                });
            }
            waiting.extend(started);
            next += 1;
            if waiting.len() > MAX_PIPELINES {
                waiting.truncate(MAX_PIPELINES);
                notes.push(format!(
                    "Only the first {MAX_PIPELINES} of the pipelines that belong together were looked at."
                ));
            }
        }
        notes.dedup();
        Ok(Looked {
            candidates,
            notes,
            commit,
        })
    }

    async fn plans_of(&self, one: &Candidate) -> Found {
        let mut found = Found::default();
        let name = &one.job.name;
        let has_run = matches!(
            one.job.state,
            RunState::Success | RunState::Failed | RunState::Canceled | RunState::Running
        );
        if !has_run {
            if one.is_named {
                let state = one.job.state.word();
                found
                    .notes
                    .push(format!("`{name}` has not run: it is {state}."));
            }
            return found;
        }
        let mut counts = None;
        if one.has_archive {
            match self.plans_in_files(one, &mut found.notes).await {
                Ok((plans, report)) => {
                    found.plans = plans;
                    counts = report;
                }
                Err(error) if error.ends_everything() => {
                    found.stop = Some(error);
                    return found;
                }
                Err(error) => found
                    .notes
                    .push(format!("The files of `{name}` cannot be read. {error}")),
            }
        }
        if found.plans.is_empty() {
            match self.plans_in_log(one).await {
                Ok(plans) => found.plans = plans,
                Err(error) if error.ends_everything() => {
                    found.stop = Some(error);
                    return found;
                }
                Err(ForgeError::NotFound(_)) => {}
                Err(error) => found
                    .notes
                    .push(format!("The log of `{name}` cannot be read. {error}")),
            }
        }
        if found.plans.is_empty() {
            found.plans.extend(counts);
        } else if counts.is_some_and(|report| is_more(&report.counts, &found.plans)) {
            for plan in &mut found.plans {
                plan.complete = false;
            }
            found.notes.push(format!(
                "The report of `{name}` counts more changes than the plans that were found, so one is missing."
            ));
        }
        if !found.plans.is_empty() && matches!(one.job.state, RunState::Failed | RunState::Canceled)
        {
            let state = one.job.state.word();
            found.notes.push(format!(
                "`{name}` is {state}, so it may have planned less than it was meant to."
            ));
        }
        if found.plans.is_empty() && one.has_report {
            found.notes.push(format!(
                "`{name}` made a Terraform report, and GitLab only hands it out if the job lists the file under `artifacts:paths` as well."
            ));
        } else if found.plans.is_empty() && one.is_named {
            found.notes.push(format!(
                "`{name}` has no plan that can be read, neither in a file nor in its log."
            ));
        }
        let is_only_counts = |plan: &PipelinePlan| plan.source == PlanSource::Counts;
        if found.plans.iter().any(is_only_counts) {
            found.notes.push(format!(
                "`{name}` kept only the numbers of its plan. With the output of `terraform show -json` as an artifact, every change can be shown."
            ));
        } else if found.plans.iter().any(|plan| !plan.complete) {
            found
                .notes
                .push(format!("The plan of `{name}` is not complete."));
        }
        for (place, plan) in found.plans.iter_mut().enumerate() {
            plan.id = format!("{}:{}", one.job.id, place + 1);
        }
        found
    }

    /// The whole plans among the files of a job, and the short report if there is one.
    async fn plans_in_files(
        &self,
        one: &Candidate,
        notes: &mut Vec<String>,
    ) -> Result<(Vec<PipelinePlan>, Option<PipelinePlan>), ForgeError> {
        let id = one.job.id.to_string();
        let query = [("recursive", "true")];
        let url = self.at(one.project, &["jobs", &id, "artifacts", "tree"], &query);
        // Servers before 18.8 do not list the files.
        let listed = optional(self.pages(url, MAX_LISTED, LIVE).await)?;
        let name = &one.job.name;
        let is_listed = listed.is_some();
        let paths = match listed {
            Some((files, is_cut)) => {
                let (paths, more) = likely(&files);
                if more > 0 {
                    let files = if more == 1 { "file" } else { "files" };
                    notes.push(format!(
                        "`{name}` has {more} more {files} that can be a plan. They are too large or too many to open."
                    ));
                }
                if is_cut {
                    notes.push(format!(
                        "`{name}` keeps more than {MAX_LISTED} files, and only so many were searched for a plan."
                    ));
                }
                paths
            }
            None => USUAL.map(str::to_owned).into(),
        };
        let (mut plans, mut report) = (Vec::new(), None);
        for path in paths {
            let bytes = self.artifact(one.project, one.job.id, &path, MAX_PLAN_BYTES);
            let Some(bytes) = bytes.await? else {
                if is_listed {
                    let path = clean(&self.redactor, &path);
                    notes.push(format!("`{path}` of `{name}` cannot be read."));
                }
                continue;
            };
            // Large ones take a moment.
            let read = tokio::task::spawn_blocking(move || parse_json(&bytes));
            match read.await.ok().flatten() {
                Some(Report::Full(plan)) => {
                    let plan = cleaned(&self.redactor, plan);
                    plans.push(one.plan(PlanSource::Json, &path, plan));
                }
                Some(Report::Counts(counts)) => {
                    let plan = Plan {
                        counts,
                        ..Plan::default()
                    };
                    report = Some(one.plan(PlanSource::Counts, &path, plan));
                }
                None => {}
            }
        }
        Ok((plans, report))
    }

    async fn plans_in_log(&self, one: &Candidate) -> Result<Vec<PipelinePlan>, ForgeError> {
        let (lines, is_whole) = self
            .log_lines(one.project, one.job.id, one.job.state)
            .await?;
        let plans = parse_text(lines.iter().map(String::as_str)).into_iter();
        Ok(plans
            .map(|mut plan| {
                plan.is_complete &= is_whole;
                one.plan(PlanSource::Log, "", cleaned(&self.redactor, plan))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_job_that_plans_is_known_by_its_name() {
        let run = Run {
            project: 7,
            path: None,
            id: 1,
            commit: None,
        };
        for (name, stage, is_one) in [
            ("plan", "test", true),
            ("tf-plan:prod", "x", true),
            ("prod", "plan", true),
            ("terraform apply", "deploy", true),
            ("planet", "test", false),
            ("deploy-explanation", "test", false),
            ("unit", "test", false),
        ] {
            let job = json!({ "id": 1, "name": name, "stage": stage });
            assert_eq!(candidate(&run, &job).is_some(), is_one, "{name}");
        }
    }

    #[test]
    fn only_files_that_can_be_a_plan_are_opened() {
        let file = |path: &str, size: u64| json!({ "type": "file", "path": path, "size": size });
        let files = [
            file("package.json", 10),
            file("infra/terraform.json", 10),
            file("infra/prod/plan.json", 10),
            file("tfplan.json", 10),
            file("huge/plan.json", u64::MAX),
            file("../plan.json", 10),
            file("plan.cache", 10),
        ];
        let expected = [
            "tfplan.json",
            "infra/prod/plan.json",
            "infra/terraform.json",
        ];
        assert_eq!(likely(&files), (expected.map(str::to_owned).into(), 1));
    }
}
