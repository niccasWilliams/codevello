//! What lies around the jobs of a repository: the places its files take things from and
//! whether the rules let a job get there, what jobs ask of a runner, where they deliver to,
//! and which variables they use that no file gives a value.
//!
//! All of it is read from files. No server is asked: whether a runner with a tag exists, or
//! whether a variable is set in the settings of a project, is not known here and never said.

use crate::built::script;
use crate::environment::{is_public, is_public_index, Environment, Internet, Rules};
use crate::index::{Index, Snapshot};
use crate::model::{tidy, Certainty, Finding, Place};
use crate::module::Reached;
use crate::pipeline::{inherited, pipeline, place, whole_name, WrittenPipeline};
use crate::terraform::terraform;
use crate::uses::UseKind;
use codevello_gitlab::images::registry;
use codevello_gitlab::include::Workspace;
use codevello_gitlab::predefined::predefined;
use codevello_gitlab::view::{redacted, Level, View, ENTRY};
use codevello_gitlab::yaml::Node;
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, PoisonError};

const MAX_PLACES: usize = 60;
const MAX_TAKEN: usize = 8;
const MAX_NAMED_JOBS: usize = 6;
const MAX_VARIABLES: usize = 80;
const MAX_TARGETS: usize = 40;
const MAX_TAGS: usize = 40;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Around {
    /// Registries, package indexes and addresses on the web that the files name.
    pub places: Vec<Outside>,
    /// The tags jobs ask a runner for. Which runners there are is not known here.
    pub runners: Vec<Asked>,
    /// Jobs that ask for no tag.
    pub untagged: usize,
    /// Where jobs deliver to, and the environments Terraform is run for.
    pub targets: Vec<Target>,
    /// Variables the commands of jobs use, by name. Never a value.
    pub variables: Vec<Needed>,
    /// Jobs that cannot run as the rules are, each with the change that settles it.
    pub findings: Vec<Finding>,
    pub jobs: usize,
    /// An include could not be read, so there may be more of everything.
    pub incomplete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutsideKind {
    /// Images are kept there.
    Registry,
    /// Packages come from there.
    Index,
    /// A file of the pipeline is fetched from there.
    Web,
}

/// A place outside the repository that its files name.
#[derive(Debug, Clone, Serialize)]
pub struct Outside {
    pub kind: OutsideKind,
    /// The host, as it is compared.
    pub name: String,
    /// Whether jobs get there, as the rules have it. `Unknown` where no rule says.
    pub reach: Reached,
    /// One sentence that says why.
    pub why: String,
    /// What is taken from there, as written. Images only.
    pub takes: Vec<Taken>,
    /// How many more are taken than are told.
    pub more: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Taken {
    pub name: String,
    /// The rules keep jobs from this one, whatever holds for the place.
    pub blocked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Asked {
    pub tag: String,
    pub jobs: Vec<String>,
    pub more: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Target {
    pub name: String,
    /// The jobs that deliver there.
    pub jobs: Vec<String>,
    pub more: usize,
    /// The folders Terraform is run in for it.
    pub stacks: Vec<String>,
    /// `Read` where a job names it; otherwise as sure as Terraform's files are about it.
    pub certainty: Certainty,
}

/// Where a variable that jobs use gets its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Given {
    /// No file gives it one: it has to come from outside the files, such as the settings of the
    /// project or group on the server. Whether it is set there is not known here.
    Nowhere,
    /// The user entered it as one that the server sets.
    Settings,
    /// A file of the pipeline gives it one.
    File,
}

#[derive(Debug, Clone, Serialize)]
pub struct Needed {
    pub name: String,
    pub given: Given,
    /// The jobs that use it; with `Nowhere`, only those for which no file gives it a value.
    pub jobs: Vec<String>,
    pub more: usize,
    /// Where a file gives it its value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// Seen in the text of commands, which is never certain.
    pub certainty: Certainty,
}

/// Names the first few and counts the rest.
fn few(mut all: Vec<String>, most: usize) -> (Vec<String>, usize) {
    let more = all.len().saturating_sub(most);
    all.truncate(most);
    (all, more)
}

/// Whether jobs get to a registry, given what of its images the rules keep them from.
fn registry_reach(rules: &Rules, host: &str, blocked: usize, all: usize) -> (Reached, String) {
    let listed = rules.registries.is_some();
    if all > 0 && blocked == all {
        let why = if listed {
            "It is not among the registries images may come from."
        } else if is_public(host) {
            "It is on the internet, which jobs here do not reach."
        } else {
            "The rules keep jobs from it."
        };
        return (Reached::No, why.to_owned());
    }
    if blocked > 0 {
        let why = format!(
            "Only a part of it is among the registries images may come from: {blocked} of {all} images lie outside that part."
        );
        return (Reached::Yes, why);
    }
    if listed {
        let why = "It is among the registries images may come from.";
        return (Reached::Yes, why.to_owned());
    }
    open_reach(rules)
}

/// What holds for a place no rule names.
fn open_reach(rules: &Rules) -> (Reached, String) {
    let (reach, why) = match rules.internet {
        Some(Internet::Yes) => (Reached::Yes, "Jobs here reach the internet."),
        Some(Internet::Proxy) => (
            Reached::Unknown,
            "Jobs here go through a proxy. Whether it lets this through is not known.",
        ),
        Some(Internet::No) => (
            Reached::Unknown,
            "Jobs here do not reach the internet, and nobody said whether this is inside your network.",
        ),
        None => (
            Reached::Unknown,
            "Nobody said yet what jobs here reach.",
        ),
    };
    (reach, why.to_owned())
}

fn index_reach(rules: &Rules, host: &str) -> (Reached, String) {
    if rules.reaches(host) {
        let why = "It is among the hosts jobs reach.";
        return (Reached::Yes, why.to_owned());
    }
    if is_public_index(host) && rules.forbids_host(host) {
        let why = "It is a package index on the internet, which jobs here do not reach.";
        return (Reached::No, why.to_owned());
    }
    open_reach(rules)
}

/// The images the files and the jobs name, by the registry a runner would ask for them.
fn registries(
    snapshot: &Snapshot,
    written: &WrittenPipeline,
    rules: &Rules,
) -> BTreeMap<String, Vec<Taken>> {
    let own = snapshot.own();
    let mut found: BTreeMap<String, Vec<Taken>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut add = |image: String, place: Option<Place>| {
        // Somebody may have put a password into an address, and a variable decides nothing.
        let host = registry(&image).filter(|_| redacted(&image) == image);
        let Some(host) = host.map(str::to_ascii_lowercase) else {
            return;
        };
        if seen.insert(image.clone()) {
            found.entry(host).or_default().push(Taken {
                blocked: rules.forbids_image(&image),
                name: tidy(&image, 200),
                place,
            });
        }
    };
    for raw in own.uses.iter().filter(|raw| raw.kind == UseKind::Image) {
        let place = Place::inside(&own.root, &raw.path, raw.line);
        add(whole_name(raw), Some(place));
    }
    // A job that a component brings runs in an image no file here names.
    let jobs = written.stages.iter().flat_map(|stage| &stage.jobs);
    for job in jobs {
        if let Some(image) = &job.image {
            add(image.clone(), job.place.clone());
        }
    }
    found
}

fn places(snapshot: &Snapshot, written: &WrittenPipeline, rules: &Rules) -> Vec<Outside> {
    let own = snapshot.own();
    let mut places = Vec::new();
    for (host, mut takes) in registries(snapshot, written, rules) {
        let blocked = takes.iter().filter(|one| one.blocked).count();
        let (reach, why) = registry_reach(rules, &host, blocked, takes.len());
        // What is out of reach is what somebody has to see.
        takes.sort_by_key(|one| !one.blocked);
        let more = takes.len().saturating_sub(MAX_TAKEN);
        takes.truncate(MAX_TAKEN);
        places.push(Outside {
            kind: OutsideKind::Registry,
            name: host,
            reach,
            why,
            takes,
            more,
        });
    }
    for host in &own.traces.indexes {
        let (reach, why) = index_reach(rules, host);
        places.push(Outside {
            kind: OutsideKind::Index,
            name: tidy(host, 200),
            reach,
            why,
            takes: Vec::new(),
            more: 0,
        });
    }
    let hosts: BTreeSet<&str> = own.remote.iter().map(|(host, ..)| host.as_str()).collect();
    for host in hosts {
        places.push(Outside {
            kind: OutsideKind::Web,
            name: tidy(host, 200),
            reach: Reached::Unknown,
            why: "The server fetches a file of the pipeline from there, not a job. The rules for jobs say nothing about it.".to_owned(),
            takes: Vec::new(),
            more: 0,
        });
    }
    // Out of reach first, then what nobody knows.
    places.sort_by_key(|place| match place.reach {
        Reached::No => 0,
        Reached::Unknown => 1,
        Reached::Yes => 2,
    });
    places.truncate(MAX_PLACES);
    places
}

fn runners(written: &WrittenPipeline) -> (Vec<Asked>, usize) {
    let mut tags: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut untagged = 0;
    for job in written.stages.iter().flat_map(|stage| &stage.jobs) {
        untagged += usize::from(job.tags.is_empty());
        for tag in &job.tags {
            tags.entry(tag).or_default().push(job.name.clone());
        }
    }
    let asked = tags.into_iter().take(MAX_TAGS).map(|(tag, jobs)| {
        let (jobs, more) = few(jobs, MAX_NAMED_JOBS);
        Asked {
            tag: tag.to_owned(),
            jobs,
            more,
        }
    });
    (asked.collect(), untagged)
}

fn targets(snapshot: &Snapshot, written: &WrittenPipeline) -> Vec<Target> {
    let mut found: Vec<(String, Vec<String>, Vec<String>, Certainty)> = Vec::new();
    for job in written.stages.iter().flat_map(|stage| &stage.jobs) {
        let Some(name) = &job.environment else {
            continue;
        };
        match found.iter_mut().find(|(known, ..)| known == name) {
            Some((_, jobs, ..)) => jobs.push(job.name.clone()),
            None => found.push((
                name.clone(),
                vec![job.name.clone()],
                Vec::new(),
                Certainty::Read,
            )),
        }
    }
    let read = terraform(snapshot);
    for unit in read.units().iter().filter(|unit| unit.role == "stack") {
        for environment in unit.environments {
            let stack = tidy(unit.name, 120);
            match found
                .iter_mut()
                .find(|(known, ..)| *known == environment.name)
            {
                Some((_, _, stacks, _)) => stacks.push(stack),
                None => found.push((
                    environment.name.clone(),
                    Vec::new(),
                    vec![stack],
                    environment.certainty,
                )),
            }
        }
    }
    found.truncate(MAX_TARGETS);
    let targets = found
        .into_iter()
        .map(|(name, jobs, mut stacks, certainty)| {
            let (jobs, more) = few(jobs, MAX_NAMED_JOBS);
            stacks.dedup();
            stacks.truncate(MAX_NAMED_JOBS);
            Target {
                name,
                jobs,
                more,
                stacks,
                certainty,
            }
        });
    targets.collect()
}

/// What a shell or a runner sets itself, and nobody has to.
const SET_ANYWAY: [&str; 24] = [
    "BASH",
    "BASH_SOURCE",
    "BASH_VERSION",
    "EUID",
    "HOME",
    "HOSTNAME",
    "IFS",
    "LANG",
    "LC_ALL",
    "LINENO",
    "LOGNAME",
    "OLDPWD",
    "OSTYPE",
    "PATH",
    "PIPESTATUS",
    "PPID",
    "PWD",
    "RANDOM",
    "SECONDS",
    "SHELL",
    "TERM",
    "TMPDIR",
    "UID",
    "USER",
];

/// The variables a text reads, written as `$NAME` or `${NAME}`. `$$` is a dollar sign to the
/// server, and a name in small letters belongs to the script.
fn read_in(text: &str) -> Vec<&str> {
    static USED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\$\{?([A-Z][A-Z0-9_]{2,})\b").expect("the pattern is valid"));
    let names = USED.captures_iter(text).filter_map(|found| {
        let all = found.get(0)?;
        let is_escaped = text[..all.start()].ends_with(['$', '\\']);
        found
            .get(1)
            .filter(|_| !is_escaped)
            .map(|name| name.as_str())
    });
    names.collect()
}

/// The names a script gives a value itself.
fn set_in(text: &str) -> BTreeSet<&str> {
    static SET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:\b([A-Z][A-Z0-9_]*)=|\bfor\s+([A-Z][A-Z0-9_]*)\s+in\b|\bread\s+(?:-\w+\s+)*([A-Z][A-Z0-9_]*))",
        )
        .expect("the pattern is valid")
    });
    let names = SET.captures_iter(text).filter_map(|found| {
        let name = (1..=3).find_map(|group| found.get(group))?;
        Some(name.as_str())
    });
    names.collect()
}

