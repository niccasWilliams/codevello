//! `pyproject.toml` for somebody who reads it: what the project is, what it takes and from
//! where, what it starts, how its tools are set, and what of all that the pipeline uses.
//!
//! The text comes from whoever asks, so that a file is told as it is being written. Every
//! entry has the line it stands in. Nothing of an address that signs in is part of an answer.

mod jobs;
mod tools;
mod words;

use crate::index::{Index, Snapshot};
use crate::model::{tidy, Place};
use crate::packages::{
    self, from_git, key, line_of, table, text_of, Ecosystem, Requirement, Value,
};
use crate::quote::without_secrets;
use crate::tools::{flat_toml, Settings};
use crate::uses::{judge, listed, Raw, State};
use codevello_gitlab::view::shown;
use jobs::{Has, Pipeline};
use regex::Regex;
use serde::Serialize;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;
use toml::de::{DeTable, DeValue};
use words::{meaning, Held, Rules};

const MAX_ITEMS: usize = 500;
const MAX_SETTINGS: usize = 60;
const MAX_REST: usize = 100;
const MAX_WORDS: usize = 200;
/// A lock file larger than this is not read for its versions.
const MAX_LOCK_BYTES: u64 = 16 * 1024 * 1024;

/// A `pyproject.toml` as it reads.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pyproject {
    pub path: String,
    /// Why the text cannot be read. Everything else is empty then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broken: Option<Broken>,
    pub about: About,
    /// Whose words the file uses: `PEP 621`, `uv`, `Poetry` and so on.
    pub written_for: Vec<&'static str>,
    pub groups: Vec<Group>,
    /// The file that holds the versions that are installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock: Option<LockFile>,
    pub sources: Vec<Source>,
    pub commands: Vec<Command>,
    pub tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    /// `None` where the repository has no pipeline file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<Pipeline>,
    /// Everything else the file holds, so that nothing in it goes unseen.
    pub rest: Vec<Rest>,
}

#[derive(Debug, Serialize)]
pub struct Broken {
    pub text: String,
    pub line: usize,
    pub column: usize,
}

