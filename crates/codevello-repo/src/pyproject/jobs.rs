//! What the pipeline uses of a `pyproject.toml`: which job installs from it, runs a tool it
//! sets up, builds or publishes the package. Read from the lines of the scripts. Where only a
//! name says what a job is for, that is a guess and called one.

use super::clean;
use crate::index::{Index, Snapshot};
use crate::jobs::{purposes, Purpose};
use crate::model::{Certainty, Place};
use codevello_gitlab::view::ENTRY;
use codevello_gitlab::yaml::Node;
use regex::Regex;
use serde::Serialize;
use std::sync::{Arc, LazyLock, PoisonError};

const MAX_JOBS: usize = 1_000;
const MAX_USES: usize = 200;
const MAX_LINE: usize = 140;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pipeline {
    pub entry: Place,
    /// An include could not be read, so there may be more jobs.
    pub incomplete: bool,
    pub uses: Vec<JobUse>,
    /// There were more than are listed.
    pub more: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Does {
    Install,
    Test,
    Lint,
    Format,
    Types,
    /// Runs a tool of another kind.
    Check,
    Build,
    Publish,
    /// Starts a command the file names.
    Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PartKind {
    Group,
    Extra,
    Tool,
    Command,
    Build,
    Project,
}

/// The part of the file a job uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub kind: PartKind,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobUse {
    pub job: String,
    pub does: Does,
    pub says: String,
    /// The line of the script that shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<String>,
    pub certainty: Certainty,
    /// `None` for a job that is not in a file on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The repository a job comes from, if it is another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub about: Vec<Part>,
}

/// What the file holds that a job can use.
#[derive(Debug, Default)]
pub(crate) struct Has {
    /// The keys below `tool`.
    pub tools: Vec<String>,
    pub groups: Vec<String>,
    pub extras: Vec<String>,
    pub commands: Vec<String>,
    pub is_built: bool,
    pub is_named: bool,
    /// The folder of the file inside the repository, with `/`; empty at its top.
    pub folder: String,
}

/// What one line says, before it is known whose job it is.
struct Seen {
    does: Does,
    says: String,
    about: Vec<Part>,
}

fn part(kind: PartKind, name: &str) -> Part {
    let name = name.to_owned();
    Part { kind, name }
}

/// The programs of the tools that read their settings from `pyproject.toml`.
const PROGRAMS: &[(&str, &str, &str, Does)] = &[
    ("ruff", "Ruff", r"ruff", Does::Lint),
    ("black", "Black", r"black", Does::Format),
    ("isort", "isort", r"isort", Does::Format),
    ("mypy", "mypy", r"d?mypy", Does::Types),
    ("pyright", "Pyright", r"pyright", Does::Types),
    ("basedpyright", "basedpyright", r"basedpyright", Does::Types),
    ("ty", "ty", r"ty check", Does::Types),
    ("pytest", "pytest", r"pytest|py\.test", Does::Test),
    ("coverage", "Coverage.py", r"coverage", Does::Test),
    ("tox", "tox", r"tox", Does::Test),
    ("nox", "Nox", r"nox", Does::Test),
    ("pylint", "Pylint", r"pylint", Does::Lint),
    ("flake8", "Flake8", r"flake8", Does::Lint),
    ("bandit", "Bandit", r"bandit", Does::Check),
    ("codespell", "codespell", r"codespell", Does::Check),
    ("deptry", "deptry", r"deptry", Does::Check),
    ("vulture", "Vulture", r"vulture", Does::Check),
    ("commitizen", "Commitizen", r"cz", Does::Check),
    ("towncrier", "towncrier", r"towncrier", Does::Check),
    (
        "semantic_release",
        "semantic-release",
        r"semantic-release",
        Does::Publish,
    ),
    ("poe", "Poe the Poet", r"poe", Does::Run),
    ("taskipy", "taskipy", r"task", Does::Run),
];

/// `words` as a program in a line: it may stand behind `uv run`, a path or a `&&`.
fn program(words: &str) -> Regex {
    let pattern = format!(r"(?:^|[\s/;&|(])(?:{words})(?:$|[\s;&|)@:])");
    Regex::new(&pattern).expect("the pattern is valid")
}

fn named(names: &[&str], one: &str, many: &str) -> String {
    let listed: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    let noun = if names.len() == 1 { one } else { many };
    format!("{noun} {}", listed.join(", "))
}

/// `dev,docs` as the names in it.
fn several(names: Option<&str>) -> Vec<&str> {
    let names = names.unwrap_or_default().split([',', ' ']);
    names.filter(|name| !name.is_empty()).collect()
}

/// What `uv sync --group dev` and the like install, from the words behind the command.
fn installed(program: &str, arguments: &str, has: &Has) -> Option<Seen> {
    let words: Vec<&str> = arguments
        .split_whitespace()
        .map(|word| word.trim_matches(['"', '\'']))
        .collect();
    let is_pip = program.contains("pip");
    let mut with: Vec<&str> = Vec::new();
    let mut only: Vec<&str> = Vec::new();
    let mut without: Vec<&str> = Vec::new();
    let mut extras: Vec<&str> = Vec::new();
    let mut notes: Vec<&str> = Vec::new();
    let mut is_about_here = !is_pip;
    let mut at = 0;
    while at < words.len() {
        let (word, value) = match words[at].split_once('=') {
            Some((word, value)) if word.starts_with('-') => (word, Some(value)),
            _ => (words[at], None),
        };
        let mut next = || {
            value.or_else(|| {
                at += 1;
                words.get(at).copied()
            })
        };
        match word {
            "--group" | "--with" | "-G" => {
                is_about_here = true;
                with.extend(several(next()));
            }
            "--only-group" | "--only" => only.extend(several(next())),
            "--no-group" | "--without" => without.extend(several(next())),
            "--extra" | "--extras" | "-E" => extras.extend(several(next())),
            "--all-extras" => notes.push("with every optional part"),
            "--all-groups" => notes.push("with every group"),
            "--no-dev" | "--prod" | "--production" => without.push("dev"),
            "--only-dev" => only.push("dev"),
            "--frozen" | "--locked" | "--no-update" | "--frozen-lockfile" => {
                notes.push("as the lock file has them");
            }
            "--no-root" | "--no-install-project" | "--no-self" => {
                notes.push("not the project itself");
            }
            "." | "-e." => is_about_here = true,
            word if word.starts_with(".[") => {
                is_about_here = true;
                let inside = word.trim_start_matches(".[").trim_end_matches(']');
                extras.extend(several(Some(inside)));
            }
            word if word.ends_with("pyproject.toml") => is_about_here = true,
            _ => {}
        }
        at += 1;
    }
    // `pip install ruff` takes nothing from this file.
    if !is_about_here {
        return None;
    }
    let mut says = "installs the dependencies".to_owned();
    let mut about = Vec::new();
    let mut add = |names: &[&str], lead: &str, kind: PartKind, known: &[String]| {
        if names.is_empty() {
            return;
        }
        let (one, many) = match kind {
            PartKind::Extra => ("optional part", "optional parts"),
            _ => ("group", "groups"),
        };
        says = format!("{says}, {lead} the {}", named(names, one, many));
        let here = names
            .iter()
            .filter(|name| known.iter().any(|one| one == *name));
        about.extend(here.map(|name| part(kind, name)));
    };
    add(&with, "with", PartKind::Group, &has.groups);
    add(&only, "only", PartKind::Group, &has.groups);
    add(&extras, "with", PartKind::Extra, &has.extras);
    add(&without, "without", PartKind::Group, &has.groups);
    for note in notes {
        says = format!("{says}, {note}");
    }
    Some(Seen {
        does: Does::Install,
        says,
        about,
    })
}

/// What a line of a script uses of the file.
fn read(line: &str, has: &Has, found: &mut Vec<Seen>) {
    static INSTALL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:^|[\s;&|(])(uv sync|uv pip install|pip3? install|python3? -m pip install|poetry install|poetry sync|pdm install|pdm sync)\b([^;&|]*)",
        )
        .expect("the pattern is valid")
    });
    static BUILD: LazyLock<Regex> = LazyLock::new(|| {
        program(r"(?:uv|poetry|hatch|pdm|flit) build|python3? -m build|pip3? wheel")
    });
    static PUBLISH: LazyLock<Regex> =
        LazyLock::new(|| program(r"(?:uv|poetry|hatch|pdm|flit) publish|twine upload"));
    static RUN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[\s;&|(])(?:uv|poetry|pdm|hatch) run\s+(?:-\S+\s+)*([\w.\-:]+)")
            .expect("the pattern is valid")
    });
    static TOOLS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        let programs = PROGRAMS.iter();
        programs.map(|(_, _, words, _)| program(words)).collect()
    });
    static FORMATS: LazyLock<Regex> = LazyLock::new(|| program("ruff format"));
    for install in INSTALL.captures_iter(line) {
        found.extend(installed(&install[1], &install[2], has));
    }
    // What is installed is named, not run: `pip install ruff` starts no Ruff.
    let line = &*INSTALL.replace_all(line, " ");
    for ((key, name, _, does), runs) in PROGRAMS.iter().zip(TOOLS.iter()) {
        let is_set_up = has.tools.iter().any(|tool| tool == key);
        if !is_set_up || !runs.is_match(line) {
            continue;
        }
        let does = match *key {
            "ruff" if FORMATS.is_match(line) => Does::Format,
            _ => *does,
        };
        found.push(Seen {
            does,
            says: format!("runs {name}"),
            about: vec![part(PartKind::Tool, key)],
        });
    }
    // `pytest --cov` measures with what `tool.coverage` says.
    let measures = line.contains("--cov") && has.tools.iter().any(|tool| tool == "coverage");
    if measures {
        found.push(Seen {
            does: Does::Test,
            says: "measures what the tests reach".to_owned(),
            about: vec![part(PartKind::Tool, "coverage")],
        });
    }
    if has.is_built && BUILD.is_match(line) {
        found.push(Seen {
            does: Does::Build,
            says: "builds the package".to_owned(),
            about: vec![part(PartKind::Build, "")],
        });
    }
    if has.is_named && PUBLISH.is_match(line) {
        found.push(Seen {
            does: Does::Publish,
            says: "publishes the package".to_owned(),
            about: vec![part(PartKind::Project, "")],
        });
    }
    for run in RUN.captures_iter(line) {
        // Hatch names the environment in front: `docs:build`.
        let asked = run[1].rsplit(':').next().unwrap_or(&run[1]);
        if let Some(command) = has.commands.iter().find(|command| *command == asked) {
            found.push(Seen {
                does: Does::Run,
                says: format!("starts the command `{command}`"),
                about: vec![part(PartKind::Command, command)],
            });
        }
    }
}

