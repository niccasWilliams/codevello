//! Its project on a GitLab server.
//!
//! Which server a repository belongs to is read from its remotes, and a repository is not
//! trusted. So a remote never decides where a token goes: it only selects among the servers the
//! user signed in to by name.

mod changes;
mod replace;
mod servers;

use super::{actions, say, unknown};
use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::Server;
use codevello_forge::replace::Protection;
use codevello_forge::{
    features_without_token, Address, BranchRef, Client, Feature, ForgeError, Listed, PlansOf,
    Project, READ, WRITE,
};
use codevello_git::guide;
use codevello_git::sync::{self, Seen};
use codevello_gitlab::git::Git;
use codevello_gitlab::repos::Repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use servers::Remote;
use std::path::Path;
use std::sync::Arc;

pub(crate) use servers::Gitlab;

/// The level of the role that may change the settings of a project.
const MAINTAINER: u64 = 40;
/// The level of the role that may start, retry and cancel jobs.
const DEVELOPER: u64 = 30;
/// Pipelines the model is told of at once.
const TOLD_PIPELINES: usize = 10;

/// The project of a repository, on a server the user is signed in to.
struct Place {
    client: Arc<Client>,
    project: Project,
}

/// What `gitlab/status` answers.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    signed_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires: Option<String>,
    features: Vec<Feature>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    token_page: Option<String>,
}

#[derive(Deserialize)]
struct SignInRequest {
    host: String,
    token: String,
}

#[derive(Deserialize)]
struct SignOutRequest {
    host: Option<String>,
}