/// Whether the server or the runner sets it for every job.
fn is_set_anyway(name: &str) -> bool {
    predefined(name).is_some()
        || ["CI_", "GITLAB_", "FF_", "RUNNER_"]
            .iter()
            .any(|start| name.starts_with(start))
        || SET_ANYWAY.contains(&name)
}

/// The lines a job runs: before, in and after its script.
fn commands(view: &View, node: &Node) -> String {
    let before = inherited(&view.pipeline, node, "before_script");
    let mut lines = script(before, node);
    let after = inherited(&view.pipeline, node, "after_script");
    let after = after.map(|node| node.items()).unwrap_or_default();
    lines.extend(
        after
            .iter()
            .flat_map(|line| line.items())
            .filter_map(|line| line.text()),
    );
    lines.join("\n")
}

#[derive(Default)]
struct Use {
    /// Jobs in which no file gives it a value.
    lacking: Vec<String>,
    given: Vec<String>,
    level: Option<Given>,
    place: Option<Place>,
}

fn variables(workspace: &Workspace, view: &View) -> Vec<Needed> {
    let mut found: BTreeMap<String, Use> = BTreeMap::new();
    let names = view.pipeline.jobs().map(|(name, _)| name);
    for name in names.filter(|name| !name.starts_with('.')) {
        let Some(job) = view.pipeline.job(name) else {
            continue;
        };
        let node = view.pipeline.without_references(&job.node);
        let text = commands(view, &node);
        let own = set_in(&text);
        let known = workspace.variables(view, Some(name));
        let used: BTreeSet<&str> = read_in(&text).into_iter().collect();
        for variable in used {
            if own.contains(variable) || is_set_anyway(variable) {
                continue;
            }
            let entry = found.entry(variable.to_owned()).or_default();
            match known.iter().find(|one| one.name == variable) {
                Some(one) => {
                    let given = if one.level == Level::Settings {
                        Given::Settings
                    } else {
                        Given::File
                    };
                    entry.level = Some(entry.level.map_or(given, |level| level.max(given)));
                    if entry.place.is_none() {
                        entry.place = one.span.and_then(|span| place(workspace, span));
                    }
                    entry.given.push(name.to_owned());
                }
                None => entry.lacking.push(name.to_owned()),
            }
        }
    }
    let mut needed: Vec<Needed> = found
        .into_iter()
        .map(|(name, usage)| {
            let nowhere = !usage.lacking.is_empty();
            let given = if nowhere {
                Given::Nowhere
            } else {
                usage.level.unwrap_or(Given::File)
            };
            let jobs = if nowhere { usage.lacking } else { usage.given };
            let (jobs, more) = few(jobs, MAX_NAMED_JOBS);
            Needed {
                name,
                given,
                jobs,
                more,
                place: usage.place.filter(|_| !nowhere),
                certainty: Certainty::Guessed,
            }
        })
        .collect();
    needed.sort_by(|a, b| (a.given, &a.name).cmp(&(b.given, &b.name)));
    needed.truncate(MAX_VARIABLES);
    needed
}

