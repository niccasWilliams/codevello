//! Replacing a published version: what is shown before, and the record of it on disk. The steps
//! themselves are in `codevello_forge::replace`.

use super::changes::{changed, prepared, step, Later};
use super::{lacks, place, refused, Place};
use crate::rpc::RpcError;
use crate::server::Server;
use crate::workbench::actions::{Care, Prepared, Preview, Step};
use codevello_core::fsutil;
use codevello_forge::replace::{short, Package, Plan, Record, Replaced, Wanted};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// In the user's configuration directory. Ended ones stay for a while: they hold the notes of
/// releases that went with their tag.
const FILE: &str = "gitlab-replacements.json";
const MAX_KEPT: usize = 20;
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_NAMED_FILES: usize = 12;
/// Between two looks for the new pipeline.
const PAUSE: Duration = Duration::from_secs(1);

#[derive(Clone, Deserialize)]
pub(super) struct Request {
    tag: String,
    commit: String,
    packages: Option<Vec<Value>>,
}

impl Request {
    fn wanted(&self) -> Wanted {
        let name = |one: &Value| one.as_str().map_or_else(|| one.to_string(), str::to_owned);
        Wanted {
            tag: self.tag.trim().to_owned(),
            commit: self.commit.trim().to_owned(),
            packages: self
                .packages
                .as_ref()
                .map(|all| all.iter().map(name).collect()),
        }
    }
}

/// A file that is there and cannot be read is an error: writing over it would lose records.
fn read(dir: &Path) -> io::Result<Vec<Record>> {
    let path = dir.join(FILE);
    match fs::metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
        Ok(file) if file.len() > MAX_FILE_BYTES => {
            return Err(io::Error::other(format!("{} is too large", path.display())));
        }
        Ok(_) => {}
    }
    let damaged = |error| io::Error::other(format!("{} is damaged: {error}", path.display()));
    serde_json::from_slice(&fs::read(&path)?).map_err(damaged)
}

fn is_same(one: &Record, other: &Record) -> bool {
    one.server == other.server
        && one.project == other.project
        && one.tag == other.tag
        && one.started == other.started
}

fn write(dir: &Path, record: &Record) -> io::Result<()> {
    let mut records = read(dir)?;
    records.retain(|one| !is_same(one, record));
    records.insert(0, record.clone());
    let mut kept = 0;
    records.retain(|one| {
        kept += usize::from(one.finished);
        !one.finished || kept <= MAX_KEPT
    });
    fsutil::private_dir(dir)?;
    fsutil::write_private(&dir.join(FILE), &serde_json::to_vec_pretty(&records)?)
}

fn unreadable(error: &io::Error) -> RpcError {
    RpcError::failed(format!(
        "What earlier replacements did cannot be read, so nothing is begun: {error}"
    ))
}

async fn look(server: &Server, place: &Place, request: &Request) -> Result<Plan, RpcError> {
    let Place { client, project } = place;
    let wanted = request.wanted();
    if wanted.tag.is_empty() || wanted.commit.is_empty() {
        return Err(RpcError::invalid_params("`tag` and `commit` are needed"));
    }
    let records = read(&server.host.paths.user_dir).map_err(|error| unreadable(&error))?;
    let url = client.address().url();
    let begun = records.into_iter().find(|one| {
        !one.finished && one.server == url && one.project == project.path && one.tag == wanted.tag
    });
    let who = client.sign_in().await.map_err(|error| refused(&error))?;
    let plan = client.plan_replacement(project, who.user_id, &wanted, begun);
    let mut plan = plan.await.map_err(|error| refused(&error))?;
    if plan.blocked.is_none() {
        plan.blocked = lacks(client, "replaceVersion").await?;
    }
    Ok(plan)
}