/// Something the file says, with what it means where that is not plain.
#[derive(Debug, Clone, Serialize)]
pub struct Told {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    pub line: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct About {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Told>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Told>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Told>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python: Option<Told>,
    /// Licence, authors and the like: `text` is the name of the fact, `says` what it is.
    pub more: Vec<Told>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    /// Installed with the project, always.
    Main,
    /// An extra: installed when somebody asks for `name[extra]`.
    Optional,
    /// For those who work on the project, never part of what is published.
    Group,
    /// An environment of Hatch.
    Environment,
}

#[derive(Debug, Serialize)]
pub struct Group {
    pub kind: GroupKind,
    /// Empty for the dependencies of the project itself.
    pub name: String,
    /// The table it is written in, such as `dependency-groups.dev`.
    pub origin: String,
    /// The command that installs it, where one is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// Other groups it takes in whole.
    pub includes: Vec<String>,
    pub items: Vec<Dependency>,
    /// Entries beyond those listed.
    pub more: usize,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct Dependency {
    pub name: String,
    pub extras: Vec<String>,
    /// The constraint as it is written, or the tag, branch or commit of a repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub written: Option<String>,
    /// The same in words.
    pub means: String,
    pub held: Held,
    /// When it counts, as a condition says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
    /// Where it comes from, if not from the usual index.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The version the lock file holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<String>,
    /// What comparing with the repository that publishes it showed. Only for packages of
    /// repositories on this machine: no registry is asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
    /// The id `repo.changeVersion` takes, where the file on disk has this very entry.
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub usage: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// A registry packages are looked for in.
    Index,
    /// Where the package of this project is published to.
    Publish,
    Git,
    Folder,
    File,
    Workspace,
}

#[derive(Debug, Serialize)]
pub struct Source {
    pub kind: SourceKind,
    /// Of an index its name, of anything else the package that comes from there.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The address signs in, and that part of it is left out.
    pub hidden: bool,
    pub says: String,
    /// The packages that are taken from this index by name.
    pub packages: Vec<String>,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandKind {
    /// A program that is there once the project is installed.
    Script,
    Gui,
    /// Something the project offers to another program.
    Plugin,
    /// A named line for those who work on the project.
    Task,
}

#[derive(Debug, Serialize)]
pub struct Command {
    pub kind: CommandKind,
    pub name: String,
    /// What it stands for, as written.
    pub runs: String,
    pub says: String,
    /// How to start it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    pub origin: String,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct Setting {
    pub name: String,
    pub value: String,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct Tool {
    /// The table below `tool`.
    pub key: String,
    pub name: String,
    /// Whether the program knows what this tool is.
    pub known: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub does: Option<&'static str>,
    /// What is set, as a sentence. Empty where nothing of it can be told that way.
    pub says: String,
    pub settings: Vec<Setting>,
    /// All settings, also those beyond the ones listed.
    pub count: usize,
    /// How many of them the sentence does not cover.
    pub untold: usize,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct Build {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    pub says: String,
    pub requires: Vec<Dependency>,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct LockFile {
    pub name: String,
    pub place: Place,
}

#[derive(Debug, Serialize)]
pub struct Rest {
    pub name: String,
    pub says: String,
    pub line: usize,
}

/// Text of the file for a line on a screen, without what has the form of a credential.
pub(crate) fn clean(text: &str, limit: usize) -> String {
    tidy(&without_secrets("", text), limit)
}

/// An address without the part that signs in, and whether there was one.
fn address(text: &str) -> (String, bool) {
    static SIGN_IN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(://)[^/@\s]*@").expect("the pattern is valid"));
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)([?&][\w\-]*(?:token|key|secret|passw(?:or)?d|auth)[\w\-]*=)[^&#\s]*")
            .expect("the pattern is valid")
    });
    // `ssh://git@host` only says who asks, as every address of that kind does.
    let signs_in = SIGN_IN.is_match(text) && !text.contains("://git@");
    let bare = if signs_in {
        SIGN_IN.replace(text, "$1").into_owned()
    } else {
        text.to_owned()
    };
    let shown = SECRET.replace_all(&bare, "$1(hidden)");
    let is_hidden = signs_in || shown != bare;
    (tidy(&shown, MAX_WORDS), is_hidden)
}

fn quoted(names: &[String]) -> String {
    tools::some(names, true)
}

/// Who installs what the file names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Manager {
    Uv,
    Poetry,
    Pdm,
    Hatch,
    Pip,
}

struct File<'t, 'a> {
    text: &'t str,
    root: &'t DeTable<'a>,
    project: Option<&'t DeTable<'a>>,
    tools: Option<&'t DeTable<'a>>,
    uv: Option<&'t DeTable<'a>>,
    poetry: Option<&'t DeTable<'a>>,
    pdm: Option<&'t DeTable<'a>>,
    hatch: Option<&'t DeTable<'a>>,
    manager: Manager,
    /// The name of the project, for the commands that install parts of it.
    name: Option<String>,
    /// The dependencies that name an address of their own, found while the groups were read.
    direct: RefCell<Vec<Source>>,
}

/// The entries of a table in the order they are written, each with the place of its key.
fn entries<'t, 'a>(table: &'t DeTable<'a>) -> Vec<(&'t str, usize, &'t Value<'a>)> {
    let mut entries: Vec<_> = table
        .iter()
        .map(|(key, value)| (key.get_ref().as_ref(), key.span().start, value))
        .collect();
    entries.sort_by_key(|(_, at, _)| *at);
    entries
}

fn entry<'t, 'a>(table: Option<&'t DeTable<'a>>, key: &str) -> Option<(usize, &'t Value<'a>)> {
    let (found, value) = table?.get_key_value(key)?;
    Some((found.span().start, value))
}

fn plain(value: &DeValue) -> Option<String> {
    Some(match value {
        DeValue::String(text) => text.to_string(),
        DeValue::Integer(number) => number.to_string(),
        DeValue::Float(number) => number.to_string(),
        DeValue::Boolean(is) => is.to_string(),
        DeValue::Datetime(time) => time.to_string(),
        _ => return None,
    })
}

/// The words of a list, or the one word that stands in its place.
fn words(value: Option<&Value>) -> Vec<String> {
    match value.map(toml::Spanned::get_ref) {
        Some(DeValue::Array(items)) => {
            let words = items.iter().filter_map(|item| plain(item.get_ref()));
            words.map(|word| clean(&word, 80)).collect()
        }
        Some(value) => plain(value)
            .map(|word| clean(&word, 80))
            .into_iter()
            .collect(),
        None => Vec::new(),
    }
}

fn count(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

/// What a value is, in a few words, for the list of what is left.
fn brief(name: &str, value: &DeValue) -> String {
    match value {
        DeValue::Array(items) => count(items.len(), "entry", "entries"),
        DeValue::Table(table) => count(table.len(), "setting", "settings"),
        value => {
            let word = plain(value).unwrap_or_default();
            clean(&shown(name, &word), 80)
        }
    }
}

impl<'t, 'a> File<'t, 'a> {
    fn new(text: &'t str, root: &'t DeTable<'a>, lock: Option<&str>) -> Self {
        let project = table(root.get("project"));
        let tools = table(root.get("tool"));
        let below = |key: &str| tools.and_then(|tools| table(tools.get(key)));
        let (uv, poetry, pdm, hatch) = (below("uv"), below("poetry"), below("pdm"), below("hatch"));
        let manager = match lock {
            Some("uv.lock") => Manager::Uv,
            Some("poetry.lock") => Manager::Poetry,
            Some("pdm.lock") => Manager::Pdm,
            _ if uv.is_some() => Manager::Uv,
            _ if poetry.is_some() => Manager::Poetry,
            _ if pdm.is_some() => Manager::Pdm,
            _ if hatch.is_some_and(|hatch| hatch.contains_key("envs")) => Manager::Hatch,
            _ => Manager::Pip,
        };
        let mut name = [project, poetry].into_iter().flatten();
        let name = name
            .find_map(|about| text_of(about.get("name")))
            .map(|name| clean(name, 80));
        Self {
            text,
            root,
            project,
            tools,
            uv,
            poetry,
            pdm,
            hatch,
            manager,
            name,
            direct: RefCell::default(),
        }
    }

    fn line(&self, at: usize) -> usize {
        line_of(self.text, at)
    }

    fn written_for(&self) -> Vec<&'static str> {
        let mut found = Vec::new();
        let has = |key: &str| self.tools.is_some_and(|tools| tools.contains_key(key));
        let all = [
            (self.project.is_some(), "PEP 621"),
            (self.uv.is_some(), "uv"),
            (self.poetry.is_some(), "Poetry"),
            (self.pdm.is_some(), "PDM"),
            (self.hatch.is_some(), "Hatch"),
            (has("setuptools"), "setuptools"),
            (has("flit"), "Flit"),
        ];
        found.extend(all.into_iter().filter(|(is, _)| *is).map(|(_, name)| name));
        found
    }

    fn told(&self, table: Option<&'t DeTable<'a>>, key: &str) -> Option<Told> {
        let (at, value) = entry(table, key)?;
        Some(Told {
            text: clean(value.get_ref().as_str()?, MAX_WORDS),
            says: None,
            line: self.line(at),
        })
    }

    /// Who sets a version that the file does not name, as far as the file says.
    fn version_from(&self) -> String {
        let at = |table: Option<&'t DeTable<'a>>, path: &[&str]| -> Option<String> {
            let mut table = table?;
            let (last, before) = path.split_last()?;
            for part in before {
                table = table.get(*part)?.get_ref().as_table()?;
            }
            plain(table.get(*last)?.get_ref()).map(|word| clean(&word, 80))
        };
        let has = |key: &str| self.tools.is_some_and(|tools| tools.contains_key(key));
        let setuptools = self.tools.and_then(|tools| table(tools.get("setuptools")));
        if let Some(path) = at(self.hatch, &["version", "path"]) {
            return format!("Hatch reads it from `{path}`.");
        }
        if let Some(source) = at(self.hatch, &["version", "source"]) {
            return format!("Hatch takes it from `{source}`.");
        }
        if has("setuptools_scm") {
            return "setuptools-scm takes it from Git tags.".to_owned();
        }
        if let Some(attribute) = at(setuptools, &["dynamic", "version", "attr"]) {
            return format!("setuptools reads it from `{attribute}`.");
        }
        if let Some(file) = at(setuptools, &["dynamic", "version", "file"]) {
            return format!("setuptools reads it from `{file}`.");
        }
        match at(self.pdm, &["version", "source"]).as_deref() {
            Some("scm") => return "PDM takes it from Git tags.".to_owned(),
            Some("file") => {
                if let Some(path) = at(self.pdm, &["version", "path"]) {
                    return format!("PDM reads it from `{path}`.");
                }
            }
            _ => {}
        }
        if has("poetry-dynamic-versioning") {
            return "poetry-dynamic-versioning takes it from Git tags.".to_owned();
        }
        "The build backend decides; the file does not say how.".to_owned()
    }

    fn about(&self) -> About {
        let either = |key: &str| {
            self.told(self.project, key)
                .or_else(|| self.told(self.poetry, key))
        };
        let mut about = About {
            name: either("name"),
            version: either("version"),
            description: either("description"),
            ..About::default()
        };
        let dynamic = entry(self.project, "dynamic");
        let is_set_later = |what: &str| {
            let fields = dynamic.and_then(|(_, fields)| fields.get_ref().as_array());
            let mut fields = fields.into_iter().flatten();
            fields.any(|field| field.get_ref().as_str() == Some(what))
        };
        if let (None, Some((at, _)), true) = (&about.version, dynamic, is_set_later("version")) {
            about.version = Some(Told {
                text: "set when it is built".to_owned(),
                says: Some(self.version_from()),
                line: self.line(at),
            });
        }
        let python = self.told(self.project, "requires-python").map(|mut told| {
            told.says = Some(words::python(&told.text, Rules::Python));
            told
        });
        let poetry = table(self.poetry.and_then(|poetry| poetry.get("dependencies")));
        about.python = python.or_else(|| {
            let mut told = self.told(poetry, "python")?;
            told.says = Some(words::python(&told.text, Rules::Poetry));
            Some(told)
        });
        for (key, name) in [
            ("license", "Licence"),
            ("authors", "Authors"),
            ("maintainers", "Maintainers"),
            ("readme", "Readme"),
            ("urls", "Links"),
            ("keywords", "Keywords"),
            ("classifiers", "Classifiers"),
        ] {
            let found = entry(self.project, key).or_else(|| entry(self.poetry, key));
            let Some((at, value)) = found else { continue };
            let says = match (key, value.get_ref()) {
                ("license" | "readme", DeValue::Table(about)) => ["text", "file"]
                    .iter()
                    .find_map(|key| text_of(about.get(*key)))
                    .map(|text| clean(text, 80)),
                ("authors" | "maintainers", DeValue::Array(people)) => {
                    let names = people.iter().filter_map(|one| match one.get_ref() {
                        DeValue::Table(one) => text_of(one.get("name").or(one.get("email"))),
                        one => one.as_str(),
                    });
                    let names: Vec<_> = names.map(|name| clean(name, 60)).collect();
                    Some(tools::some(&names, false))
                }
                ("urls", DeValue::Table(links)) => {
                    let names = entries(links).into_iter().map(|(name, ..)| clean(name, 40));
                    Some(tools::some(&names.collect::<Vec<_>>(), false))
                }
                ("classifiers", DeValue::Array(all)) => {
                    Some(count(all.len(), "classifier", "classifiers"))
                }
                ("keywords", DeValue::Array(_)) => Some(tools::some(&words(Some(value)), false)),
                (_, value) => plain(value).map(|word| clean(&word, 80)),
            };
            about.more.push(Told {
                text: name.to_owned(),
                says: says.filter(|says| !says.is_empty()),
                line: self.line(at),
            });
        }
        about
    }

    fn how(&self, kind: GroupKind, name: &str) -> Option<String> {
        let name = clean(name, 60);
        Some(match (kind, self.manager) {
            (GroupKind::Main, _) => return None,
            (GroupKind::Environment, _) => format!("hatch shell {name}"),
            (GroupKind::Optional, Manager::Uv) => format!("uv sync --extra {name}"),
            (GroupKind::Optional, Manager::Poetry) => format!("poetry install --extras {name}"),
            (GroupKind::Optional | GroupKind::Group, Manager::Pdm) => {
                format!("pdm install -G {name}")
            }
            (GroupKind::Optional, _) => match &self.name {
                Some(project) => format!("pip install \"{project}[{name}]\""),
                None => format!("pip install \".[{name}]\""),
            },
            (GroupKind::Group, Manager::Uv) => format!("uv sync --group {name}"),
            (GroupKind::Group, Manager::Poetry) => format!("poetry install --with {name}"),
            (GroupKind::Group, _) => format!("pip install --group {name}"),
        })
    }

    /// Where uv is told to take a package from, by the name an index compares.
    fn uv_source(&self, name: &str) -> Option<&'t DeTable<'a>> {
        let sources = table(self.uv.and_then(|uv| uv.get("sources")))?;
        let wanted = key(Ecosystem::Python, name);
        let mut sources = sources.iter();
        let (_, source) =
            sources.find(|(named, _)| key(Ecosystem::Python, named.get_ref()) == wanted)?;
        match source.get_ref() {
            DeValue::Table(source) => Some(source),
            // Several, each for a system of its own: the first one says what kind it is.
            DeValue::Array(several) => several.first()?.get_ref().as_table(),
            _ => None,
        }
    }

    /// A dependency as Python writes it: `sdk[http]>=1.2 ; python_version > "3.9"`.
    fn requirement(&self, item: &Value) -> Option<Dependency> {
        let line = self.line(item.span().start);
        let written = item.get_ref().as_str()?;
        let Some(parts) = Requirement::of(written) else {
            // A path or a link: told as it stands.
            return Some(Dependency {
                means: "as written".to_owned(),
                held: Held::Unknown,
                ..Dependency::named(&clean(written, 120), line)
            });
        };
        let mut dependency = Dependency::named(&clean(parts.name, 120), line);
        dependency.extras = parts.extras.iter().map(|extra| clean(extra, 60)).collect();
        dependency.only = parts.marker.map(words::only);
        match parts.address {
            Some(place) => {
                dependency.elsewhere(place);
                self.direct.borrow_mut().push(direct(&dependency, place));
            }
            None => dependency.constrained(parts.spec, Rules::Python),
        }
        if let Some(source) = self.uv_source(parts.name) {
            dependency.set_from(source);
        }
        Some(dependency)
    }

    /// The entries of a list of requirements, and the groups it takes in whole.
    fn listed(&self, list: &Value, group: &mut Group) {
        let items = list.get_ref().as_array().into_iter().flatten();
        for item in items {
            if let Some(include) = item.get_ref().as_table() {
                let included = text_of(include.get("include-group"));
                group.includes.extend(included.map(|name| clean(name, 60)));
            } else if group.items.len() >= MAX_ITEMS {
                group.more += 1;
            } else {
                group.items.extend(self.requirement(item));
            }
        }
    }

    fn group(&self, kind: GroupKind, name: &str, origin: String, at: usize) -> Group {
        Group {
            kind,
            name: clean(name, 60),
            how: self.how(kind, name),
            origin,
            includes: Vec::new(),
            items: Vec::new(),
            more: 0,
            line: self.line(at),
        }
    }

    /// One group from a list of requirements.
    fn of_list(&self, kind: GroupKind, name: &str, origin: &str, at: usize, list: &Value) -> Group {
        let mut group = self.group(kind, name, origin.to_owned(), at);
        self.listed(list, &mut group);
        group
    }

    /// One group for every list in `lists`, as `project.optional-dependencies` has them.
    fn of_lists(
        &self,
        kind: GroupKind,
        origin: &str,
        lists: Option<&'t DeTable<'a>>,
    ) -> Vec<Group> {
        let lists = lists.map(entries).unwrap_or_default();
        let groups = lists.into_iter().map(|(name, at, list)| {
            self.of_list(
                kind,
                name,
                &format!("{origin}.{}", clean(name, 60)),
                at,
                list,
            )
        });
        groups.collect()
    }

    /// The table of dependencies Poetry keeps, with a name for every entry.
    fn of_poetry(
        &self,
        kind: GroupKind,
        name: &str,
        origin: &str,
        at: usize,
        list: &Value,
    ) -> Group {
        let mut group = self.group(kind, name, origin.to_owned(), at);
        let named = list.get_ref().as_table().map(entries).unwrap_or_default();
        for (name, at, value) in named {
            // The Python it runs on is told with the project.
            if name == "python" {
                continue;
            }
            if group.items.len() >= MAX_ITEMS {
                group.more += 1;
                continue;
            }
            let mut dependency = Dependency::named(&clean(name, 120), self.line(at));
            match value.get_ref() {
                DeValue::String(spec) => dependency.constrained(spec, Rules::Poetry),
                DeValue::Table(about) => dependency.set_from(about),
                // One for every system or Python: none of them is the one.
                DeValue::Array(several) => {
                    dependency.means = format!(
                        "one of {}, by system or Python",
                        count(several.len(), "constraint", "constraints")
                    );
                    dependency.held = Held::Unknown;
                }
                _ => "as written".clone_into(&mut dependency.means),
            }
            group.items.push(dependency);
        }
        group
    }

    fn groups(&self) -> Vec<Group> {
        let mut groups = Vec::new();
        if let Some((at, list)) = entry(self.project, "dependencies") {
            let main = self.of_list(GroupKind::Main, "", "project.dependencies", at, list);
            groups.push(main);
        }
        let poetry = |key: &str| entry(self.poetry, key);
        if let Some((at, list)) = poetry("dependencies") {
            let origin = "tool.poetry.dependencies";
            groups.push(self.of_poetry(GroupKind::Main, "", origin, at, list));
        }
        let optional = table(
            self.project
                .and_then(|project| project.get("optional-dependencies")),
        );
        groups.extend(self.of_lists(
            GroupKind::Optional,
            "project.optional-dependencies",
            optional,
        ));
        // The extras of Poetry name dependencies that stand in its main table.
        let extras = table(self.poetry.and_then(|poetry| poetry.get("extras")));
        for (name, at, list) in extras.map(entries).unwrap_or_default() {
            let origin = format!("tool.poetry.extras.{}", clean(name, 60));
            let mut group = self.group(GroupKind::Optional, name, origin, at);
            for item in list.get_ref().as_array().into_iter().flatten() {
                let Some(named) = item.get_ref().as_str() else {
                    continue;
                };
                group.items.push(Dependency {
                    means: "as the dependencies of the project have it".to_owned(),
                    held: Held::Elsewhere,
                    ..Dependency::named(&clean(named, 120), self.line(item.span().start))
                });
            }
            groups.push(group);
        }
        groups.extend(self.of_lists(
            GroupKind::Group,
            "dependency-groups",
            table(self.root.get("dependency-groups")),
        ));
        if let Some((at, list)) = entry(self.uv, "dev-dependencies") {
            let origin = "tool.uv.dev-dependencies";
            groups.push(self.of_list(GroupKind::Group, "dev", origin, at, list));
        }
        if let Some((at, list)) = poetry("dev-dependencies") {
            let origin = "tool.poetry.dev-dependencies";
            groups.push(self.of_poetry(GroupKind::Group, "dev", origin, at, list));
        }
        let named = table(self.poetry.and_then(|poetry| poetry.get("group")));
        for (name, at, group) in named.map(entries).unwrap_or_default() {
            let Some((_, list)) = entry(group.get_ref().as_table(), "dependencies") else {
                continue;
            };
            let origin = format!("tool.poetry.group.{}.dependencies", clean(name, 60));
            groups.push(self.of_poetry(GroupKind::Group, name, &origin, at, list));
        }
        groups.extend(self.of_lists(
            GroupKind::Group,
            "tool.pdm.dev-dependencies",
            table(self.pdm.and_then(|pdm| pdm.get("dev-dependencies"))),
        ));
        let environments = table(self.hatch.and_then(|hatch| hatch.get("envs")));
        for (name, at, environment) in environments.map(entries).unwrap_or_default() {
            let about = environment.get_ref().as_table();
            let origin = format!("tool.hatch.envs.{}", clean(name, 60));
            let mut group = self.group(GroupKind::Environment, name, origin, at);
            for key in ["dependencies", "extra-dependencies"] {
                if let Some((_, list)) = entry(about, key) {
                    self.listed(list, &mut group);
                }
            }
            if !group.items.is_empty() {
                groups.push(group);
            }
        }
        groups
    }

    fn index(&self, name: &str, value: Option<&Value>, says: &str, at: usize) -> Option<Source> {
        let (shown, hidden) = address(value?.get_ref().as_str()?);
        Some(Source {
            kind: SourceKind::Index,
            name: clean(name, 80),
            address: Some(shown),
            hidden,
            says: says.to_owned(),
            packages: Vec::new(),
            line: self.line(at),
        })
    }

    /// The indexes the file names, each with the packages that are taken from it by name.
    fn indexes(&self, groups: &[Group]) -> Vec<Source> {
        let mut sources = Vec::new();
        let tables = |list: Option<&'t Value<'a>>| {
            let tables = list.and_then(|list| list.get_ref().as_array());
            let tables = tables.into_iter().flatten();
            tables.filter_map(|one| Some((one.span().start, one.get_ref().as_table()?)))
        };
        let is = |about: &DeTable, key: &str| {
            about.get(key).and_then(|value| value.get_ref().as_bool()) == Some(true)
        };
        for (at, about) in tables(self.uv.and_then(|uv| uv.get("index"))) {
            let says = if is(about, "default") {
                "Takes the place of PyPI."
            } else if is(about, "explicit") {
                "Only for the packages that name it."
            } else {
                "Asked before PyPI."
            };
            let name = text_of(about.get("name")).unwrap_or_default();
            sources.extend(self.index(name, about.get("url"), says, at));
            let to = "`uv publish --index` sends the package here.";
            let publish = self.index(name, about.get("publish-url"), to, at);
            sources.extend(publish.map(|source| Source {
                kind: SourceKind::Publish,
                ..source
            }));
        }
        if let Some((at, value)) = entry(self.uv, "index-url") {
            sources.extend(self.index("", Some(value), "Takes the place of PyPI.", at));
        }
        if let Some((at, value)) = entry(self.uv, "extra-index-url") {
            for one in value.get_ref().as_array().into_iter().flatten() {
                sources.extend(self.index("", Some(one), "Asked besides PyPI.", at));
            }
        }
        for (at, about) in tables(self.poetry.and_then(|poetry| poetry.get("source"))) {
            let says = match text_of(about.get("priority")) {
                Some("explicit") => "Only for the packages that name it.",
                Some("supplemental") => "Asked for what the others do not have.",
                Some("secondary") => "Asked after the others.",
                _ if is(about, "secondary") => "Asked after the others.",
                _ => "Asked first; PyPI only if it is named as a source too.",
            };
            let name = text_of(about.get("name")).unwrap_or_default();
            sources.extend(self.index(name, about.get("url"), says, at));
        }
        for (at, about) in tables(self.pdm.and_then(|pdm| pdm.get("source"))) {
            let name = text_of(about.get("name")).unwrap_or_default();
            let says = if name == "pypi" {
                "Takes the place of PyPI."
            } else {
                "Asked besides PyPI."
            };
            sources.extend(self.index(name, about.get("url"), says, at));
        }
        let searched = |source: &&mut Source| source.kind == SourceKind::Index;
        for source in sources.iter_mut().filter(searched) {
            let from_here = groups.iter().flat_map(|group| &group.items).filter(|one| {
                !source.name.is_empty() && one.from.as_deref() == Some(source.name.as_str())
            });
            let mut names: Vec<String> = from_here.map(|one| one.name.clone()).collect();
            names.dedup();
            source.packages = names;
        }
        sources
    }

    /// The packages that come from a repository, a folder or a file of their own.
    fn places(&self) -> Vec<Source> {
        let mut sources = self.direct.take();
        let named = table(self.uv.and_then(|uv| uv.get("sources")));
        for (name, at, source) in named.map(entries).unwrap_or_default() {
            let about = match source.get_ref() {
                DeValue::Table(about) => Some(about),
                DeValue::Array(several) => several.first().and_then(|one| one.get_ref().as_table()),
                _ => None,
            };
            sources.extend(about.and_then(|about| self.place(name, about, at)));
        }
        let mut tables = Vec::new();
        tables.extend(entry(self.poetry, "dependencies"));
        tables.extend(entry(self.poetry, "dev-dependencies"));
        let groups = table(self.poetry.and_then(|poetry| poetry.get("group")));
        for (_, _, group) in groups.map(entries).unwrap_or_default() {
            tables.extend(entry(group.get_ref().as_table(), "dependencies"));
        }
        for (_, list) in tables {
            for (name, at, value) in list.get_ref().as_table().map(entries).unwrap_or_default() {
                let about = value.get_ref().as_table();
                sources.extend(about.and_then(|about| self.place(name, about, at)));
            }
        }
        sources
    }

    fn place(&self, name: &str, about: &DeTable, at: usize) -> Option<Source> {
        let mut dependency = Dependency::named("", 0);
        dependency.set_from(about);
        let (kind, key) = [
            (SourceKind::Git, "git"),
            (SourceKind::Folder, "path"),
            (SourceKind::File, "url"),
            (SourceKind::Workspace, "workspace"),
        ]
        .into_iter()
        .find(|(_, key)| about.contains_key(*key))?;
        let written = text_of(about.get(key)).map(address);
        let mut says = dependency.means;
        if let Some(first) = says.chars().next() {
            says.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
            says.push('.');
        }
        Some(Source {
            kind,
            name: clean(name, 120),
            hidden: written.as_ref().is_some_and(|(_, hidden)| *hidden),
            address: written.map(|(shown, _)| shown),
            says,
            packages: Vec::new(),
            line: self.line(at),
        })
    }

    fn run(&self, name: &str) -> Option<String> {
        Some(match self.manager {
            Manager::Uv => format!("uv run {name}"),
            Manager::Poetry => format!("poetry run {name}"),
            Manager::Pdm => format!("pdm run {name}"),
            Manager::Hatch => format!("hatch run {name}"),
            Manager::Pip => return None,
        })
    }

    /// `pkg.mod:func` as a sentence.
    fn calls(target: &str) -> String {
        match target.split_once(':') {
            Some((module, function)) => format!(
                "Calls `{}` in `{}`.",
                clean(function, 80),
                clean(module, 120)
            ),
            None => format!("Runs the module `{}`.", clean(target, 120)),
        }
    }

    /// A task of PDM, Poe or taskipy: a line, or a table that holds one.
    fn task(value: &DeValue) -> Option<(String, Option<String>)> {
        let line = |value: &DeValue| match value {
            DeValue::String(text) => Some(text.to_string()),
            DeValue::Array(steps) => {
                let steps = steps.iter().filter_map(|step| plain(step.get_ref()));
                Some(steps.collect::<Vec<_>>().join(" && "))
            }
            _ => None,
        };
        match value {
            DeValue::Table(about) => {
                let keys = ["cmd", "shell", "call", "script", "composite", "sequence"];
                let found = keys.iter().find_map(|key| about.get(*key));
                let help = text_of(about.get("help")).map(|help| clean(help, MAX_WORDS));
                Some((line(found?.get_ref())?, help))
            }
            value => Some((line(value)?, None)),
        }
    }

    /// The programs that are there once the project is installed.
    fn scripts(
        &self,
        kind: CommandKind,
        origin: &str,
        named: Option<&'t Value<'a>>,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        for (name, at, value) in table(named).map(entries).unwrap_or_default() {
            let target = match value.get_ref() {
                DeValue::Table(about) => text_of(about.get("reference")),
                value => value.as_str(),
            };
            let Some(target) = target else { continue };
            let shown = clean(name, 80);
            let mut says = Self::calls(target);
            if kind == CommandKind::Gui {
                says = format!("{says} Opens without a console window.");
            }
            commands.push(Command {
                kind,
                how: self.run(&shown),
                name: shown,
                runs: clean(target, MAX_WORDS),
                says,
                origin: origin.to_owned(),
                line: self.line(at),
            });
        }
        commands
    }

    /// What the project offers to other programs, by the group they look in.
    fn plugins(&self, origin: &str, groups: Option<&'t Value<'a>>) -> Vec<Command> {
        let mut commands = Vec::new();
        for (group, _, named) in table(groups).map(entries).unwrap_or_default() {
            for (name, at, value) in table(Some(named)).map(entries).unwrap_or_default() {
                let Some(target) = value.get_ref().as_str() else {
                    continue;
                };
                commands.push(Command {
                    kind: CommandKind::Plugin,
                    name: clean(name, 80),
                    runs: clean(target, MAX_WORDS),
                    says: format!("Offered to `{}`.", clean(group, 80)),
                    how: None,
                    origin: format!("{origin}.{}", clean(group, 80)),
                    line: self.line(at),
                });
            }
        }
        commands
    }

    /// The named lines of a task runner. `how` says how one of them is started.
    fn tasks(
        &self,
        origin: &str,
        named: Option<&'t Value<'a>>,
        how: &dyn Fn(&str) -> String,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        for (name, at, value) in table(named).map(entries).unwrap_or_default() {
            // Settings for all tasks of PDM stand under this name.
            let Some((line, help)) = Self::task(value.get_ref()).filter(|_| name != "_") else {
                continue;
            };
            let shown = clean(name, 80);
            commands.push(Command {
                kind: CommandKind::Task,
                how: Some(how(&shown)),
                name: shown,
                runs: clean(&line, MAX_WORDS),
                says: help.unwrap_or_default(),
                origin: origin.to_owned(),
                line: self.line(at),
            });
        }
        commands
    }

    fn commands(&self) -> Vec<Command> {
        let below =
            |table: Option<&'t DeTable<'a>>, key: &str| table.and_then(|table| table.get(key));
        let tool = |key: &str| self.tools.and_then(|tools| table(tools.get(key)));
        let (project, poetry) = (self.project, self.poetry);
        let mut commands = self.scripts(
            CommandKind::Script,
            "project.scripts",
            below(project, "scripts"),
        );
        commands.extend(self.scripts(
            CommandKind::Gui,
            "project.gui-scripts",
            below(project, "gui-scripts"),
        ));
        commands.extend(self.scripts(
            CommandKind::Script,
            "tool.poetry.scripts",
            below(poetry, "scripts"),
        ));
        commands.extend(self.plugins("project.entry-points", below(project, "entry-points")));
        commands.extend(self.plugins("tool.poetry.plugins", below(poetry, "plugins")));
        commands.extend(
            self.tasks("tool.pdm.scripts", below(self.pdm, "scripts"), &|name| {
                format!("pdm run {name}")
            }),
        );
        commands.extend(
            self.tasks("tool.poe.tasks", below(tool("poe"), "tasks"), &|name| {
                format!("poe {name}")
            }),
        );
        commands.extend(self.tasks(
            "tool.taskipy.tasks",
            below(tool("taskipy"), "tasks"),
            &|name| format!("task {name}"),
        ));
        let environments = table(below(self.hatch, "envs"));
        for (environment, _, about) in environments.map(entries).unwrap_or_default() {
            let shown = clean(environment, 60);
            let origin = format!("tool.hatch.envs.{shown}.scripts");
            let named = below(about.get_ref().as_table(), "scripts");
            commands.extend(self.tasks(&origin, named, &|name| match shown.as_str() {
                "default" => format!("hatch run {name}"),
                _ => format!("hatch run {shown}:{name}"),
            }));
        }
        commands
    }

    /// A setting whose value is a list of tables has no words of its own.
    fn deep(table: &'t DeTable<'a>, dotted: &str) -> Option<&'t DeValue<'a>> {
        let mut table = table;
        let mut parts = dotted.split('.').peekable();
        while let Some(part) = parts.next() {
            let value = table.get(part)?.get_ref();
            if parts.peek().is_none() {
                return Some(value);
            }
            table = value.as_table()?;
        }
        None
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools = Vec::new();
        let all = self.tools.map(entries).unwrap_or_default();
        for (key, at, value) in all {
            let Some(about) = value.get_ref().as_table() else {
                continue;
            };
            let mut settings = Settings::new();
            flat_toml(self.text, String::new(), value, &mut settings);
            let said = tools::said(key, about);
            let is_told = |name: &str| {
                said.told.iter().any(|told| {
                    let below = name.strip_prefix(told.as_str());
                    // The rules of Pyright all begin with the same word.
                    below.is_some_and(|rest| {
                        rest.is_empty() || rest.starts_with('.') || told == "report"
                    })
                })
            };
            let untold = settings.keys().filter(|name| !is_told(name)).count();
            let total = settings.len();
            let mut listed: Vec<Setting> = settings
                .into_iter()
                .map(|(name, (value, line))| {
                    let value = match Self::deep(about, &name) {
                        Some(DeValue::Array(items)) if value.is_empty() && !items.is_empty() => {
                            count(items.len(), "table", "tables")
                        }
                        Some(DeValue::Array(items)) => as_written(items, &value),
                        _ => clean(&value, MAX_WORDS),
                    };
                    let name = clean(&name, 120);
                    Setting { name, value, line }
                })
                .collect();
            listed.sort_by_key(|setting| setting.line);
            listed.truncate(MAX_SETTINGS);
            tools.push(Tool {
                key: clean(key, 80),
                name: said.name.map_or_else(|| clean(key, 80), str::to_owned),
                known: said.name.is_some(),
                does: said.does,
                says: tools::sentence(&said.clauses),
                settings: listed,
                count: total,
                untold,
                line: self.line(at),
            });
        }
        tools
    }

    fn build(&self) -> Option<Build> {
        let (at, value) = entry(Some(self.root), "build-system")?;
        let about = value.get_ref().as_table();
        let backend = text_of(about.and_then(|about| about.get("build-backend")));
        let known = backend.and_then(|backend| {
            let all = [
                ("hatchling", "Hatchling"),
                ("setuptools", "setuptools"),
                ("poetry", "Poetry"),
                ("pdm", "PDM"),
                ("flit", "Flit"),
                ("uv_build", "uv"),
                ("maturin", "Maturin"),
                ("mesonpy", "meson-python"),
                ("scikit_build_core", "scikit-build-core"),
            ];
            let mut all = all.into_iter();
            all.find(|(start, _)| backend.starts_with(start))
                .map(|(_, name)| name)
        });
        let mut says = match (known, backend) {
            (Some(name), _) => format!("{name} builds the package."),
            (None, Some(backend)) => format!("`{}` builds the package.", clean(backend, 80)),
            (None, None) => "No backend is named, so setuptools builds the package.".to_owned(),
        };
        let own = words(about.and_then(|about| about.get("backend-path")));
        if !own.is_empty() {
            says = format!(
                "{says} The backend is part of this repository, in {}.",
                quoted(&own)
            );
        }
        let mut requires = Group {
            kind: GroupKind::Main,
            name: String::new(),
            origin: String::new(),
            how: None,
            includes: Vec::new(),
            items: Vec::new(),
            more: 0,
            line: 0,
        };
        if let Some((_, list)) = entry(about, "requires") {
            self.listed(list, &mut requires);
        }
        Some(Build {
            backend: backend.map(|backend| clean(backend, 120)),
            says,
            requires: requires.items,
            line: self.line(at),
        })
    }

    /// What the parts above do not tell.
    fn rest(&self) -> Vec<Rest> {
        const PROJECT: [&str; 16] = [
            "name",
            "version",
            "description",
            "requires-python",
            "dependencies",
            "optional-dependencies",
            "scripts",
            "gui-scripts",
            "entry-points",
            "license",
            "authors",
            "maintainers",
            "readme",
            "urls",
            "keywords",
            "classifiers",
        ];
        let mut rest = Vec::new();
        let project = self.project.map(entries).unwrap_or_default();
        for (name, at, value) in project {
            // The version is named among the fields that are set later, and told there.
            let is_told = match name {
                "dynamic" => !Self::has_more_than_version(value),
                name => PROJECT.contains(&name),
            };
            if is_told {
                continue;
            }
            rest.push(Rest {
                name: format!("project.{}", clean(name, 80)),
                says: match (name, value.get_ref()) {
                    ("dynamic", _) => {
                        format!("set when it is built: {}", words(Some(value)).join(", "))
                    }
                    (_, value) => brief(name, value),
                },
                line: self.line(at),
            });
        }
        for (name, at, value) in entries(self.root) {
            let is_told = ["project", "build-system", "dependency-groups"].contains(&name);
            let is_tools = name == "tool" && value.get_ref().as_table().is_some();
            if !is_told && !is_tools {
                rest.push(Rest {
                    name: clean(name, 80),
                    says: brief(name, value.get_ref()),
                    line: self.line(at),
                });
            }
        }
        // What stands below `tool` and is no table has no tool to belong to.
        for (name, at, value) in self.tools.map(entries).unwrap_or_default() {
            if value.get_ref().as_table().is_none() {
                rest.push(Rest {
                    name: format!("tool.{}", clean(name, 80)),
                    says: brief(name, value.get_ref()),
                    line: self.line(at),
                });
            }
        }
        rest.truncate(MAX_REST);
        rest
    }

    fn has_more_than_version(dynamic: &Value) -> bool {
        let fields = dynamic.get_ref().as_array().into_iter().flatten();
        let mut others = fields.filter(|field| field.get_ref().as_str() != Some("version"));
        others.next().is_some()
    }

    fn has(&self, groups: &[Group], commands: &[Command], folder: String) -> Has {
        let names = |kinds: &[GroupKind]| {
            let groups = groups.iter().filter(|group| kinds.contains(&group.kind));
            groups.map(|group| group.name.clone()).collect()
        };
        Has {
            tools: (self.tools.map(entries).unwrap_or_default().into_iter())
                .map(|(key, ..)| key.to_owned())
                .collect(),
            groups: names(&[GroupKind::Group]),
            extras: names(&[GroupKind::Optional]),
            commands: commands.iter().map(|one| one.name.clone()).collect(),
            is_built: self.root.contains_key("build-system"),
            is_named: self.name.is_some(),
            folder,
        }
    }
}

impl Dependency {
    fn named(name: &str, line: usize) -> Self {
        Self {
            name: name.to_owned(),
            extras: Vec::new(),
            written: None,
            means: "any version".to_owned(),
            held: Held::Any,
            only: None,
            from: None,
            locked: None,
            state: None,
            newest: None,
            usage: None,
            line,
        }
    }

