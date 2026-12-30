//! Starting and stopping jobs, and a new merge request.

use super::{cannot_run, lacks, place, refused, Place};
use crate::rpc::RpcError;
use crate::server::Server;
use crate::workbench::actions::{Care, Prepared, Preview, Step};
use codevello_forge::{sounds_like_production, Environment, Job, NewMergeRequest, RunState};
use codevello_gitlab::git::Git;
use serde::Deserialize;
use serde_json::{json, Value};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

#[derive(Deserialize)]
pub(super) struct JobRequest {
    job: u64,
}

#[derive(Deserialize)]
pub(super) struct PipelineRequest {
    pipeline: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MergeRequestRequest {
    /// The current branch, if absent.
    from: Option<String>,
    /// The default branch, if absent.
    to: Option<String>,
    title: Option<String>,
    description: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    remove_branch: bool,
    squash: Option<bool>,
}

/// Where a change is to happen. Kept until it is run; the place itself is looked up again then,
/// so that nothing goes on with a token the user has taken back meanwhile.
#[derive(Clone)]
pub(super) struct Later {
    /// Weak, because the server itself keeps what is prepared.
    server: Weak<Server>,
    root: PathBuf,
    project: u64,
}

impl Later {
    pub fn new(server: &Arc<Server>, root: &Path, project: u64) -> Self {
        Self {
            server: Arc::downgrade(server),
            root: root.to_owned(),
            project,
        }
    }

    pub fn server(&self) -> Result<Arc<Server>, RpcError> {
        let gone = || RpcError::failed("The program is about to end.");
        self.server.upgrade().ok_or_else(gone)
    }