fn steps(plan: &Plan, project: u64) -> Vec<Step> {
    let mut steps = Vec::new();
    for package in &plan.packages {
        let mut files = package.files.clone();
        let more = files.len().saturating_sub(MAX_NAMED_FILES);
        files.truncate(MAX_NAMED_FILES);
        let mut files = files.join(", ");
        if more > 0 {
            let _ = write!(files, " and {more} more");
        }
        let files = if files.is_empty() {
            String::new()
        } else {
            format!(": {files}")
        };
        steps.push(step(
            format!("Delete the package {}{files}", package.label()),
            format!("DELETE /projects/{project}/packages/{}", package.id),
        ));
    }
    let tag = &plan.tag;
    if let Some(old) = &plan.old {
        let release = if old.release.is_some() {
            " and its release"
        } else {
            ""
        };
        steps.push(step(
            format!("Delete the tag {tag} at {}{release}", short(&old.commit)),
            format!("DELETE /projects/{project}/repository/tags/{tag}"),
        ));
    }
    let title = &plan.commit_title;
    steps.push(step(
        format!(
            "Create the tag {tag} at {} \"{title}\"",
            short(&plan.commit)
        ),
        format!("POST /projects/{project}/repository/tags"),
    ));
    steps.push(Step {
        text: "Look for the pipeline the new tag starts, which has to publish again".into(),
        detail: None,
    });
    steps
}

fn warnings(plan: &Plan, file: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    let begun = plan.begun.is_some();
    if begun {
        warnings.push("This was begun before and not finished. Only what is left is done.".into());
    } else if let Some(next) = &plan.next_version {
        warnings.push(format!(
            "Better: publish {next} with the fix. Nothing breaks then, and everybody sees that \
             something changed."
        ));
    }
    let downloads = plan.packages.iter();
    let downloads = downloads.filter_map(|one| Some((one.label(), one.last_download.as_ref()?)));
    for (package, when) in downloads {
        warnings.push(format!("{package} is in use: last downloaded {when}."));
    }
    warnings.push(
        "Whoever has the old version may keep it: in caches, images and mirrors. Lock files hold \
         its checksum, so installs fail there until they are renewed. GitLab does not say who \
         that is."
            .into(),
    );
    if !plan.packages.is_empty() {
        warnings.push(
            "Until the new pipeline has published, the version is missing for everybody.".into(),
        );
    } else if !begun {
        warnings.push(
            "No package of this version was found in this project. If it was published elsewhere, \
             the old one is still there and publishing again may be refused."
                .into(),
        );
    }
    if !plan.others.is_empty() {
        let others: Vec<String> = plan.others.iter().map(Package::label).collect();
        warnings.push(format!(
            "Packages of the same version that did not come from this tag stay: {}.",
            others.join(", ")
        ));
    }
    if let Some(old) = &plan.old {
        if old.release.is_some() {
            warnings.push(format!(
                "GitLab deletes the release along with the tag. Its notes are kept in {}; its \
                 links are not.",
                file.display()
            ));
        }
        if old.commit == plan.commit {
            warnings.push("The tag is at this commit already, so the same is built again.".into());
        }
    }
    let title = plan.commit_title.to_ascii_lowercase();
    if title.contains("[skip ci]") || title.contains("[ci skip]") {
        warnings.push("The commit says [skip ci], so no pipeline will publish it.".into());
    }
    if let Some(who) = plan.protection.as_ref().and_then(|one| one.who.as_ref()) {
        warnings.push(format!(
            "The tag is protected and stays so. These may do this: {who}."
        ));
    }
    warnings
}

/// The next version with the same fix. Not once the old one is half gone.
fn alternative(plan: &Plan) -> Option<Value> {
    let next = plan.next_version.as_ref();
    let next = next.filter(|_| plan.begun.is_none())?;
    Some(json!({
        "kind": "git.newTag", "name": next, "on": plan.commit,
        "label": format!("Publish {next} instead"),
    }))
}

/// Keeps other windows from replacing a version at the same time: both would delete and create by
/// what they saw before the other one began.
fn alone(dir: &Path) -> Result<File, RpcError> {
    let path = dir.join(FILE).with_extension("json.lock");
    let held = fsutil::private_dir(dir).and_then(|()| fsutil::lock(&path, Duration::ZERO));
    held.map_err(|error| {
        if error.kind() == io::ErrorKind::TimedOut {
            let why = "A version is being replaced in another window right now, so nothing was \
                       done here. Wait until that is finished, then look again.";
            return RpcError::refused("busy", why);
        }
        RpcError::failed(format!("Nothing was done: {} {error}", path.display()))
    })
}

