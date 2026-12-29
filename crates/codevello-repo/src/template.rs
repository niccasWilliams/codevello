//! Which repository shows how the others of its kind should look, and who says so.
//!
//! The user names it for a folder, a team in the shared file, value by value like the rules for
//! jobs. A shared file is not trusted: it names a project and never a folder, and a project counts
//! only among the repositories that are looked at anyway.

use crate::environment::{Shared, SHARED_FILE};
use crate::facts::Facts;
use crate::index::{Index, Snapshot};
use crate::model::{tidy, Certainty, RepositoryKind};
use crate::plan::{Plan, Step};
use crate::store::{self, Private, PRIVATE_FILE};
use crate::{Error, Origin};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const TEMPLATES: &str = "templates";
pub(crate) const INTENDED: &str = "intended";
pub(crate) const STANDARD: &str = "standard";
const MAX_INTENDED: usize = 500;
const MAX_PATTERNS: usize = 100;
const MAX_NAME: usize = 300;
const MAX_REASON: usize = 300;
const MAX_CANDIDATES: usize = 10;

const KINDS: [(&str, RepositoryKind); 5] = [
    ("application", RepositoryKind::Application),
    ("library", RepositoryKind::Library),
    ("component", RepositoryKind::Component),
    ("infrastructure", RepositoryKind::Infrastructure),
    ("unknown", RepositoryKind::Unknown),
];

/// Reads the kind of repository an editor names.
pub fn kind_from(word: &str) -> Option<RepositoryKind> {
    let found = KINDS.iter().find(|(known, _)| *known == word);
    found.map(|(_, kind)| *kind)
}

fn word_of(kind: RepositoryKind) -> &'static str {
    let found = KINDS.iter().find(|(_, known)| *known == kind);
    found.map_or("unknown", |(word, _)| word)
}

/// The words for all repositories of a kind.
fn plural(kind: RepositoryKind) -> &'static str {
    match kind {
        RepositoryKind::Application => "applications",
        RepositoryKind::Library => "libraries",
        RepositoryKind::Component => "component repositories",
        RepositoryKind::Infrastructure => "infrastructure repositories",
        RepositoryKind::Unknown => "repositories of no known kind",
    }
}

/// How a template is named: by its project, so that it is found wherever it is checked out, or by
/// its folder if it has no remote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TemplateName {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

impl TemplateName {
    /// `None` for what names nothing, or names it in a way no project is called.
    pub(crate) fn read(value: &Value) -> Option<Self> {
        let text = |key: &str| value.get(key).and_then(Value::as_str);
        let plain = |text: &str, more: &str| {
            !text.is_empty()
                && text.len() <= MAX_NAME
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
        };
        if let Some(project) = text("project") {
            let project = project.trim_matches('/');
            let is_path = plain(project, "._-/") && project.contains('/');
            let host = text("host").map(str::to_ascii_lowercase);
            let is_host = host.as_deref().is_none_or(|host| plain(host, ".-:"));
            return (is_path && is_host).then(|| Self {
                project: Some(project.to_owned()),
                host,
                folder: None,
            });
        }
        let folder = text("folder").filter(|folder| Path::new(folder).is_absolute())?;
        Some(Self {
            folder: Some(folder.to_owned()),
            ..Self::default()
        })
    }

    pub(crate) fn of(facts: &Facts) -> Self {
        match facts.project() {
            Some(project) => Self {
                project: Some(project.to_owned()),
                host: facts.host().map(str::to_owned),
                folder: None,
            },
            None => Self {
                folder: Some(facts.root.to_string_lossy().into_owned()),
                ..Self::default()
            },
        }
    }

    fn label(&self) -> String {
        let name = self.project.as_ref().or(self.folder.as_ref());
        tidy(name.map_or("", String::as_str), MAX_NAME)
    }
}

pub(crate) type Templates = BTreeMap<RepositoryKind, TemplateName>;

/// A difference somebody declared as meant to be there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Intended {
    pub difference: String,
    pub reason: Option<String>,
}