#[derive(Deserialize)]
struct PipelinesRequest {
    #[serde(rename = "ref")]
    reference: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct PipelineRequest {
    id: u64,
}

#[derive(Deserialize)]
struct LogRequest {
    job: u64,
    from: Option<usize>,
    lines: Option<usize>,
    /// Text to look for. The answer is then the lines that have it.
    find: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanRequest {
    pipeline: Option<u64>,
    merge_request: Option<u64>,
    job: Option<u64>,
}

impl PlanRequest {
    fn wanted(&self) -> Result<PlansOf, RpcError> {
        match (self.pipeline, self.merge_request, self.job) {
            (Some(id), None, None) => Ok(PlansOf::Pipeline(id)),
            (None, Some(id), None) => Ok(PlansOf::MergeRequest(id)),
            (None, None, Some(id)) => Ok(PlansOf::Job(id)),
            _ => Err(RpcError::invalid_params(
                "one of `pipeline`, `mergeRequest` and `job` is needed",
            )),
        }
    }
}

/// The error for the editor. `scope` names what the token lacks, `retryAfter` is in seconds.
fn refused(error: &ForgeError) -> RpcError {
    let refused = RpcError::refused(error.reason(), error.to_string());
    match error {
        ForgeError::Forbidden {
            scope: Some(scope), ..
        } => refused.with("scope", json!(scope)),
        ForgeError::RateLimited(Some(seconds)) => refused.with("retryAfter", json!(seconds)),
        _ => refused,
    }
}

pub(super) async fn handle(
    server: &Arc<Server>,
    root: &Path,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    match action {
        "status" => status(server, root).await,
        "signIn" => sign_in(server, root, params(request)?).await,
        "signOut" => sign_out(server, root, params(request)?).await,
        "pipelines" | "pipeline" | "log" | "refs" | "mergeRequests" | "plan" => {
            read(server, root, action, request).await
        }
        _ => Err(unknown("gitlab", action)),
    }
}

async fn read(
    server: &Arc<Server>,
    root: &Path,
    action: &str,
    request: Value,
) -> Result<Value, RpcError> {
    let Place { client, project } = place(server, root).await?;
    let id = project.id;
    let answer = match action {
        "pipelines" => {
            let wanted: PipelinesRequest = params(request)?;
            let reference = wanted.reference.as_deref();
            let runs = client.pipelines(id, reference, wanted.limit).await;
            runs.map(|runs| json!(runs))
        }
        "pipeline" => {
            let wanted: PipelineRequest = params(request)?;
            let pipeline = client.pipeline(id, wanted.id).await;
            // Said with the run, so that a page offers nothing that would be refused.
            let cannot = cannot_run(&client, &project).await.ok().flatten();
            pipeline.map(|pipeline| {
                let mut answer = json!(pipeline);
                if let Some(why) = cannot {
                    answer["cannotRun"] = json!(why);
                }
                answer
            })
        }
        "log" => {
            let wanted: LogRequest = params(request)?;
            let log = match &wanted.find {
                Some(needle) => client.log_with(id, wanted.job, needle).await,
                None => client.log(id, wanted.job, wanted.from, wanted.lines).await,
            };
            log.map(|log| json!(log))
        }
        "plan" => {
            let wanted = params::<PlanRequest>(request)?.wanted()?;
            client.plans(id, wanted).await.map(|plans| json!(plans))
        }
        "refs" => client.refs(id).await.map(|refs| json!(refs)),
        _ => {
            // Without knowing who the user is, only `mine` is missing.
            let user = client.sign_in().await.ok().and_then(|user| user.user_id);
            let requests = client.merge_requests(id, user).await;
            requests.map(|requests| json!(requests))
        }
    };
    answer.map_err(|error| refused(&error))
}

/// The project behind the remotes of `root`. Asks the server only where that is needed.
async fn place(server: &Arc<Server>, root: &Path) -> Result<Place, RpcError> {
    let remotes = servers::remotes(root);
    if remotes.is_empty() {
        let why = "This folder has no remote on a server, so there is no project to look at.";
        return Err(RpcError::refused("no_remote", why));
    }
    let Some((client, path)) = servers::matching(server, &remotes).await? else {
        let host = &remotes[0].host;
        let why = format!("You are not signed in to {host}. Sign in with a token to see more.");
        return Err(RpcError::refused("signed_out", why));
    };
    let project = client.project(&path).await;
    let project = project.map_err(|error| refused(&error))?;
    Ok(Place { client, project })
}

/// What the server behind the remote at `address` has right now, to compare a checkout with.
/// Only this one remote counts, so that the answer is about the server Git pushes to. The token
/// goes where the user signed in by name, and only if the remote is a project there.
pub(super) async fn seen(server: &Arc<Server>, address: Option<&str>) -> Seen {
    match listed(server, address).await {
        Ok(listed) => Seen::Now(listed),
        Err(error) => Seen::Not {
            reason: error.reason().unwrap_or("failed").to_owned(),
            message: error.message,
        },
    }
}

async fn listed(server: &Arc<Server>, address: Option<&str>) -> Result<sync::Server, RpcError> {
    let remotes = address.map(servers::remotes_at).unwrap_or_default();
    let Some(remote) = remotes.first() else {
        let why = "The remote of this repository is not a project on a server.";
        return Err(RpcError::refused("no_remote", why));
    };
    let host = remote.host.clone();
    let Some((client, path)) = servers::matching(server, &remotes).await? else {
        let why = format!("You are not signed in to {host}, so the server was not asked.");
        return Err(RpcError::refused("signed_out", why));
    };
    let project = client.project(&path).await;
    let project = project.map_err(|error| refused(&error))?;
    let who = client.sign_in().await.ok();
    let user = who.as_ref().and_then(|who| who.user_id);
    let may_replace = who.is_some_and(|who| {
        let mut features = who.features.iter();
        features.any(|feature| feature.id == "replaceVersion" && feature.available)
    });
    let listing = client.listing(&project, user).await;
    let listing = Arc::new(listing.map_err(|error| refused(&error))?);
    let guard = |found: Protection| sync::Guard {
        who: found.who,
        allowed: found.allowed,
    };
    let there = |one: &Listed| sync::There {
        name: one.name.clone(),
        commit: one.commit.clone(),
        subject: one.title.clone(),
        date: one.date.clone(),
        guard: one.protection.clone().map(guard),
    };
    let rules = listing.clone();
    Ok(sync::Server {
        branches: listing.branches.iter().map(there).collect(),
        tags: listing.tags.iter().map(there).collect(),
        more_branches: listing.more_branches,
        more_tags: listing.more_tags,
        guards: Box::new(move |tag, name| {
            let found = if tag {
                rules.tag_protection(name)
            } else {
                rules.branch_protection(name)
            };
            found.map(guard)
        }),
        replaces_tags: may_replace,
    })
}

/// The server of the repository at `root`, if the user signed in to it. Reads files only.
pub(super) fn known_server(server: &Server, root: &Path) -> Option<String> {
    servers::known(server, &servers::remotes(root))
}

/// The pipeline the model asks for, by default the newest.
async fn pipeline_asked(
    client: &Client,
    project: u64,
    wanted: &Value,
) -> Result<Option<u64>, ForgeError> {
    if let Some(id) = wanted["id"].as_u64() {
        return Ok(Some(id));
    }
    let reference = wanted["ref"].as_str().filter(|name| !name.is_empty());
    let runs = client.pipelines(project, reference, Some(1)).await?;
    Ok(runs.first().map(|run| run.id))
}

async fn tell_plan(
    client: &Client,
    project: u64,
    root: &Path,
    wanted: &Value,
) -> Result<String, RpcError> {
    let of = if let Some(id) = wanted["merge_request"].as_u64() {
        PlansOf::MergeRequest(id)
    } else {
        let id = pipeline_asked(client, project, wanted).await;
        match id.map_err(|error| refused(&error))? {
            Some(id) => PlansOf::Pipeline(id),
            None => return Ok("There is no pipeline, so there is no plan.".to_owned()),
        }
    };
    let answer = client.plans(project, of).await;
    let answer = answer.map_err(|error| refused(&error))?;
    let folder = root.to_owned();
    let head = tokio::task::spawn_blocking(move || {
        let git = Git::open(&folder).or_else(|| Some(Repo::around(&folder)?.git))?;
        git.head()
    });
    let head = head.await.ok().flatten();
    let name = wanted["name"].as_str().filter(|name| !name.is_empty());
    Ok(say::plans(&answer, head.as_deref(), name))
}

/// What the project says, for the model. Asks the server with the token of the user.
pub(super) async fn tell(
    server: &Arc<Server>,
    root: &Path,
    view: &str,
    wanted: &Value,
) -> Result<String, RpcError> {
    // Left out, the answer would be about something else, and nobody would know.
    for key in ["id", "merge_request", "from", "lines"] {
        if !wanted[key].is_null() && !wanted[key].is_u64() {
            let why = format!("`{key}` has to be a whole number, such as 12.");
            return Err(RpcError::invalid_params(why));
        }
    }
    let Place { client, project } = place(server, root).await?;
    let project = project.id;
    let number = |key: &str| wanted[key].as_u64();
    let count = |key: &str| number(key).and_then(|number| usize::try_from(number).ok());
    let reference = wanted["ref"].as_str().filter(|name| !name.is_empty());
    let text = match view {
        "pipelines" => {
            let runs = client
                .pipelines(project, reference, Some(TOLD_PIPELINES))
                .await;
            runs.map(|runs| say::pipelines(&runs))
        }
        "terraform_plan" => return tell_plan(&client, project, root, wanted).await,
        "pipeline" => match pipeline_asked(&client, project, wanted).await {
            Ok(Some(id)) => {
                let detail = client.pipeline(project, id).await;
                detail.map(|detail| say::pipeline_run(&detail))
            }
            Ok(None) => Ok("There is no pipeline.".to_owned()),
            Err(error) => Err(error),
        },
        "log" => {
            let Some(job) = number("id") else {
                let why = "`log` needs the `id` of a job; the view `pipeline` lists them.";
                return Err(RpcError::invalid_params(why));
            };
            let log = client.log(project, job, count("from"), count("lines"));
            log.await.map(|log| say::log(&log))
        }
        "refs" => client.refs(project).await.map(|refs| say::refs(&refs)),
        "merge_requests" => {
            let user = client.sign_in().await.ok().and_then(|user| user.user_id);
            let requests = client.merge_requests(project, user).await;
            requests.map(|requests| say::merge_requests(&requests))
        }
        _ => return Err(RpcError::invalid_params("there is no such `view`")),
    };
    text.map_err(|error| refused(&error))
}

/// Who may change what in the project, for a plan. `newest` is the version to tell the
/// protection of tags by.
pub(super) async fn protection(
    server: &Arc<Server>,
    root: &Path,
    newest: Option<&str>,
) -> guide::Server {
    let Place { client, project } = match place(server, root).await {
        Ok(place) => place,
        Err(error) => return guide::Server::Unseen(error.message),
    };
    let refs = match client.refs(project.id).await {
        Ok(refs) => refs,
        Err(error) => return guide::Server::Unseen(error.to_string()),
    };
    let rule = |branch: BranchRef| guide::BranchRule {
        name: branch.name,
        protected: branch.protected,
        push: branch.push,
        merge: branch.merge,
        force_push: branch.force_push,
    };
    let version = refs
        .tags
        .iter()
        .find(|tag| Some(tag.name.as_str()) == newest);
    guide::Server::Seen(guide::Protection {
        url: project.url,
        may_set: project.level.map(|level| level >= MAINTAINER),
        tags: version.map(|tag| tag.protected),
        branches: refs.branches.into_iter().map(rule).collect(),
        unknown: refs.unknown,
    })
}

/// The page for a new token, if the host of a remote can be a web address.
fn token_page(remote: &Remote) -> Option<String> {
    let address = Address::parse(&remote.host).ok()?;
    Some(address.token_page(READ))
}

async fn status(server: &Arc<Server>, root: &Path) -> Result<Value, RpcError> {
    let remotes = servers::remotes(root);
    let signed_out = Status {
        host: remotes.first().map(|remote| remote.host.clone()),
        project: remotes.first().map(|remote| remote.path.clone()),
        signed_in: false,
        user: None,
        expires: None,
        features: features_without_token(),
        problem: None,
        token_page: remotes.first().and_then(token_page),
    };
    let Some((client, path)) = servers::matching(server, &remotes).await? else {
        return Ok(json!(signed_out));
    };
    let address = client.address();
    let mut status = Status {
        host: Some(address.name()),
        project: Some(path.clone()),
        token_page: Some(address.token_page(WRITE)),
        ..signed_out
    };
    let who = match client.sign_in().await {
        Ok(who) => who,
        Err(error) => {
            // An expired token is as good as none; without a network nothing can be said.
            status.signed_in = !matches!(error, ForgeError::SignedOut(_));
            status.problem = Some(error.to_string());
            return Ok(json!(status));
        }
    };
    if who.is_complete() {
        status.token_page = None;
    }
    status.signed_in = true;
    status.user = who.user;
    status.expires = who.expires;
    status.features = who.features;
    status.problem = who.notice;
    match client.project(&path).await {
        Ok(project) => status.project = Some(project.path),
        Err(error) => status.problem = Some(error.to_string()),
    }
    Ok(json!(status))
}

async fn sign_in(
    server: &Arc<Server>,
    root: &Path,
    wanted: SignInRequest,
) -> Result<Value, RpcError> {
    let address = Address::parse(&wanted.host).map_err(|error| refused(&error))?;
    let redactor = server.host.redactor.clone();
    let token = wanted.token.trim().to_owned();
    if token.is_empty() {
        return Err(RpcError::refused("token", "Paste a token to sign in."));
    }
    let client = Client::new(address, &token, redactor).map_err(|error| refused(&error))?;
    let who = client.sign_in().await.map_err(|error| refused(&error))?;
    if who.features.iter().all(|feature| !feature.available) {
        let why = "This token can neither read nor change anything here. Create one with the \
                   scope read_api, or api to also start jobs and create merge requests.";
        return Err(RpcError::refused("forbidden", why).with("scope", json!(READ)));
    }
    let client = Arc::new(client);
    let aliases = aliases(&client, &servers::remotes(root)).await;
    servers::keep(server, client, token, aliases).await?;
    status(server, root).await
}

/// Names that remotes for SSH use for this server. A name is only believed if the project is
/// there: the hosts may have nothing to do with each other.
async fn aliases(client: &Client, remotes: &[Remote]) -> Vec<String> {
    let mut aliases = Vec::new();
    for remote in remotes {
        let is_other = remote.is_ssh && remote.host != client.address().bare_host();
        if is_other && client.project(&remote.path).await.is_ok() {
            aliases.push(remote.host.clone());
        }
    }
    aliases
}

async fn sign_out(
    server: &Arc<Server>,
    root: &Path,
    wanted: SignOutRequest,
) -> Result<Value, RpcError> {
    let host = if let Some(host) = wanted.host {
        host
    } else {
        let signed_in = servers::matching(server, &servers::remotes(root)).await?;
        let Some((client, _)) = signed_in else {
            return status(server, root).await;
        };
        client.address().url().to_owned()
    };
    let address = Address::parse(&host).map_err(|error| refused(&error))?;
    servers::forget(server, &address).await?;
    status(server, root).await
}

/// Looks at what `kind` would do, without doing it. `kind` comes without the area in front.
pub(super) async fn prepare(
    server: &Arc<Server>,
    root: &Path,
    kind: &str,
    request: Value,
) -> Result<actions::Prepared, RpcError> {
    match kind {
        "retryJob" => changes::start_job(server, root, params(request)?, false).await,
        "runManualJob" => changes::start_job(server, root, params(request)?, true).await,
        "cancelPipeline" => changes::cancel_pipeline(server, root, params(request)?).await,
        "createMergeRequest" => changes::create_merge_request(server, root, params(request)?).await,
        "replaceVersion" => replace::prepare(server, root, params(request)?).await,
        _ => Err(actions::unknown_kind("gitlab", kind)),
    }
}

/// Why the user cannot start, retry or cancel jobs in `project`, if so: the token, or the role.
/// A branch that is protected can still refuse somebody who gets past this.
async fn cannot_run(client: &Client, project: &Project) -> Result<Option<String>, RpcError> {
    if let Some(why) = lacks(client, "runJobs").await? {
        return Ok(Some(why));
    }
    let role = match project.level {
        Some(level) if level >= DEVELOPER => return Ok(None),
        None => return Ok(None),
        Some(20..) => "Reporter",
        Some(15..) => "Planner",
        Some(_) => "Guest",
    };
    Ok(Some(format!(
        "Your role in {} is {role}. Starting, retrying and canceling jobs takes the role \
         Developer: ask a maintainer of the project.",
        project.path
    )))
}

/// Why the token is not enough for the feature `id`, if it is not.
async fn lacks(client: &Client, id: &str) -> Result<Option<String>, RpcError> {
    let who = client.sign_in().await.map_err(|error| refused(&error))?;
    let feature = who.features.iter().find(|feature| feature.id == id);
    let lacking = feature.filter(|feature| !feature.available);
    Ok(lacking.map(|feature| {
        format!(
            "Your token may not do this: it needs the scope {}. Create one that has it at {} and \
             sign in again.",
            feature.scope,
            client.address().token_page(feature.scope)
        )
    }))
}