    fn constrained(&mut self, spec: &str, rules: Rules) {
        let found = meaning(spec, rules);
        let spec = spec.trim();
        self.written = (!spec.is_empty()).then(|| clean(spec, 80));
        self.means = found.words;
        self.held = found.held;
    }

    /// What stands behind `@`: a repository, a file, a folder.
    fn elsewhere(&mut self, place: &str) {
        if place.starts_with("git+") {
            if let Some((project, reference)) = from_git(place, '@') {
                self.set_git(
                    &format!("{}/{}", project.host, project.path),
                    "tag",
                    reference,
                );
                return;
            }
        }
        self.held = Held::Elsewhere;
        self.from = Some("an address".to_owned());
        self.means = format!("the file at `{}`", address(place).0);
    }

    /// `how` is the word the file has for the reference: `tag`, `rev` or `branch`.
    fn set_git(&mut self, repository: &str, how: &str, reference: Option<&str>) {
        let repository = clean(repository, 120);
        self.from = Some("Git".to_owned());
        self.written = reference.map(|reference| clean(reference, 80));
        let (held, means) = match (how, &self.written) {
            ("branch", Some(branch)) => (
                Held::Open,
                format!("the branch `{branch}` of {repository}: every commit there"),
            ),
            ("rev", Some(commit)) => (
                Held::Fixed,
                format!("the commit `{commit}` of {repository}"),
            ),
            (_, Some(tag)) => (Held::Fixed, format!("`{tag}` of {repository}")),
            (_, None) => (
                Held::Open,
                format!("the default branch of {repository}: every commit there"),
            ),
        };
        self.held = held;
        self.means = means;
    }