/// What a template says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Standard {
    /// Patterns such as `check:*`. If there are any, only these parts count.
    pub parts: Vec<String>,
    pub differs: Vec<String>,
    pub optional: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

pub(crate) fn read_templates(entry: Option<&Value>, may_be_folder: bool) -> Templates {
    let entries = entry.and_then(Value::as_object).into_iter().flatten();
    let named = entries.filter_map(|(kind, name)| {
        let name = TemplateName::read(name)?;
        let counts = may_be_folder || name.folder.is_none();
        counts.then_some((kind_from(kind)?, name))
    });
    named.collect()
}

pub(crate) fn read_intended(entry: Option<&Value>) -> Vec<Intended> {
    let entries = entry.and_then(Value::as_array).into_iter().flatten();
    let intended = entries.filter_map(|one| {
        let reason = one.get("reason").and_then(Value::as_str);
        Some(Intended {
            difference: tidy(one.get("difference")?.as_str()?, MAX_NAME * 2),
            reason: reason.map(|reason| tidy(reason, MAX_REASON)),
        })
    });
    intended.take(MAX_INTENDED).collect()
}

pub(crate) fn read_standard(entry: Option<&Value>) -> Option<Standard> {
    let entry = entry.filter(|entry| entry.is_object())?;
    let patterns = |key: &str| {
        let list = entry.get(key).and_then(Value::as_array);
        let list = list.into_iter().flatten().filter_map(Value::as_str);
        let list = list.map(|pattern| tidy(pattern, MAX_NAME));
        list.take(MAX_PATTERNS).collect()
    };
    Some(Standard {
        parts: patterns("parts"),
        differs: patterns("differs"),
        optional: patterns("optional"),
        notes: (entry.get("notes").and_then(Value::as_str)).map(|notes| tidy(notes, 1000)),
    })
}

/// Whether `pattern`, in which `*` stands for anything, is about `name`.
fn matches(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.to_lowercase(), name.to_lowercase());
    let mut pieces = pattern.split('*');
    let first = pieces.next().unwrap_or_default();
    let Some(mut rest) = name.strip_prefix(first) else {
        return false;
    };
    let mut pieces: Vec<_> = pieces.collect();
    let Some(last) = pieces.pop() else {
        return rest.is_empty();
    };
    for piece in pieces {
        let Some(at) = rest.find(piece) else {
            return false;
        };
        rest = &rest[at + piece.len()..];
    }
    rest.ends_with(last)
}

impl Standard {
    fn any(patterns: &[String], name: &str) -> bool {
        patterns.iter().any(|pattern| matches(pattern, name))
    }

    /// Whether the part counts, and whether it was named so that also an unusual one does.
    pub(crate) fn counts(&self, name: &str, is_unusual: bool) -> bool {
        let is_named = Self::any(&self.parts, name);
        let is_open = self.parts.is_empty() && !is_unusual;
        (is_named || is_open) && !Self::any(&self.differs, name)
    }

    pub(crate) fn is_optional(&self, name: &str) -> bool {
        Self::any(&self.optional, name)
    }
}

struct Said {
    folder: PathBuf,
    templates: Templates,
    intended: Vec<Intended>,
}

/// What the user said about templates, for all folders.
#[derive(Default)]
pub struct PrivateTemplates(Vec<Said>);

pub fn private_templates(config_dir: &Path) -> PrivateTemplates {
    let private = Private::read(config_dir);
    let folders = private.folders().filter_map(|(folder, entry)| {
        let folder = PathBuf::from(folder);
        if !folder.is_absolute() {
            return None;
        }
        Some(Said {
            folder: dunce::canonicalize(&folder).unwrap_or(folder),
            templates: read_templates(entry.get(TEMPLATES), true),
            intended: read_intended(entry.get(INTENDED)),
        })
    });
    let mut folders: Vec<_> = folders.collect();
    folders.sort_by_key(|one| one.folder.components().count());
    PrivateTemplates(folders)
}