/// What a job is for by its name alone, or by what it asks `make` for. `known` is what its
/// script showed already.
fn guessed(name: &str, node: &Arc<Node>, has: &Has, known: &[Does]) -> Vec<Seen> {
    let set_up = |keys: &[&'static str]| {
        let mut keys = keys.iter();
        keys.find(|key| has.tools.iter().any(|tool| tool == *key))
            .copied()
    };
    let mut found: Vec<Seen> = Vec::new();
    for (purpose, is_seen) in purposes(name, node) {
        if is_seen {
            continue;
        }
        let (does, says, tool) = match purpose {
            Purpose::Tests => (
                Does::Test,
                "probably runs the tests",
                set_up(&["pytest", "tox", "nox", "coverage"]),
            ),
            Purpose::Lint => (
                Does::Lint,
                "probably looks for mistakes in the code",
                set_up(&["ruff", "pylint", "flake8"]),
            ),
            Purpose::Types => (
                Does::Types,
                "probably checks types",
                set_up(&["mypy", "pyright", "basedpyright", "ty"]),
            ),
            Purpose::Format => (
                Does::Format,
                "probably checks the formatting",
                set_up(&["ruff", "black", "isort"]),
            ),
            Purpose::Publish if has.is_named && has.is_built => {
                (Does::Publish, "probably publishes the package", None)
            }
            _ => continue,
        };
        let about = match (does, tool) {
            (Does::Publish, _) => vec![part(PartKind::Project, "")],
            (_, Some(tool)) => vec![part(PartKind::Tool, tool)],
            // Nothing in the file that such a job would use.
            (_, None) => continue,
        };
        if !known.contains(&does) && found.iter().all(|seen| seen.does != does) {
            let says = says.to_owned();
            found.push(Seen { does, says, about });
        }
    }
    found
}

