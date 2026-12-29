//! One look at a repository: what it is, and what needs attention first.

use crate::environment::Environment;
use crate::index::{Index, Snapshot};
use crate::model::{sort_findings, Certainty, Finding, RepositoryKind, Severity};
use crate::pipeline::{blocked_images, pipeline, whole_name, Replacements};
use crate::uses::{own_uses, users, Pin, State, UseKind, VersionUse};
use serde::Serialize;
use serde_json::json;

const MAX_FINDINGS: usize = 50;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub kind: RepositoryKind,
    pub kind_certainty: Certainty,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub environment: Environment,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub counts: Counts,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Counts {
    pub jobs: usize,
    pub includes: usize,
    pub outdated: usize,
    pub users: usize,
}

pub fn overview(index: &Index, snapshot: &Snapshot, environment: Environment) -> Overview {
    let own = &snapshot.own;
    let written = pipeline(index, snapshot, &environment);
    let uses = own_uses(snapshot);
    let mut folders: Vec<_> = users(snapshot)
        .into_iter()
        .map(|user| user.folder)
        .collect();
    folders.sort();
    folders.dedup();

    let mut findings = environment.findings.clone();
    let counts = Counts {
        jobs: written.jobs(),
        includes: written.includes,
        outdated: uses
            .iter()
            .filter(|one| one.state == State::Outdated)
            .count(),
        users: folders.len(),
    };
    // Images in files no pipeline of this repository includes, such as a Dockerfile or a
    // template for others.
    let known: Vec<_> = written
        .findings
        .iter()
        .filter_map(|one| one.place.clone())
        .collect();
    let fixes = Replacements::new(snapshot, &environment);
    for raw in blocked_images(own, &environment) {
        let place = crate::Place::inside(&own.root, &raw.path, raw.line);
        if !known.contains(&place) {
            let image = whole_name(raw);
            let finding = fixes.finding("", &image, Some(place));
            let text = finding.text.replacen(
                "The job `` cannot get its image.",
                "This image is out of reach.",
                1,
            );
            findings.push(Finding { text, ..finding });
        }
    }
    findings.extend(written.findings);
    findings.extend(crate::terraform::findings(own));
    findings.extend(uses.iter().filter_map(of_version));
    sort_findings(&mut findings, MAX_FINDINGS);
    Overview {
        name: own
            .label()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned(),
        project: own.project().map(str::to_owned),
        host: own.host().map(str::to_owned),
        kind: own.kind,
        kind_certainty: own.certainty,
        description: own.description.clone(),
        environment,
        version: own.version().map(|version| version.tag.clone()),
        counts,
        findings,
    }
}

/// What to say about one version. Images are left out: nothing local says which is the newest,
/// and `latest` in a job is somebody's decision.
pub(crate) fn of_version(usage: &VersionUse) -> Option<Finding> {
    let name = &usage.name;
    let written = usage.written.as_deref().unwrap_or("");
    let newest = usage.newest.as_ref();
    let fix = |label: String, to: &str| json!({ "kind": "repo.changeVersion", "use": usage.id, "to": to, "label": label });
    if usage.kind == UseKind::Image {
        return None;
    }
    if usage.kind == UseKind::Provider {
        // One finding for a stack without a lock file says it for all of its providers, and that
        // there is a newer one only counts for who looks at the versions.
        let is_wrong = usage.state == State::Missing;
        return is_wrong.then(|| {
            let text = match &usage.locked {
                Some(held) => format!("The lock file holds `{held}` of `{name}`, and `{written}` does not admit it: `terraform init` stops."),
                None => format!("The lock file does not have `{name}`: `terraform init` stops where it may not change that file."),
            };
            let finding = Finding::new("lock-file-behind", Severity::Warning, text);
            finding.at(usage.place.clone())
        });
    }
    let mut finding = match usage.state {
        State::Missing => {
            let text = format!("`{name}` has no `{written}`, as far as your local copy knows. Fetch there, or choose a version that exists.");
            Finding::new("version-not-found", Severity::Warning, text)
        }
        State::Outdated => {
            let newest = newest?;
            let text = format!("`{name}` is used in `{written}`, and the newest version is `{newest}`, as last fetched.");
            Finding::new("version-outdated", Severity::Note, text)
        }
        State::Moving => {
            let what = match &usage.written {
                Some(written) => format!("follows `{written}`"),
                None if usage.pin == Pin::Latest => "has no version".to_owned(),
                None => "follows the default branch".to_owned(),
            };
            let text =
                format!("`{name}` {what}, so your pipeline can change without you changing it.");
            Finding::new("version-moving", Severity::Note, text)
        }
        _ => return None,
    };
    if let Some(newest) = newest.filter(|_| usage.state != State::Missing) {
        finding.fix = Some(fix(format!("Change to {newest}"), newest));
    }
    finding.place = Some(usage.place.clone());
    Some(finding)
}