impl PrivateTemplates {
    fn above<'a>(&'a self, root: &'a Path) -> impl Iterator<Item = &'a Said> {
        let folders = self.0.iter();
        folders.filter(move |one| root.starts_with(&one.folder))
    }

    /// The differences meant to be there in the repository at `root`, the user's own word first.
    pub(crate) fn intended(&self, root: &Path, shared: &Shared) -> Vec<(Intended, Origin)> {
        let own = self.0.iter().filter(|one| one.folder == root);
        let own = own.flat_map(|one| one.intended.iter().cloned());
        let own = own.map(|one| (one, Origin::Private));
        let shared = shared.intended.iter().cloned();
        own.chain(shared.map(|one| (one, Origin::Shared))).collect()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TemplateLayer {
    pub folder: String,
    pub origin: Origin,
    pub templates: BTreeMap<RepositoryKind, TemplateName>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NamedTemplate {
    pub name: TemplateName,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub origin: Origin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub own: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard: Option<Standard>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub name: TemplateName,
    pub label: String,
    pub folder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub why: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateAnswer {
    pub kind: RepositoryKind,
    pub kind_certainty: Certainty,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<NamedTemplate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub layers: Vec<TemplateLayer>,
    pub candidates: Vec<Candidate>,
    /// Everything read of the template, if it is here.
    #[serde(skip)]
    pub(crate) facts: Option<Arc<Facts>>,
}

impl TemplateAnswer {
    /// The template to compare with, or why there is none.
    pub(crate) fn usable(&self) -> Result<(&NamedTemplate, &Arc<Facts>), Error> {
        if let Some(problem) = &self.problem {
            return Err(Error::Blocked(problem.clone()));
        }
        match (&self.template, &self.facts) {
            (Some(template), _) if template.own => Err(Error::Blocked(
                "This repository is the template itself.".to_owned(),
            )),
            (Some(template), Some(facts)) => Ok((template, facts)),
            _ => Err(Error::Blocked(format!(
                "No template is named for {} here. Choose one first.",
                plural(self.kind)
            ))),
        }
    }

    /// Where the template is, to look at more of it.
    pub fn root(&self) -> Option<&Path> {
        self.facts.as_ref().map(|facts| facts.root.as_path())
    }
}

/// The template of the repository of `snapshot`. `with` is the folder of another repository to
/// take instead, and `kind` another kind than the one its files show.
pub fn template(
    index: &Index,
    snapshot: &Snapshot,
    private: &PrivateTemplates,
    with: Option<&Path>,
    kind: Option<RepositoryKind>,
) -> Result<TemplateAnswer, Error> {
    let own = &snapshot.own;
    let mut layers = Vec::new();
    let layer = |folder: &Path, origin, templates: &Templates| TemplateLayer {
        folder: folder.to_string_lossy().into_owned(),
        origin,
        templates: templates.clone(),
    };
    for one in private
        .above(&own.root)
        .filter(|one| one.folder != own.root)
    {
        layers.push(layer(&one.folder, Origin::Private, &one.templates));
    }
    layers.push(layer(&own.root, Origin::Shared, &own.shared.templates));
    for one in private
        .above(&own.root)
        .filter(|one| one.folder == own.root)
    {
        layers.push(layer(&own.root, Origin::Private, &one.templates));
    }
    layers.retain(|layer| !layer.templates.is_empty());

    let (seen, certainty) = own.kind();
    let wanted = kind.unwrap_or(seen);
    let mut problem = None;
    let mut facts = None;
    let mut named = None;
    if let Some(folder) = with {
        let found = snapshot.at(folder).ok_or_else(|| {
            Error::Invalid(format!(
                "{} is none of the repositories that were found.",
                folder.display()
            ))
        })?;
        named = Some((TemplateName::of(&found), Origin::Private));
        facts = Some(found);
    } else {
        let said =
            |layer: &TemplateLayer| Some((layer.templates.get(&wanted)?.clone(), layer.origin));
        if let Some((name, origin)) = layers.iter().rev().find_map(said) {
            facts = find(index, snapshot, &name);
            if facts.is_none() {
                problem = Some(format!(
                    "The template {} is not on this machine, or not where repositories are looked for. Clone it, and look again.",
                    name.label()
                ));
            }
            named = Some((name, origin));
        }
    }
    let template = named.map(|(name, origin)| NamedTemplate {
        label: facts
            .as_ref()
            .map_or_else(|| name.label(), |facts| facts.label()),
        name,
        folder: (facts.as_ref()).map(|facts| facts.root.to_string_lossy().into_owned()),
        origin,
        version: (facts.as_ref())
            .and_then(|facts| facts.version())
            .map(|version| version.tag.clone()),
        own: facts.as_ref().is_some_and(|facts| facts.id() == own.id()),
        standard: facts
            .as_ref()
            .and_then(|facts| facts.shared.standard.clone()),
    });
    Ok(TemplateAnswer {
        kind: wanted,
        kind_certainty: if kind.is_some() {
            Certainty::Stated
        } else {
            certainty
        },
        template,
        problem,
        layers,
        candidates: candidates(snapshot, wanted),
        facts,
    })
}

fn find(index: &Index, snapshot: &Snapshot, name: &TemplateName) -> Option<Arc<Facts>> {
    if let Some(project) = &name.project {
        return snapshot.project(name.host.as_deref(), project).cloned();
    }
    // Only the user can name a folder, so it may be one nobody looked in yet.
    let folder = dunce::canonicalize(name.folder.as_ref()?).ok()?;
    let found = snapshot.at(&folder).unwrap_or_else(|| index.own(&folder));
    (found.repo.is_some() && found.root == folder).then_some(found)
}

fn candidates(snapshot: &Snapshot, kind: RepositoryKind) -> Vec<Candidate> {
    let own = snapshot.own.id();
    let others = snapshot
        .all
        .iter()
        .filter(|facts| facts.id() != own && facts.repo.is_some());
    let mut found: Vec<_> = others
        .filter_map(|facts| {
            let label = facts.label();
            let name = label.rsplit('/').next().unwrap_or_default().to_lowercase();
            let is_called_so = ["template", "blueprint", "starter", "skeleton"]
                .iter()
                .any(|word| name.contains(word));
            let same = facts.kind == kind && kind != RepositoryKind::Unknown;
            let (rank, why) = if facts.shared.standard.is_some() {
                (0, "It says itself what its standard is.")
            } else if is_called_so {
                (1, "Its name says so.")
            } else if same && facts.version().is_some() {
                (2, "It is of the same kind and has versions.")
            } else if same {
                (3, "It is of the same kind.")
            } else {
                return None;
            };
            Some((
                (rank, !same, usize::MAX - facts.uses.len(), label),
                facts,
                why,
            ))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let found = found.into_iter().take(MAX_CANDIDATES);
    let found = found.map(|((.., label), facts, why)| Candidate {
        name: TemplateName::of(facts),
        label,
        folder: facts.root.to_string_lossy().into_owned(),
        version: facts.version().map(|version| version.tag.clone()),
        why: why.to_owned(),
    });
    found.collect()
}

/// Changes one field in the entry of a folder, if it still is what it was when it was shown.
fn save(
    config_dir: &Path,
    key: &str,
    field: &str,
    before: Option<&Value>,
    after: Option<Value>,
) -> Result<(), Error> {
    store::update(config_dir, key, |entry| {
        if entry.get(field) != before {
            return Err(Error::Changed(format!(
                "{PRIVATE_FILE} was changed since you looked. Look at it again."
            )));
        }
        match after {
            Some(after) => entry.insert(field.to_owned(), after),
            None => entry.remove(field),
        };
        Ok(())
    })
    .map(|_| ())
}

/// Prepares naming a template for everything of `kind` below `folder`, or forgetting it.
pub fn save_template(
    config_dir: &Path,
    folder: &Path,
    kind: RepositoryKind,
    name: Option<&Value>,
) -> Result<Plan, Error> {
    let private = Private::read(config_dir);
    let (folder, key) = private.entry_of(folder)?;
    let name = match name {
        None => None,
        Some(name) => Some(TemplateName::read(name).ok_or_else(|| {
            Error::Invalid(
                "`template` needs a `project` such as `platform/service-template`, or an absolute `folder`."
                    .to_owned(),
            )
        })?),
    };
    let before = private.folder(&key).and_then(|entry| entry.get(TEMPLATES));
    let before = before.cloned();
    let earlier = read_templates(before.as_ref(), true).remove(&kind);
    let mut all = match &before {
        Some(Value::Object(all)) => all.clone(),
        _ => Map::new(),
    };
    match &name {
        Some(name) => all.insert(word_of(kind).to_owned(), json!(name)),
        None => all.remove(word_of(kind)),
    };
    let after = (!all.is_empty()).then_some(Value::Object(all));
    let (shown, kinds) = (folder.display().to_string(), plural(kind));
    let (title, text, button) = match &name {
        Some(name) => {
            let label = name.label();
            (
                format!("Take {label} as template"),
                format!("All {kinds} below {shown} are compared with {label}, unless a nearer folder or a repository names another one."),
                "Save template",
            )
        }
        None => (
            format!("Name no template for {kinds}"),
            format!("The {kinds} below {shown} follow what is said further out, if anything."),
            "Remove template",
        ),
    };
    let mut steps = vec![Step { text, detail: None }];
    if let Some(earlier) = earlier
        .as_ref()
        .filter(|earlier| Some(*earlier) != name.as_ref())
    {
        steps.push(Step {
            text: format!("It takes the place of {}.", earlier.label()),
            detail: None,
        });
    }
    steps.push(Step {
        text: "No repository is changed.".to_owned(),
        detail: None,
    });
    let nothing = (earlier == name).then(|| "This is saved already.".to_owned());
    let undo = match &earlier {
        Some(earlier) => format!("Choose {} again.", earlier.label()),
        None => "Remove it again in the same place.".to_owned(),
    };
    let config_dir = config_dir.to_owned();
    Ok(Plan {
        title,
        steps,
        warnings: private.broken_warning().into_iter().collect(),
        blocked: private.blocked().or(nothing),
        undo: Some(undo),
        button: button.to_owned(),
        run: Box::new(move || {
            save(&config_dir, &key, TEMPLATES, before.as_ref(), after)?;
            Ok(match name {
                Some(name) => format!(
                    "{} is the template for {kinds} below {shown}.",
                    name.label()
                ),
                None => format!("No template is named for {kinds} at {shown} any more."),
            })
        }),
    })
}

/// Prepares declaring a difference of the repository at `root` as meant to be there, or, without
/// `keep`, taking that back.
pub fn keep_difference(
    config_dir: &Path,
    root: &Path,
    difference: &str,
    reason: Option<&str>,
    keep: bool,
) -> Result<Plan, Error> {
    let is_id = difference.split_once('|').is_some_and(|(part, state)| {
        part.contains(':') && ["missing", "older", "changed"].contains(&state)
    });
    if !is_id || tidy(difference, MAX_NAME * 2) != difference {
        return Err(Error::Invalid(
            "`difference` is the id of one that `repo/distance` names.".to_owned(),
        ));
    }
    let private = Private::read(config_dir);
    let (_, key) = private.entry_of(root)?;
    let before = private.folder(&key).and_then(|entry| entry.get(INTENDED));
    let before = before.cloned();
    let reason = reason.map(|reason| tidy(reason, MAX_REASON));
    let reason = reason.filter(|reason| !reason.is_empty());
    let mut all = match &before {
        Some(Value::Array(all)) => all.clone(),
        _ => Vec::new(),
    };
    let is_this = |one: &Value| one.get("difference").and_then(Value::as_str) == Some(difference);
    let was_there = all.iter().any(is_this);
    all.retain(|one| !is_this(one));
    if keep {
        let mut one = json!({ "difference": difference });
        if let Some(reason) = &reason {
            one["reason"] = json!(reason);
        }
        all.push(one);
    }
    let too_many = (all.len() > MAX_INTENDED).then(|| {
        "There are too many declared differences already. Another template may fit better."
            .to_owned()
    });
    let missing = (!keep && !was_there)
        .then(|| format!("You did not declare this. If {SHARED_FILE} does, change it there."));
    let after = (!all.is_empty()).then_some(Value::Array(all));
    let same = (before == after).then(|| "This is saved already.".to_owned());
    let (title, text, undo, button) = if keep {
        (
            "Leave this difference as it is",
            "It counts as intended and is not mentioned any more, until it becomes another difference.",
            "Take it back in the list of intended differences.",
            "Leave as it is",
        )
    } else {
        (
            "Mention this difference again",
            "It counts as a difference to the template again.",
            "Declare it as intended again.",
            "Mention again",
        )
    };
    let config_dir = config_dir.to_owned();
    Ok(Plan {
        title: title.to_owned(),
        steps: vec![Step {
            text: text.to_owned(),
            detail: reason,
        }],
        warnings: private.broken_warning().into_iter().collect(),
        blocked: private.blocked().or(missing).or(too_many).or(same),
        undo: Some(undo.to_owned()),
        button: button.to_owned(),
        run: Box::new(move || {
            save(&config_dir, &key, INTENDED, before.as_ref(), after)?;
            Ok(if keep {
                "It counts as intended from now on.".to_owned()
            } else {
                "It is mentioned again.".to_owned()
            })
        }),
    })
}

/// What `repo.shareProfile` writes about templates, checked. `None` leaves what the file says.
pub fn templates_to_share(value: &Value) -> Result<Value, Error> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let asked = value.as_object().map_or(0, Map::len);
    let templates = read_templates(Some(value), false);
    if asked == 0 || templates.len() != asked {
        return Err(Error::Invalid(
            "`templates` names a project for each kind of repository. Others cannot find a folder of yours, so a template without a remote cannot be shared.".to_owned(),
        ));
    }
    Ok(json!(templates))
}

/// The differences the user declared for the repository at `root`, together with those the shared
/// file has already.
pub fn intended_to_share(private: &PrivateTemplates, facts: &Facts) -> Value {
    let mut seen = std::collections::HashSet::new();
    let all = private.intended(&facts.root, &facts.shared).into_iter();
    let all = all.filter(|(one, _)| seen.insert(one.difference.clone()));
    let all = all.map(|(one, _)| match one.reason {
        Some(reason) => json!({ "difference": one.difference, "reason": reason }),
        None => json!({ "difference": one.difference }),
    });
    let all: Vec<_> = all.collect();
    if all.is_empty() {
        Value::Null
    } else {
        Value::Array(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_stands_for_the_parts_it_names() {
        for (pattern, name, fits) in [
            ("check:*", "check:tests", true),
            ("check:tests", "check:tests", true),
            ("check:test", "check:tests", false),
            ("*:renovate", "tool:renovate", true),
            (
                "component:*/lint",
                "component:platform/components/lint",
                true,
            ),
            (
                "component:*/lint",
                "component:platform/components/linting",
                false,
            ),
            ("a*b*c", "a-b-b-c", true),
            ("ab*ba", "aba", false),
            ("*", "anything", true),
            ("", "anything", false),
        ] {
            assert_eq!(matches(pattern, name), fits, "{pattern} {name}");
        }
    }

    #[test]
    fn a_shared_file_names_projects_and_no_folders() {
        let folder = tempfile::tempdir().unwrap();
        let written = json!({
            "application": { "folder": folder.path() },
            "library": { "project": "platform/sdk-template", "host": "Git.Example.com" },
            "component": { "project": "../../etc x" },
            "gadget": { "project": "a/b" },
        });
        let shared = read_templates(Some(&written), false);
        assert_eq!(shared.len(), 1);
        let library = &shared[&RepositoryKind::Library];
        assert_eq!(library.host.as_deref(), Some("git.example.com"));
        assert_eq!(read_templates(Some(&written), true).len(), 2);
        assert!(templates_to_share(&written).is_err());
    }
}