/// What lies around the jobs of the repository of `snapshot`, under the rules of `environment`.
pub fn around(index: &Index, snapshot: &Snapshot, environment: &Environment) -> Around {
    let written = pipeline(index, snapshot, environment);
    let (runners, untagged) = runners(&written);
    let own = snapshot.own();
    let workspace = index.workspace(&own.root);
    let mut workspace = workspace.lock().unwrap_or_else(PoisonError::into_inner);
    workspace.set_repos(snapshot.repos());
    let view = workspace.view(&own.root.join(ENTRY));
    let variables = view.map(|view| variables(&workspace, &view));
    let out_of_reach = |finding: &&Finding| finding.id == "image-not-reachable";
    Around {
        places: places(snapshot, &written, &environment.rules),
        runners,
        untagged,
        targets: targets(snapshot, &written),
        variables: variables.unwrap_or_default(),
        findings: (written.findings.iter())
            .filter(out_of_reach)
            .cloned()
            .collect(),
        jobs: written.jobs(),
        incomplete: written.incomplete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_capitals_after_a_dollar_is_read_and_an_escaped_one_is_not() {
        let text = "curl -H \"Authorization: $DEPLOY_TOKEN\" ${API_URL}/v1 $$NOT_ONE \\$NOR_THIS $lower $AB";
        assert_eq!(read_in(text), ["DEPLOY_TOKEN", "API_URL"]);
    }

    #[test]
    fn what_a_script_sets_itself_is_not_asked_of_anybody() {
        let text = "export TARGET=prod\nfor HOST in a b; do echo $HOST; done\nread -r ANSWER\nVERSION=$(cat version)";
        let set: Vec<_> = set_in(text).into_iter().collect();
        assert_eq!(set, ["ANSWER", "HOST", "TARGET", "VERSION"]);
    }

    #[test]
    fn what_the_server_sets_for_every_job_is_not_asked_of_anybody() {
        assert!(is_set_anyway("CI_COMMIT_SHA"));
        assert!(is_set_anyway("CI_SOMETHING_NEW"));
        assert!(is_set_anyway("HOME"));
        assert!(is_set_anyway("KUBECONFIG"));
        assert!(!is_set_anyway("DEPLOY_TOKEN"));
    }

    #[test]
    fn a_registry_no_rule_names_is_not_called_out_of_reach() {
        let none = Rules::default();
        assert_eq!(registry_reach(&none, "docker.io", 0, 2).0, Reached::Unknown);
        let closed = Rules {
            internet: Some(Internet::No),
            ..Rules::default()
        };
        assert_eq!(registry_reach(&closed, "docker.io", 2, 2).0, Reached::No);
        let inner = registry_reach(&closed, "registry.example.com", 0, 1);
        assert_eq!(inner.0, Reached::Unknown);
        let listed = Rules {
            registries: Some(vec!["registry.example.com/base".to_owned()]),
            ..closed
        };
        assert_eq!(
            registry_reach(&listed, "registry.example.com", 0, 1).0,
            Reached::Yes
        );
        let part = registry_reach(&listed, "registry.example.com", 1, 3);
        assert_eq!(part.0, Reached::Yes);
        assert!(part.1.contains("1 of 3"), "{}", part.1);
    }

    #[test]
    fn a_package_index_is_out_of_reach_only_where_the_rules_say_so() {
        let closed = Rules {
            internet: Some(Internet::No),
            reachable: Some(vec!["packages.example.com".to_owned()]),
            ..Rules::default()
        };
        assert_eq!(index_reach(&closed, "pypi.org").0, Reached::No);
        assert_eq!(index_reach(&closed, "packages.example.com").0, Reached::Yes);
        assert_eq!(
            index_reach(&closed, "other.example.com").0,
            Reached::Unknown
        );
        let proxy = Rules {
            internet: Some(Internet::Proxy),
            ..Rules::default()
        };
        assert_eq!(index_reach(&proxy, "pypi.org").0, Reached::Unknown);
        assert_eq!(
            index_reach(&Rules::default(), "pypi.org").0,
            Reached::Unknown
        );
    }
}