/// The lines of everything a job runs.
fn script(node: &Arc<Node>, default: Option<&Arc<Node>>) -> Vec<String> {
    fn lines(node: &Arc<Node>, depth: usize, into: &mut Vec<String>) {
        for item in node.items() {
            match item.text() {
                Some(text) => into.extend(text.lines().map(str::to_owned)),
                None if depth < 3 => lines(item, depth + 1, into),
                None => {}
            }
        }
    }
    let mut all = Vec::new();
    for key in ["before_script", "script", "after_script"] {
        let own = node.get(key);
        let inherited = default.and_then(|default| default.get(key));
        if let Some(part) = own.or(inherited.filter(|_| key != "script")) {
            lines(part, 0, &mut all);
        }
    }
    all
}

/// Whether a script works in `folder`: it goes there, or names it for a program.
fn works_in(lines: &[String], folder: &str) -> bool {
    let is_part = |c: char| c.is_alphanumeric() || "_-.".contains(c);
    lines.iter().any(|line| {
        line.match_indices(folder).any(|(at, _)| {
            let before = &line[..at];
            let before = before.strip_suffix("./").unwrap_or(before);
            let before = before.chars().next_back();
            let after = line[at + folder.len()..].chars().next();
            before.is_none_or(|c| !is_part(c) && c != '/') && after.is_none_or(|c| !is_part(c))
        })
    })
}