pub(super) async fn prepare(
    server: &Arc<Server>,
    root: &Path,
    request: Request,
) -> Result<Prepared, RpcError> {
    let place = place(server, root).await?;
    let plan = look(server, &place, &request).await?;
    let project = &place.project;
    let verb = if plan.begun.is_some() {
        "Finish replacing"
    } else {
        "Replace"
    };
    let undo = plan
        .old
        .as_ref()
        .filter(|_| plan.packages.is_empty())
        .map(|old| {
            format!(
                "Move the tag back to {}. What was published stays.",
                short(&old.commit)
            )
        });
    let preview = Preview {
        title: format!("{verb} {} in {}", plan.tag, project.path),
        care: Care::Danger,
        steps: steps(&plan, project.id),
        warnings: warnings(&plan, &server.host.paths.user_dir.join(FILE)),
        blocked: plan.blocked.clone(),
        undo,
        button: "Replace version".into(),
        confirm: Some(plan.tag.clone()),
        tasks: Vec::new(),
        alternative: alternative(&plan),
    };
    let later = Later::new(server, root, project.id);
    Ok(prepared(preview, move || run(later, request, plan)))
}

async fn run(later: Later, request: Request, shown: Plan) -> Result<Value, RpcError> {
    let server = later.server()?;
    // Held to the end, before anything is looked at again.
    let _alone = alone(&server.host.paths.user_dir)?;
    let place = later.place().await?;
    let plan = look(&server, &place, &request).await?;
    if !plan.is_as(&shown) {
        return Err(changed("The version is no longer as it was shown."));
    }
    let Place { client, project } = place;
    let mut record = plan.record(client.address().url(), &project.path);
    let dir = server.host.paths.user_dir.clone();
    // Not kept alive by this: the work may outlast the editor.
    drop(server);
    let mut save = move |record: &Record| write(&dir, record);
    let done = client
        .replace(&project, &plan, &mut record, &mut save, PAUSE)
        .await;
    outcome(&plan, done, &request, &project.url)
}

fn outcome(plan: &Plan, done: Replaced, request: &Request, url: &str) -> Result<Value, RpcError> {
    let tag = &plan.tag;
    let Some(failure) = done.failure else {
        let commit = short(&plan.commit);
        let place = done.pipeline.as_ref().map_or(url, |run| run.url.as_str());
        let next = match &done.pipeline {
            Some(run) => format!("Pipeline {} publishes it now: watch it.", run.id),
            None => "No pipeline has started yet. Check whether one runs for this tag: until \
                     then the version is not published."
                .into(),
        };
        let text = format!("{tag} is at {commit} now. {next}");
        return Ok(json!({ "text": text, "url": place }));
    };
    let mut text = failure;
    if done.done.is_empty() {
        text.push_str("\nNothing was changed.");
    } else {
        let _ = write!(text, "\nDone: {}.", done.done.join("; "));
        let _ = write!(text, "\nNot done: {}.", done.left.join("; "));
        text.push_str("\nStart the same action again to do the rest.");
    }
    let reason = if done.done.is_empty() {
        "refused"
    } else {
        "incomplete"
    };
    let mut resume = json!({
        "kind": "gitlab.replaceVersion",
        "tag": request.tag,
        "commit": plan.commit,
    });
    if let Some(packages) = &request.packages {
        resume["packages"] = json!(packages);
    }
    Err(RpcError::refused(reason, text)
        .with("done", json!(done.done))
        .with("left", json!(done.left))
        .with("resume", resume))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: &str, finished: bool) -> Record {
        let record = json!({
            "server": "https://git.example.com", "project": "platform/sdk", "tag": tag,
            "started": "2026-01-01T00:00:00Z", "oldCommit": "a", "newCommit": "b",
            "finished": finished,
        });
        serde_json::from_value(record).unwrap()
    }

    #[test]
    fn unfinished_records_are_never_dropped() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &record("begun", false)).unwrap();
        for number in 0..MAX_KEPT + 5 {
            write(dir.path(), &record(&format!("v{number}"), true)).unwrap();
        }
        let records = read(dir.path()).unwrap();
        assert_eq!(records.len(), MAX_KEPT + 1);
        assert!(records.iter().any(|one| one.tag == "begun"));
    }

    #[test]
    fn only_one_replaces_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let held = alone(dir.path()).unwrap();
        let refused = alone(dir.path()).unwrap_err();
        assert_eq!(refused.data.unwrap()["reason"], "busy");
        drop(held);
        alone(dir.path()).unwrap();
    }

    #[test]
    fn a_damaged_file_is_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), "{").unwrap();
        assert!(write(dir.path(), &record("v1", false)).is_err());
        assert_eq!(fs::read_to_string(dir.path().join(FILE)).unwrap(), "{");
    }
}