    pub async fn place(&self) -> Result<Place, RpcError> {
        let place = place(&self.server()?, &self.root).await?;
        if place.project.id == self.project {
            Ok(place)
        } else {
            Err(changed("The remote now leads to another project."))
        }
    }
}

pub(super) fn changed(why: &str) -> RpcError {
    RpcError::refused("changed", format!("{why} Look at the change again."))
}

pub(super) fn step(text: impl Into<String>, detail: impl Into<String>) -> Step {
    Step {
        text: text.into(),
        detail: Some(detail.into()),
    }
}

pub(super) fn prepared<F, W>(preview: Preview, work: F) -> Prepared
where
    F: FnOnce() -> W + Send + 'static,
    W: Future<Output = Result<Value, RpcError>> + Send + 'static,
{
    Prepared {
        preview,
        run: Box::new(move || Box::pin(work())),
    }
}

fn why_not(job: &Job, manual: bool) -> Option<String> {
    let state = job.state.word();
    if job.archived {
        return Some("The job is archived: it is too old to be started again.".into());
    }
    if manual && job.state != RunState::Manual {
        return Some(format!("The job is not waiting to be started: {state}."));
    }
    if !manual && job.state == RunState::Manual {
        return Some("The job has not run yet. Start it instead.".into());
    }
    if !manual && !job.state.is_over() {
        return Some(format!("The job is not over yet: {state}."));
    }
    None
}

/// Retries a job, or starts one that waits for somebody to do so.
pub(super) async fn start_job(
    server: &Arc<Server>,
    root: &Path,
    wanted: JobRequest,
    manual: bool,
) -> Result<Prepared, RpcError> {
    let Place { client, project } = place(server, root).await?;
    let job = client.job_now(project.id, wanted.job).await;
    let job = job.map_err(|error| refused(&error))?;
    let environment = client.environment_of(project.id, &job).await;
    let environment = environment.map_err(|error| refused(&error))?;
    let production = environment.as_ref().is_some_and(|one| one.production)
        || sounds_like_production(&job.name)
        || sounds_like_production(&job.stage);
    let mut warnings = Vec::new();
    match &environment {
        Some(Environment { name, .. }) if production => {
            warnings.push(format!(
                "This job changes {name}, which real users may depend on."
            ));
        }
        Some(Environment { name, .. }) => warnings.push(format!("This job deploys to {name}.")),
        None if production => {
            warnings.push("By its name this job changes production.".into());
        }
        None => {}
    }
    if !manual && job.state == RunState::Success {
        warnings.push("The job succeeded. It does its work once more, such as publishing.".into());
    }
    let blocked = match why_not(&job, manual) {
        Some(why) => Some(why),
        None => cannot_run(&client, &project).await?,
    };
    let (verb, how) = if manual {
        ("Run", "play")
    } else {
        ("Retry", "retry")
    };
    let commit = job.commit.get(..8).unwrap_or(&job.commit);
    let detail = format!("POST /projects/{}/jobs/{}/{how}", project.id, job.id);
    let preview = Preview {
        title: format!("{verb} {} in {}", job.name, project.path),
        care: if production {
            Care::Danger
        } else {
            Care::Shared
        },
        steps: vec![step(
            format!(
                "{verb} the job {} for {} at {commit}",
                job.name, job.reference
            ),
            detail,
        )],
        warnings,
        blocked,
        undo: Some("Cancel the pipeline. What the job did until then stays.".into()),
        button: format!("{verb} job"),
        confirm: production.then(|| job.name.clone()),
        alternative: None,
        tasks: Vec::new(),
    };
    let later = Later::new(server, root, project.id);
    Ok(prepared(preview, move || async move {
        let Place { client, project } = later.place().await?;
        let now = client.job_now(project.id, job.id).await;
        let now = now.map_err(|error| refused(&error))?;
        if now.state != job.state {
            let why = format!("The state of the job has changed: {}.", now.state.word());
            return Err(changed(&why));
        }
        let started = if manual {
            client.play_job(project.id, job.id).await
        } else {
            client.retry_job(project.id, job.id).await
        };
        let (id, url) = started.map_err(|error| refused(&error))?;
        let text = format!("{} was started as job {id}.", job.name);
        Ok(json!({ "text": text, "url": url }))
    }))
}

pub(super) async fn cancel_pipeline(
    server: &Arc<Server>,
    root: &Path,
    wanted: PipelineRequest,
) -> Result<Prepared, RpcError> {
    let Place { client, project } = place(server, root).await?;
    let pipeline = client.pipeline(project.id, wanted.pipeline).await;
    let pipeline = pipeline.map_err(|error| refused(&error))?;
    let run = pipeline.run;
    let at_work = |state| matches!(state, RunState::Running);
    let jobs = pipeline.stages.iter().flat_map(|stage| {
        let jobs = stage.jobs.iter().filter(|job| at_work(job.state));
        jobs.map(|job| (stage.name.as_str(), job.name.as_str()))
    });
    let jobs: Vec<(&str, &str)> = jobs.collect();
    let mut warnings = Vec::new();
    if !jobs.is_empty() {
        let names: Vec<&str> = jobs.iter().map(|(_, name)| *name).collect();
        warnings.push(format!("At work now, and cut short: {}.", names.join(", ")));
    }
    let deploys = |(stage, name): &&(&str, &str)| {
        sounds_like_production(stage) || sounds_like_production(name) || name.contains("deploy")
    };
    if let Some((_, name)) = jobs.iter().find(deploys) {
        warnings.push(format!("{name} may leave a deployment half done."));
    }
    let downstream = pipeline.downstream.iter();
    let downstream: Vec<&str> = downstream
        .filter(|one| !one.run.state.is_over())
        .map(|one| one.project.as_str())
        .collect();
    if !downstream.is_empty() {
        let names = downstream.join(", ");
        warnings.push(format!("Pipelines it started may go on: {names}."));
    }
    let blocked = if run.state.is_over() {
        Some(format!("The pipeline is over: {}.", run.state.word()))
    } else {
        cannot_run(&client, &project).await?
    };
    let preview = Preview {
        title: format!("Cancel pipeline {} in {}", run.id, project.path),
        care: Care::Shared,
        steps: vec![step(
            format!("Stop all jobs of pipeline {} for {}", run.id, run.reference),
            format!("POST /projects/{}/pipelines/{}/cancel", project.id, run.id),
        )],
        warnings,
        blocked,
        undo: Some("Retry its jobs. They start from the beginning.".into()),
        button: "Cancel pipeline".into(),
        confirm: None,
        alternative: None,
        tasks: Vec::new(),
    };
    let later = Later::new(server, root, project.id);
    Ok(prepared(preview, move || async move {
        let Place { client, project } = later.place().await?;
        let now = client.pipeline(project.id, run.id).await;
        let now = now.map_err(|error| refused(&error))?.run;
        if now.state.is_over() {
            let why = format!("The pipeline has ended: {}.", now.state.word());
            return Err(changed(&why));
        }
        let state = client.cancel_pipeline(project.id, run.id).await;
        let state = state.map_err(|error| refused(&error))?;
        // GitLab says yes even where nothing could be stopped.
        let text = if state == RunState::Canceled {
            format!("Pipeline {} is canceled.", run.id)
        } else {
            let state = state.word();
            format!(
                "GitLab was asked to cancel pipeline {}. It is now: {state}.",
                run.id
            )
        };
        Ok(json!({ "text": text, "url": now.url }))
    }))
}

/// Leads to a merge request that is there already.
fn existing(project: &str, number: u64, url: String, to: &str) -> Prepared {
    let preview = Preview {
        title: format!("Merge request !{number} exists already"),
        care: Care::Safe,
        steps: vec![Step {
            text: format!("Show !{number} into {to} in {project}. Nothing is changed"),
            detail: None,
        }],
        warnings: Vec::new(),
        blocked: None,
        undo: None,
        button: format!("Open !{number}"),
        confirm: None,
        alternative: None,
        tasks: Vec::new(),
    };
    prepared(preview, move || async move {
        Ok(json!({ "text": format!("!{number} is open already."), "url": url }))
    })
}

pub(super) async fn create_merge_request(
    server: &Arc<Server>,
    root: &Path,
    wanted: MergeRequestRequest,
) -> Result<Prepared, RpcError> {
    let Place { client, project } = place(server, root).await?;
    let current = || Git::open(root).and_then(|git| git.branch());
    let from = wanted.from.clone().or_else(current).ok_or_else(|| {
        let why = "No branch is checked out here. Name the one to merge.";
        RpcError::refused("branch", why)
    })?;
    let to = wanted.to.clone().or_else(|| project.default_branch.clone());
    let to = to.unwrap_or_else(|| "main".into());
    let open = client.open_from(project.id, &from).await;
    let open = open.map_err(|error| refused(&error))?;
    let (same, others): (Vec<_>, Vec<_>) = open.into_iter().partition(|one| one.to == to);
    if let Some(one) = same.into_iter().next() {
        return Ok(existing(&project.path, one.number, one.url, &to));
    }
    let (source, target) = tokio::join!(
        client.branch_head(project.id, &from),
        client.branch_head(project.id, &to)
    );
    let source = source.map_err(|error| refused(&error))?;
    let target = target.map_err(|error| refused(&error))?;
    let blocked = match (&source, &target) {
        _ if from == to => Some(format!("{from} cannot be merged into itself.")),
        (None, _) => Some(format!("{from} is not on the server yet. Push it first.")),
        (_, None) => Some(format!("There is no branch {to} on the server.")),
        (Some(source), Some(target)) if source.0 == target.0 => Some(format!(
            "{from} and {to} are at the same commit: there is nothing to merge."
        )),
        _ => lacks(&client, "createMergeRequest").await?,
    };
    let (head, commit_title, protected) = source.unwrap_or_default();
    let title = wanted.title.as_deref().map(str::trim);
    let title = title.filter(|title| !title.is_empty());
    let title = title.unwrap_or(if commit_title.is_empty() {
        &from
    } else {
        &commit_title
    });
    let is_draft = title.to_ascii_lowercase().starts_with("draft:");
    let title = if wanted.draft && !is_draft {
        format!("Draft: {title}")
    } else {
        title.to_owned()
    };
    let mut warnings: Vec<String> = others
        .iter()
        .map(|one| {
            format!(
                "!{} already merges this branch into {}.",
                one.number, one.to
            )
        })
        .collect();
    // A long-lived branch is protected as a rule, and deleting it would hurt everybody.
    let remove_branch = wanted.remove_branch && !protected;
    if wanted.remove_branch && protected {
        warnings.push(format!("{from} is protected and stays after the merge."));
    }
    let mut steps = vec![step(
        format!("Create the merge request \"{title}\" from {from} into {to}"),
        format!("POST /projects/{}/merge_requests", project.id),
    )];
    if remove_branch {
        steps.push(Step {
            text: format!("Delete {from} on the server once it is merged"),
            detail: None,
        });
    }
    let preview = Preview {
        title: format!("Create a merge request in {}", project.path),
        care: Care::Shared,
        steps,
        warnings,
        blocked,
        undo: Some("Close the merge request. Those who were told keep the message.".into()),
        button: "Create merge request".into(),
        confirm: None,
        alternative: None,
        tasks: Vec::new(),
    };
    let new = NewMergeRequest {
        from,
        to,
        title,
        description: wanted.description,
        remove_branch,
        squash: wanted.squash,
    };
    let later = Later::new(server, root, project.id);
    Ok(prepared(preview, move || create(later, new, head)))
}

async fn create(later: Later, new: NewMergeRequest, head: String) -> Result<Value, RpcError> {
    let Place { client, project } = later.place().await?;
    let (open, source) = tokio::join!(
        client.open_from(project.id, &new.from),
        client.branch_head(project.id, &new.from)
    );
    let open = open.map_err(|error| refused(&error))?;
    if let Some(one) = open.iter().find(|one| one.to == new.to) {
        let why = format!("Somebody has just created !{}.", one.number);
        return Err(changed(&why).with("url", json!(one.url)));
    }
    let source = source.map_err(|error| refused(&error))?;
    if source.is_none_or(|(now, ..)| now != head) {
        return Err(changed(&format!("{} has moved on the server.", new.from)));
    }
    let made = client.create_merge_request(project.id, &new).await;
    let made = made.map_err(|error| refused(&error))?;
    let text = format!(
        "!{} from {} into {} is open.",
        made.number, new.from, new.to
    );
    Ok(json!({ "text": text, "url": made.url }))
}