    /// What a table says about a dependency, as uv has it for a source and Poetry for all of it.
    fn set_from(&mut self, about: &DeTable) {
        let word = |key: &str| text_of(about.get(key));
        let is =
            |key: &str| about.get(key).and_then(|value| value.get_ref().as_bool()) == Some(true);
        if let Some(spec) = word("version") {
            self.constrained(spec, Rules::Poetry);
        }
        if let Some(repository) = word("git") {
            let (shown, _) = address(repository);
            let shown = shown
                .trim_start_matches("https://")
                .trim_start_matches("ssh://")
                .trim_end_matches(".git");
            let how = ["tag", "rev", "branch"]
                .into_iter()
                .find(|key| about.contains_key(*key));
            self.set_git(shown, how.unwrap_or("tag"), how.and_then(word));
        } else if let Some(folder) = word("path") {
            self.held = Held::Elsewhere;
            self.from = Some("a folder".to_owned());
            let editable = if is("editable") || is("develop") {
                ", and what changes there counts at once"
            } else {
                ""
            };
            self.means = format!("the folder `{}`{editable}", clean(folder, 120));
        } else if let Some(file) = word("url") {
            self.held = Held::Elsewhere;
            self.from = Some("an address".to_owned());
            self.means = format!("the file at `{}`", address(file).0);
        } else if is("workspace") {
            self.held = Held::Elsewhere;
            self.from = Some("the workspace".to_owned());
            "a member of this workspace".clone_into(&mut self.means);
        } else if let Some(index) = word("index").or(word("source")) {
            self.from = Some(clean(index, 80));
        }
        let extras = words(about.get("extras"));
        if !extras.is_empty() {
            self.extras = extras;
        }
        if let Some(marker) = word("markers").or(word("marker")) {
            self.only = Some(words::only(marker));
        } else if let Some(python) = word("python") {
            let range = words::python(python, Rules::Poetry);
            self.only = Some(format!("only on {range}"));
        }
        if is("optional") {
            let only = self.only.take();
            let only = only.map_or_else(String::new, |only| format!(", {only}"));
            self.only = Some(format!("only with an optional part that names it{only}"));
        }
    }
}

/// A dependency that names its own address, as a source.
fn direct(dependency: &Dependency, place: &str) -> Source {
    let (shown, hidden) = address(place);
    let mut says = dependency.means.clone();
    if let Some(first) = says.chars().next() {
        says.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        says.push('.');
    }
    Source {
        kind: if place.starts_with("git+") {
            SourceKind::Git
        } else {
            SourceKind::File
        },
        name: dependency.name.clone(),
        address: Some(shown),
        hidden,
        says,
        packages: Vec::new(),
        line: dependency.line,
    }
}

/// The words of a list in the order they stand in. `sorted` is how the list is compared
/// elsewhere, and what is shown if it is not simply these words: a value that was hidden stays so.
fn as_written(items: &[Value], sorted: &str) -> String {
    let mut words: Vec<String> = (items.iter())
        .filter_map(|item| plain(item.get_ref()))
        .collect();
    let written = words.join(", ");
    words.sort();
    if words.join(", ") == sorted {
        clean(&written, MAX_WORDS)
    } else {
        clean(sorted, MAX_WORDS)
    }
}

fn broken(text: &str, error: &toml::de::Error) -> Broken {
    let at = error.span().map_or(0, |span| span.start).min(text.len());
    let before = text.get(..at).unwrap_or(text);
    let column = before.rsplit('\n').next().unwrap_or_default();
    Broken {
        text: clean(error.message(), MAX_WORDS),
        line: line_of(text, at),
        column: column.chars().count() + 1,
    }
}

type Locked = HashMap<String, Vec<String>>;

/// The lock file that belongs to the file in `folder`. That of uv may be further up: a workspace
/// has one for all its members.
fn lock_file(folder: &Path, root: &Path) -> Option<PathBuf> {
    let beside = ["uv.lock", "poetry.lock", "pdm.lock"];
    let mut beside = beside.iter().map(|name| folder.join(name));
    if let Some(found) = beside.find(|file| file.is_file()) {
        return Some(found);
    }
    let above = folder
        .ancestors()
        .skip(1)
        .take_while(|at| at.starts_with(root));
    above
        .map(|at| at.join("uv.lock"))
        .find(|file| file.is_file())
}

/// The versions a lock file holds, by the name an index compares. Read again when it changes.
fn locked(file: &Path) -> Option<Arc<Locked>> {
    type Kept = Option<(PathBuf, SystemTime, u64, Arc<Locked>)>;
    static LAST: Mutex<Kept> = Mutex::new(None);
    let about = fs::metadata(file).ok()?;
    let stamp = (about.modified().ok()?, about.len());
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((path, changed, size, kept)) = &*last {
        if path == file && (*changed, *size) == stamp {
            return Some(Arc::clone(kept));
        }
    }
    if about.len() > MAX_LOCK_BYTES {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    let document = DeTable::parse(&text).ok()?;
    let packages = document.get_ref().get("package")?.get_ref().as_array()?;
    let mut held = Locked::new();
    for package in packages.iter().filter_map(|one| one.get_ref().as_table()) {
        let (Some(name), Some(version)) = (
            text_of(package.get("name")),
            text_of(package.get("version")),
        ) else {
            continue;
        };
        let versions = held.entry(key(Ecosystem::Python, name)).or_default();
        let version = clean(version, 40);
        if !versions.contains(&version) {
            versions.push(version);
        }
    }
    let held = Arc::new(held);
    *last = Some((file.to_owned(), stamp.0, stamp.1, Arc::clone(&held)));
    Some(held)
}

/// What the program knows of the packages that repositories on this machine publish: whether
/// a version is behind or does not exist.
fn compare(snapshot: &Snapshot, inside: &str, text: &str, groups: &mut [Group]) {
    let own = &snapshot.own;
    let manifest = packages::pyproject(text, inside);
    let on_disk: HashSet<String> = listed(snapshot, own)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, Vec<(Option<String>, &Raw)>> = HashMap::new();
    for raw in &manifest.uses {
        if !raw.is_internal && snapshot.target(own, raw).is_none() {
            continue;
        }
        // The id as the list of versions gives it, so that a change can be asked for by it.
        let written = raw.written.as_deref().unwrap_or("");
        let id = format!("{}|{}|{}|{written}", raw.kind.word(), raw.path, raw.name);
        let number = numbers.entry(id.clone()).or_default();
        *number += 1;
        let id = format!("{id}|{number}");
        let id = on_disk.contains(&id).then_some(id);
        let name = key(Ecosystem::Python, &raw.name);
        by_name.entry(name).or_default().push((id, raw));
    }
    for dependency in groups.iter_mut().flat_map(|group| &mut group.items) {
        let Some(found) = by_name.get(&key(Ecosystem::Python, &dependency.name)) else {
            continue;
        };
        let here = found.iter().find(|(_, raw)| raw.line == dependency.line);
        let Some((id, raw)) = here.or(found.first()) else {
            continue;
        };
        let judged = judge(snapshot, own, raw);
        dependency.state = Some(judged.state).filter(|state| *state != State::Unknown);
        dependency.newest = judged.newest.map(|newest| clean(&newest, 60));
        dependency.usage.clone_from(id);
    }
}

/// Reads `text`, the content of the `pyproject.toml` at `path`. It need not be on disk as it
/// is given: the path only says where the file belongs.
pub fn pyproject(index: &Index, snapshot: &Snapshot, path: &Path, text: &str) -> Pyproject {
    let mut answer = Pyproject {
        path: path.to_string_lossy().into_owned(),
        ..Pyproject::default()
    };
    let document = match DeTable::parse(text) {
        Ok(document) => document,
        Err(error) => {
            answer.broken = Some(broken(text, &error));
            return answer;
        }
    };
    let root = &snapshot.own.root;
    let folder = path.parent().unwrap_or(root);
    let lock = lock_file(folder, root);
    let lock_name = lock.as_ref().and_then(|file| file.file_name()?.to_str());
    let file = File::new(text, document.get_ref(), lock_name);
    answer.about = file.about();
    answer.written_for = file.written_for();
    answer.groups = file.groups();
    answer.sources = file.indexes(&answer.groups);
    answer.sources.extend(file.places());
    answer.commands = file.commands();
    answer.tools = file.tools();
    answer.build = file.build();
    answer.rest = file.rest();
    if let Some(held) = lock.as_deref().and_then(locked) {
        for dependency in answer.groups.iter_mut().flat_map(|group| &mut group.items) {
            let versions = held.get(&key(Ecosystem::Python, &dependency.name));
            dependency.locked = versions.map(|versions| versions.join(", "));
        }
    }
    answer.lock = lock.as_ref().and_then(|file| {
        Some(LockFile {
            name: file.file_name()?.to_string_lossy().into_owned(),
            place: Place::new(file, None),
        })
    });
    // Inside the repository the file has a name the other answers know it by.
    let inside = path.strip_prefix(root).ok().map(|inside| {
        let parts = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy());
        parts.collect::<Vec<_>>().join("/")
    });
    if let Some(inside) = &inside {
        compare(snapshot, inside, text, &mut answer.groups);
        let folder = inside.rsplit_once('/').map_or("", |(folder, _)| folder);
        let has = file.has(&answer.groups, &answer.commands, folder.to_owned());
        answer.pipeline = jobs::pipeline(index, snapshot, &has);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_signs_in_is_no_part_of_an_address() {
        for (written, shown, hidden) in [
            (
                "https://deploy:abc123@packages.example.com/simple",
                "https://packages.example.com/simple",
                true,
            ),
            (
                "https://${USER}:${TOKEN}@packages.example.com/simple",
                "https://packages.example.com/simple",
                true,
            ),
            (
                "https://packages.example.com/simple?private_token=abc123&x=1",
                "https://packages.example.com/simple?private_token=(hidden)&x=1",
                true,
            ),
            (
                "ssh://git@git.example.com/sdk/py.git",
                "ssh://git@git.example.com/sdk/py.git",
                false,
            ),
            (
                "https://packages.example.com/simple",
                "https://packages.example.com/simple",
                false,
            ),
        ] {
            assert_eq!(address(written), (shown.to_owned(), hidden), "{written}");
        }
    }
}