/// The jobs that use something of the file, in the order of the pipeline. `None` without a
/// pipeline.
pub(crate) fn pipeline(index: &Index, snapshot: &Snapshot, has: &Has) -> Option<Pipeline> {
    let own = &snapshot.own;
    let workspace = index.workspace(&own.root);
    let mut workspace = workspace.lock().unwrap_or_else(PoisonError::into_inner);
    workspace.set_repos(snapshot.repos());
    let path = own.root.join(ENTRY);
    let view = workspace.view(&path)?;
    let names: Vec<String> = (view.pipeline.jobs())
        .map(|(name, _)| name)
        .filter(|name| !name.starts_with('.'))
        .map(str::to_owned)
        .collect();
    let mut answer = Pipeline {
        entry: Place::new(&path, None),
        incomplete: !view.pipeline.is_whole() || names.len() > MAX_JOBS,
        uses: Vec::new(),
        more: 0,
    };
    let default = view.pipeline.get("default");
    for name in names.iter().take(MAX_JOBS) {
        let Some(job) = view.pipeline.job(name) else {
            continue;
        };
        let node = view.pipeline.without_references(&job.node);
        let lines = script(&node, default);
        let mut found: Vec<(Seen, Option<&String>)> = Vec::new();
        for line in &lines {
            let mut seen = Vec::new();
            read(line, has, &mut seen);
            found.extend(seen.into_iter().map(|seen| (seen, Some(line))));
        }
        let known: Vec<Does> = found.iter().map(|(seen, _)| seen.does).collect();
        let guesses = guessed(name, &node, has, &known);
        // In a folder of its own, a job counts for sure only if it works there.
        let is_here = has.folder.is_empty() || works_in(&lines, &has.folder);
        let key = view.pipeline.definitions(name).last();
        let key = key.map(|one| one.key_span);
        let origin = key.and_then(|key| view.place(key.file));
        let from = origin
            .filter(|(site, ..)| site.root != view.site.root)
            .and_then(|(site, ..)| Some(site.repo.as_ref()?.label()));
        let place = key.and_then(|key| crate::pipeline::place(&workspace, key));
        let uses = (found.into_iter())
            .map(|(seen, line)| (seen, line, is_here))
            .chain(guesses.into_iter().map(|seen| (seen, None, false)));
        for (seen, line, is_read) in uses {
            let same = |known: &JobUse| {
                known.job == *name && known.does == seen.does && known.says == seen.says
            };
            if answer.uses.iter().any(same) {
                continue;
            }
            if answer.uses.len() >= MAX_USES {
                answer.more += 1;
                continue;
            }
            answer.uses.push(JobUse {
                job: clean(name, 80),
                does: seen.does,
                says: seen.says,
                runs: line.map(|line| clean(line.trim(), MAX_LINE)),
                certainty: if is_read {
                    Certainty::Read
                } else {
                    Certainty::Guessed
                },
                place: place.clone(),
                from: from.as_deref().map(|from| clean(from, 80)),
                about: seen.about,
            });
        }
    }
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has() -> Has {
        let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        Has {
            tools: owned(&["ruff", "pytest", "coverage", "mypy"]),
            groups: owned(&["dev", "docs"]),
            extras: owned(&["http"]),
            commands: owned(&["serve"]),
            is_built: true,
            is_named: true,
            folder: String::new(),
        }
    }

    fn seen(line: &str) -> Vec<(Does, String, Vec<String>)> {
        let mut found = Vec::new();
        read(line, &has(), &mut found);
        let told = found.into_iter().map(|seen| {
            let about = seen.about.into_iter().map(|part| part.name);
            (seen.does, seen.says, about.collect())
        });
        told.collect()
    }

    fn one(does: Does, says: &str, about: &[&str]) -> Vec<(Does, String, Vec<String>)> {
        let about = about.iter().map(|name| (*name).to_owned()).collect();
        vec![(does, says.to_owned(), about)]
    }

    #[test]
    fn a_line_of_a_script_says_what_it_uses() {
        assert_eq!(
            seen("uv sync --frozen --group dev --no-group docs --extra http"),
            one(
                Does::Install,
                "installs the dependencies, with the group `dev`, with the optional part `http`, without the group `docs`, as the lock file has them",
                &["dev", "http", "docs"]
            )
        );
        assert_eq!(
            seen("poetry install --with=dev,docs --no-root"),
            one(
                Does::Install,
                "installs the dependencies, with the groups `dev`, `docs`, not the project itself",
                &["dev", "docs"]
            )
        );
        assert_eq!(
            seen("pip install -e '.[http,other]'"),
            one(
                Does::Install,
                "installs the dependencies, with the optional parts `http`, `other`",
                &["http"]
            )
        );
        assert_eq!(seen("pip install ruff"), []);
        assert_eq!(
            seen("cd api && uv run ruff format --check ."),
            one(Does::Format, "runs Ruff", &["ruff"])
        );
        assert_eq!(
            seen("uv run pytest -q --cov"),
            [
                one(Does::Test, "runs pytest", &["pytest"]),
                one(Does::Test, "measures what the tests reach", &["coverage"])
            ]
            .concat()
        );
        assert_eq!(
            seen("uv build"),
            one(Does::Build, "builds the package", &[""])
        );
        assert_eq!(
            seen("uv publish --index internal"),
            one(Does::Publish, "publishes the package", &[""])
        );
        assert_eq!(
            seen("uv run --frozen serve --port 80"),
            one(Does::Run, "starts the command `serve`", &["serve"])
        );
        // A tool the file says nothing about, and a word that only looks like a program.
        assert_eq!(seen("uv run black . && echo mypyc"), []);
    }

    #[test]
    fn a_folder_counts_where_a_script_goes_there() {
        let lines = |text: &str| vec![text.to_owned()];
        assert!(works_in(
            &lines("cd services/api && uv sync"),
            "services/api"
        ));
        assert!(works_in(
            &lines("uv sync --project services/api"),
            "services/api"
        ));
        assert!(works_in(&lines("uv sync --directory ./api/"), "api"));
        assert!(!works_in(
            &lines("cd services/api-v2 && uv sync"),
            "services/api"
        ));
        assert!(!works_in(&lines("uv sync"), "api"));
    }
}
