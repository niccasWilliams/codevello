//! What can be written at a place.

use crate::cursor::{cursor, insertion, Cursor, Insertion, Slot};
use crate::git::RefKind;
use crate::include::{variables_in, Ask, Component, Site, Standing, Workspace};
use crate::keywords::{keywords, scope, values, Takes, PIPELINE_SOURCES};
use crate::offer::{fields, literal};
use crate::origin::What;
use crate::pipeline::{parts, Input};
use crate::predefined::{self, predefined, Phase};
use crate::source::Source;
use crate::text::{as_yaml, block, code, plain, set_by_gitlab, set_in_gitlab, short};
use crate::view::{shown, Level, View};
use crate::yaml::{FileId, Node};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

/// More than anybody reads; the editor filters while one types.
const MAX_ITEMS: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    Value,
    Job,
    Template,
    Stage,
    Variable,
    Input,
    File,
    Project,
    Component,
    Reference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub kind: Kind,
    /// A few words beside the name: where it comes from.
    pub detail: String,
    /// Markdown.
    pub about: String,
    pub insert: String,
    pub start: usize,
    pub end: usize,
    /// Smaller comes first.
    pub rank: usize,
    /// There is more to suggest behind it.
    pub again: bool,
    /// The same with fields to fill in, for an editor that knows snippets.
    pub snippet: Option<String>,
}

/// Suggestions in the order of `rank`, for the place of the cursor.
pub fn complete(workspace: &mut Workspace, view: &View, offset: usize) -> Vec<Item> {
    let source = Arc::clone(&view.source);
    let Some(at) = cursor(&source, offset) else {
        return Vec::new();
    };
    let mut items = match insertion(&source, offset) {
        Some(insertion) if at.slot != Slot::Open || !is_key_place(&at) => {
            inserted(workspace, view, &at, &insertion)
        }
        _ if at.in_text => Vec::new(),
        _ => {
            let mut place = Place {
                workspace,
                view,
                at: &at,
                offset,
                items: Vec::new(),
            };
            place.run();
            place.items
        }
    };
    items.sort_by(|a, b| (a.rank, &a.label).cmp(&(b.rank, &b.label)));
    items.truncate(MAX_ITEMS);
    items
}

/// Whether a list of suggestions helps at a place where nothing is written yet, before anybody
/// asked: it is known what belongs there, and it is not between two jobs, where people only want
/// a line to stay empty.
pub fn opens_by_itself(workspace: &mut Workspace, view: &View, offset: usize) -> bool {
    let Some(at) = cursor(&view.source, offset) else {
        return false;
    };
    if at.in_text || !at.prefix.is_empty() || at.path.is_empty() {
        return false;
    }
    let (start, line) = view.source.line_at(offset);
    let (before, behind) = line.split_at((offset - start).min(line.len()));
    if !behind.trim().is_empty() {
        return false;
    }
    match at.slot {
        Slot::Open if ["", "-"].contains(&before.trim()) => {
            // Another extension may be the one that lists the keywords.
            keywords(&scope(&at.path)).next().is_some()
                || !complete(workspace, view, offset).is_empty()
        }
        Slot::Value => !complete(workspace, view, offset).is_empty(),
        _ => false,
    }
}

/// Whether a key at this place is an input of an included file.
fn takes_inputs(path: &[String]) -> bool {
    scope(path) == "include.inputs"
}

/// In the middle of a key, `$` starts nothing.
fn is_key_place(at: &Cursor) -> bool {
    at.has_colon && !at.in_text
}

fn inserted(
    workspace: &mut Workspace,
    view: &View,
    at: &Cursor,
    insertion: &Insertion,
) -> Vec<Item> {
    match *insertion {
        Insertion::Variable { start, end, braced } => {
            let closes = braced && !view.source.text[end..].starts_with('}');
            let tail = if closes { "}" } else { "" };
            let head = if braced { "${" } else { "$" };
            variables(workspace, view, &at.path)
                .into_iter()
                .map(|item| Item {
                    // With the sign, so that the list of another extension does not come first.
                    insert: format!("{head}{}{tail}", item.insert),
                    start: start - head.len(),
                    end,
                    ..item
                })
                .collect()
        }
        Insertion::Input { start, end } => {
            let written = &view.source.text[..start];
            let head = if written.ends_with("inputs.") {
                ""
            } else {
                "inputs."
            };
            let line_end = view.source.text[end..].split('\n').next().unwrap_or("");
            let tail = if line_end.trim_start().starts_with(['|', ']']) {
                ""
            } else {
                " ]]"
            };
            let inputs = declared(&view.source);
            inputs
                .iter()
                .map(|input| Item {
                    insert: format!("{head}{}{tail}", input.name),
                    start,
                    end,
                    ..input_item(input)
                })
                .collect()
        }
        Insertion::PipelineSource { start, end } => PIPELINE_SOURCES
            .iter()
            .enumerate()
            .map(|(rank, (value, about))| Item {
                label: (*value).to_owned(),
                kind: Kind::Value,
                detail: String::new(),
                about: (*about).to_owned(),
                insert: (*value).to_owned(),
                start,
                end,
                rank,
                again: false,
                snippet: None,
            })
            .collect(),
    }
}

/// The inputs a file declares itself.
fn declared(source: &Source) -> Vec<Input> {
    let spec = parts(&source.parsed).spec;
    let inputs = spec.as_ref().and_then(|spec| spec.get("inputs"));
    inputs
        .map(crate::pipeline::declarations)
        .unwrap_or_default()
}

fn item(label: &str, kind: Kind) -> Item {
    Item {
        label: label.to_owned(),
        kind,
        detail: String::new(),
        about: String::new(),
        insert: label.to_owned(),
        start: 0,
        end: 0,
        rank: 0,
        again: false,
        snippet: None,
    }
}

/// From when on a variable has to be known to be of use at a place.
pub fn phase_at(path: &[String]) -> Phase {
    let first = path.first().map(String::as_str);
    if first == Some("include") {
        return Phase::Before;
    }
    let conditions = ["if", "exists", "changes"];
    let in_condition = path
        .windows(2)
        .any(|pair| pair[0] == "rules" && conditions.contains(&pair[1].as_str()));
    if in_condition || first == Some("workflow") {
        return Phase::Created;
    }
    Phase::Job
}

/// The variables that are most often what is meant at a place, the likeliest first.
fn likely(path: &[String]) -> &'static [&'static str] {
    let is_in = |key: &str| path.iter().any(|part| part == key);
    if is_in("rules") || is_in("workflow") {
        return &[
            "CI_PIPELINE_SOURCE",
            "CI_COMMIT_BRANCH",
            "CI_DEFAULT_BRANCH",
            "CI_COMMIT_TAG",
            "CI_MERGE_REQUEST_TARGET_BRANCH_NAME",
            "CI_OPEN_MERGE_REQUESTS",
            "CI_COMMIT_REF_PROTECTED",
            "CI_COMMIT_MESSAGE",
        ];
    }
    if is_in("include") {
        return &[
            "CI_SERVER_FQDN",
            "CI_PROJECT_PATH",
            "CI_PROJECT_NAMESPACE",
            "CI_PROJECT_ROOT_NAMESPACE",
            "CI_COMMIT_SHA",
        ];
    }
    if is_in("image") || is_in("services") {
        return &[
            "CI_REGISTRY_IMAGE",
            "CI_REGISTRY",
            "CI_DEPENDENCY_PROXY_GROUP_IMAGE_PREFIX",
            "CI_COMMIT_SHORT_SHA",
            "CI_COMMIT_REF_SLUG",
            "CI_COMMIT_TAG",
        ];
    }
    if is_in("environment") {
        return &[
            "CI_COMMIT_REF_SLUG",
            "CI_ENVIRONMENT_SLUG",
            "CI_COMMIT_BRANCH",
            "CI_MERGE_REQUEST_IID",
        ];
    }
    &[]
}

/// Behind everything that can be used at a place.
const NOT_YET: usize = 500;

/// Every variable a place can use, by where it comes from and what it is about. Those that have
/// no value there yet come last and say so.
fn variables(workspace: &mut Workspace, view: &View, path: &[String]) -> Vec<Item> {
    let phase = phase_at(path);
    let mut items = known_in_files(workspace, view, path.first().map(String::as_str));
    let mut seen: HashSet<String> = items.iter().map(|item| item.label.clone()).collect();
    if phase == Phase::Before {
        // GitLab reads the includes before it reads variables from files.
        for item in items.iter_mut().filter(|item| item.detail != IN_SETTINGS) {
            item.rank = NOT_YET;
            item.detail = String::from("not known in include");
        }
    }
    for one in workspace.variables_of_server(&view.site) {
        if !seen.insert(one.name.clone()) {
            continue;
        }
        let place = one.group.as_ref();
        items.push(Item {
            detail: place.map_or("set for the project".to_owned(), |group| {
                format!("set for the group {group}")
            }),
            about: set_in_gitlab(&one),
            rank: 2,
            ..item(&one.name, Kind::Variable)
        });
    }
    if !workspace.settings.predefined_variables {
        return items;
    }
    let likely = likely(path);
    for one in predefined::all().filter(|one| !seen.contains(one.name)) {
        let topic = one.topic();
        let place = likely.iter().position(|name| *name == one.name);
        let (rank, detail) = if one.phase > phase {
            (
                NOT_YET + 1 + topic as usize,
                "no value yet at this place".to_owned(),
            )
        } else {
            let rank = place.map_or(20 + topic as usize, |place| 3 + place);
            (rank, format!("GitLab · {}", topic.label()))
        };
        let value = workspace.value_of(one.name, &view.site);
        items.push(Item {
            detail,
            about: set_by_gitlab(&one, value.as_deref()),
            rank,
            ..item(one.name, Kind::Variable)
        });
    }
    items
}

const IN_SETTINGS: &str = "GitLab settings";

/// Every variable of the files and the settings once, with the value that counts and where it
/// comes from.
fn known_in_files(workspace: &Workspace, view: &View, job: Option<&str>) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for variable in workspace.variables(view, job) {
        if !seen.insert(variable.name.clone()) {
            continue;
        }
        let origin = variable.span.map(|span| view.origin(workspace, span).label);
        let mut about = plain(&variable.about);
        if let Some(value) = variable.value.filter(|value| !value.is_empty()) {
            about = format!("{}\n\n{about}", code(&short(&value)));
        }
        if let Some(origin) = &origin {
            about = format!("{about}\n\n{}: {}", variable.level.describe(), code(origin));
        } else {
            about = format!("{about}\n\n{}", variable.level.describe());
        }
        items.push(Item {
            detail: origin.unwrap_or_else(|| IN_SETTINGS.to_owned()),
            about: about.trim().to_owned(),
            rank: usize::from(variable.level == Level::Global),
            ..item(&variable.name, Kind::Variable)
        });
    }
    items
}

fn input_item(input: &Input) -> Item {
    let mut about = input.description.as_deref().map(plain).unwrap_or_default();
    if !input.options.is_empty() {
        let options: Vec<_> = input.options.iter().map(|option| code(option)).collect();
        about = format!("{about}\n\nOne of {}", options.join(", "));
    }
    if let Some(regex) = &input.regex {
        about = format!("{about}\n\nHas to match {}", code(regex));
    }
    let default = input.default.as_ref().map(|default| match default.text() {
        Some(text) => code(&short(&shown(&input.name, text))),
        None => "a list".to_owned(),
    });
    if let Some(default) = default {
        about = format!("{about}\n\nWithout a value: {default}");
    }
    let need = if input.is_required() {
        "required"
    } else {
        "optional"
    };
    Item {
        detail: format!("{}, {need}", input.kind),
        about: about.trim().to_owned(),
        rank: usize::from(!input.is_required()),
        ..item(&input.name, Kind::Input)
    }
}

struct Place<'a> {
    workspace: &'a mut Workspace,
    view: &'a View,
    at: &'a Cursor,
    offset: usize,
    items: Vec<Item>,
}

impl Place<'_> {
    fn run(&mut self) {
        if let Slot::Reference(path) = &self.at.slot {
            self.references(path);
            return;
        }
        let path = &self.at.path;
        if let Some((name, above)) = path.split_last() {
            self.values(&scope(above), name);
        }
        if self.at.slot == Slot::Open {
            self.keys(&scope(path));
        }
    }

    /// Adds a suggestion for a value, in quotes where it needs them.
    fn value(&mut self, mut item: Item) {
        if self.at.listed.contains(&item.label) {
            return;
        }
        if !self.at.quoted && needs_quotes(&item.insert) {
            item.insert = format!(
                "\"{}\"",
                item.insert.replace('\\', "\\\\").replace('"', "\\\"")
            );
        }
        if self.at.needs_blank {
            item.insert.insert(0, ' ');
        }
        if self.needs_dash() {
            item.insert.insert_str(0, "- ");
        }
        (item.start, item.end) = (self.at.start, self.at.end);
        self.items.push(item);
    }

    /// Whether the place is on a new line below a key that takes a list, where an item begins
    /// with a dash.
    fn needs_dash(&self) -> bool {
        const LISTS: [&str; 9] = [
            "rules",
            "needs",
            "dependencies",
            "services",
            "tags",
            "stages",
            "extends",
            "include",
            "file",
        ];
        let (line_start, line) = self.view.source.line_at(self.offset);
        let is_first = line[..self.at.start - line_start].trim().is_empty();
        let takes_list = (self.at.path.last()).is_some_and(|key| LISTS.contains(&key.as_str()));
        self.at.slot == Slot::Open && is_first && takes_list && self.at.beside.is_empty()
    }

    /// Adds a suggestion for a key, with what follows it.
    fn key(&mut self, mut item: Item, takes: Takes) {
        if self.at.beside.contains_key(&item.label) {
            return;
        }
        (item.start, item.end) = (self.at.start, self.at.end);
        if !self.at.has_colon {
            let (line_start, line) = self.view.source.line_at(self.offset);
            let indent = line.len() - line.trim_start_matches(' ').len();
            let in_brackets = line[..self.at.start - line_start].contains(['{', '[']);
            // An editor indents a new line like the current one, which may begin with a dash.
            let further = " ".repeat((self.at.start - line_start).saturating_sub(indent) + 2);
            item.insert.push(':');
            let dash = if self.needs_dash() { "- " } else { "" };
            item.insert.insert_str(0, dash);
            let further = format!("{further}{}", " ".repeat(dash.len()));
            let lines = match takes {
                Takes::List if !in_brackets => ["\n", &further, "- "],
                Takes::Keys if !in_brackets => ["\n", &further, ""],
                _ => [" ", "", ""],
            };
            item.insert.extend(lines);
        }
        self.items.push(item);
    }

    fn keys(&mut self, scope: &str) {
        let path = &self.at.path;
        if takes_inputs(path) {
            self.inputs();
            return;
        }
        if scope == "variables" || scope.ends_with(".variables") {
            self.known_variables();
            return;
        }
        if path.is_empty() {
            self.jobs_of_others();
        }
        if !self.workspace.settings.keywords {
            return;
        }
        let first_line = self.view.source.text[..self.at.start].trim().is_empty();
        for (rank, keyword) in keywords(scope).enumerate() {
            // A header stands at the top or not at all, and in it nothing else.
            let fits = match keyword.name {
                _ if !path.is_empty() => true,
                "spec" => first_line,
                _ => !self.at.in_header,
            };
            if !fits {
                continue;
            }
            let item = Item {
                about: format!(
                    "{}\n\n[GitLab documentation]({})",
                    keyword.about,
                    keyword.link()
                ),
                rank: 100 + rank,
                again: true,
                ..item(keyword.name, Kind::Keyword)
            };
            self.key(item, keyword.takes);
        }
    }

    /// Jobs other files bring in: writing one of them here changes it.
    fn jobs_of_others(&mut self) {
        if self.at.in_header {
            return;
        }
        let jobs: Vec<_> = self
            .view
            .pipeline
            .jobs()
            .map(|(name, _)| name.to_owned())
            .collect();
        for name in jobs {
            let definitions = self.view.pipeline.definitions(&name);
            if definitions
                .iter()
                .any(|definition| definition.key_span.file == self.view.file)
            {
                continue;
            }
            let mut item = self.job(&name);
            item.about = format!(
                "Changes this job for your pipeline: what you write here is laid over it.\n\n{}",
                item.about
            );
            item.rank = 200;
            self.key(item, Takes::Keys);
        }
    }

    fn known_variables(&mut self) {
        let job = self.at.path.first().filter(|_| self.at.path.len() > 1);
        for item in known_in_files(self.workspace, self.view, job.map(String::as_str)) {
            self.key(item, Takes::Value);
        }
    }

    /// A job with where it comes from and what it does.
    fn job(&self, name: &str) -> Item {
        let hidden = name.starts_with('.');
        let kind = if hidden { Kind::Template } else { Kind::Job };
        let Some(definition) = self.view.pipeline.definitions(name).last() else {
            return item(name, kind);
        };
        let span = definition.key_span;
        let comment = self
            .workspace
            .files
            .get(span.file)
            .comment_above(span.start);
        let mut about = comment.as_deref().map(plain).unwrap_or_default();
        if let Some(job) = self.view.pipeline.job(name) {
            let job = self.view.pipeline.without_references(&job.node);
            let yaml = as_yaml(self.workspace, self.view, &job);
            let lines: Vec<_> = yaml.lines().take(14).collect();
            about = format!("{about}\n\n{}", block(&lines.join("\n")));
        }
        Item {
            detail: self.view.origin(self.workspace, span).label,
            about: about.trim().to_owned(),
            ..item(name, kind)
        }
    }

    fn values(&mut self, scope: &str, name: &str) {
        match (scope, name) {
            ("job", "extends") => self.jobs(true),
            ("job" | "job.rules", "needs")
            | ("job", "dependencies")
            | ("job.needs", "job")
            | ("job.environment", "on_stop") => self.jobs(false),
            ("job", "stage") => self.stages(),
            ("job" | "default", "tags") => self.runner_tags(),
            ("" | "job" | "default", "image" | "services") => self.images(),
            (_, "name") if scope.ends_with("image") || scope.ends_with("services") => {
                self.images();
            }
            ("" | "spec" | "job.trigger", "include") | ("include", "local") => self.local_files(),
            ("include", "file") => self.project_files(),
            ("include" | "job.trigger" | "job.needs", "project") => self.projects(),
            ("job", "environment") | ("job.environment", "name") => self.environments(),
            ("include" | "job.needs", "ref") | ("job.trigger", "branch") => {
                self.references_of_project();
            }
            ("include", "component") => self.components(),
            ("include.inputs", _) => self.input_values(name),
            _ => {}
        }
        if self.workspace.settings.keywords {
            for (rank, (value, about)) in values(scope, name).iter().enumerate() {
                self.value(Item {
                    about: (*about).to_owned(),
                    rank,
                    ..item(value, Kind::Value)
                });
            }
        }
    }

    fn jobs(&mut self, to_extend: bool) {
        let own = self.at.path.first().cloned().unwrap_or_default();
        let jobs: Vec<_> = self
            .view
            .pipeline
            .jobs()
            .map(|(name, _)| name.to_owned())
            .collect();
        for name in jobs {
            let hidden = name.starts_with('.');
            if name == own || (hidden && !to_extend) {
                continue;
            }
            // A job that is built on this one cannot be its base.
            if to_extend
                && self
                    .view
                    .pipeline
                    .job(&name)
                    .is_some_and(|job| job.bases.contains(&own))
            {
                continue;
            }
            let item = self.job(&name);
            let rank = usize::from(to_extend && !hidden);
            self.value(Item { rank, ..item });
        }
    }

    fn stages(&mut self) {
        let stages = self.view.pipeline.stages();
        let count = stages.len() - 2;
        for (rank, stage) in stages.iter().enumerate() {
            let (detail, last) = match stage.as_str() {
                ".pre" => ("before all others".to_owned(), true),
                ".post" => ("after all others".to_owned(), true),
                _ => (format!("{rank} of {count}"), false),
            };
            let used = self.view.pipeline.jobs().filter(|(_, job)| {
                job.get("stage").and_then(|stage| stage.text()) == Some(stage.as_str())
            });
            let jobs: Vec<_> = used.map(|(name, _)| code(name)).take(8).collect();
            let about = if jobs.is_empty() {
                String::new()
            } else {
                format!("With {}", jobs.join(", "))
            };
            self.value(Item {
                detail,
                about,
                rank: if last { 100 + rank } else { rank },
                ..item(stage, Kind::Stage)
            });
        }
    }

    fn runner_tags(&mut self) {
        let mut seen = HashSet::new();
        let mut tags = Vec::new();
        let sections = self
            .view
            .pipeline
            .jobs()
            .map(|(_, node)| node)
            .chain(self.view.pipeline.get("default"));
        for node in sections {
            for tag in node.get("tags").map(Node::items).unwrap_or_default() {
                if let Some(text) = tag.text().filter(|text| seen.insert((*text).to_owned())) {
                    let detail = self.view.origin(self.workspace, tag.span).label;
                    tags.push(Item {
                        detail,
                        ..item(text, Kind::Value)
                    });
                }
            }
        }
        for tag in tags {
            self.value(tag);
        }
    }

    /// Images that pipelines on this machine use, the most used first.
    fn images(&mut self) {
        let mut images: Vec<_> = self.workspace.images.iter().collect();
        images.sort_by_key(|(_, uses)| std::cmp::Reverse(uses.len()));
        let known: HashSet<String> = self
            .workspace
            .variables(self.view, self.at.path.first().map(String::as_str))
            .into_iter()
            .map(|variable| variable.name)
            .collect();
        let mut items = Vec::new();
        for (image, uses) in images {
            // Elsewhere a variable may have another value, or none.
            let is_usable = !image.contains("$[[")
                && variables_in(image)
                    .iter()
                    .all(|name| known.contains(*name) || predefined(name).is_some());
            if !is_usable || !self.workspace.settings.is_reachable(image) {
                continue;
            }
            let repos: BTreeSet<_> = uses.iter().map(|used| &used.repo).collect();
            let places: Vec<_> = (uses.iter().take(5))
                .map(|used| code(&format!("{} {}:{}", used.repo, used.path, used.line)))
                .collect();
            let more = uses.len().saturating_sub(places.len());
            let more = if more > 0 {
                format!("\n\nand {more} more")
            } else {
                String::new()
            };
            items.push(Item {
                detail: match repos.len() {
                    1 => format!("used in {}", uses[0].repo),
                    count => format!("used in {count} repositories"),
                },
                about: format!("Used in\n\n{}{more}", places.join("\n\n")),
                rank: items.len(),
                ..item(image, Kind::Value)
            });
        }
        for item in items {
            self.value(item);
        }
    }

    fn references(&mut self, path: &[String]) {
        if path.is_empty() {
            let entries = self.view.pipeline.root.map().into_iter().flatten();
            let names: Vec<_> = entries.map(|entry| entry.key.clone()).collect();
            for name in names
                .iter()
                .filter(|name| *name != "stages" && *name != "workflow")
            {
                let item = self.job(name);
                let rank = usize::from(!name.starts_with('.'));
                self.value(Item { rank, ..item });
            }
            return;
        }
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let Some(target) = self.view.pipeline.reference(&path) else {
            return;
        };
        for entry in target.map().into_iter().flatten() {
            let detail = self.view.origin(self.workspace, entry.key_span).label;
            let about = block(&as_yaml(self.workspace, self.view, &entry.value));
            self.value(Item {
                detail,
                about,
                ..item(&entry.key, Kind::Reference)
            });
        }
    }

    fn local_files(&mut self) {
        let listing = self.workspace.listing(&self.view.site);
        let own = self.view.path.clone();
        let slash = if self.at.prefix.starts_with('/') {
            "/"
        } else {
            ""
        };
        for path in listing.iter().filter(|path| **path != own) {
            // Files of a pipeline are usually kept together or named after it.
            let likely =
                path.contains("ci/") || path.contains("gitlab") || path.starts_with("templates/");
            self.value(Item {
                rank: usize::from(!likely),
                ..item(&format!("{slash}{path}"), Kind::File)
            });
        }
    }

    /// The checkout the `project` beside the cursor names.
    fn project_beside(&mut self, with_reference: bool) -> Option<Site> {
        // In a list of files, the project stands beside the list and not beside the place.
        let include = self.view.include_at(self.offset);
        let field = |name: &str| {
            let beside = self.at.beside.get(name).cloned();
            beside.or_else(|| Some(include.as_ref()?.entry.get(name)?.text()?.to_owned()))
        };
        let project = self
            .workspace
            .expand(&field("project")?, &self.view.site)
            .ok()?;
        let reference = field("ref").filter(|name| with_reference && !name.is_empty());
        let root = self.view.site.clone();
        let found = self
            .workspace
            .project(&project, None, reference.as_deref(), &root);
        found.ok().map(|(site, _)| site)
    }

    fn project_files(&mut self) {
        let Some(site) = self.project_beside(true) else {
            return;
        };
        let listing = self.workspace.listing(&site);
        for path in listing.iter() {
            let about = self.file_about(&site, path);
            let likely =
                !about.is_empty() || path.starts_with("templates/") || path.contains("ci/");
            self.value(Item {
                about,
                rank: usize::from(!likely),
                detail: site.label().unwrap_or_default(),
                ..item(&format!("/{path}"), Kind::File)
            });
        }
    }

    /// The comment at the top of a file that was read already. Reading hundreds only to list
    /// them would be felt.
    fn file_about(&mut self, site: &Site, path: &str) -> String {
        const READ_UP_TO: usize = 40;
        if self.items.len() >= READ_UP_TO {
            return String::new();
        }
        let Ok(file) = self.workspace.read(site, path) else {
            return String::new();
        };
        about_file(self.workspace, file)
    }

    fn projects(&mut self) {
        let own = self.view.site.root.clone();
        let host = self
            .view
            .site
            .repo
            .as_ref()
            .and_then(|repo| repo.host())
            .map(str::to_owned);
        let mut seen = HashSet::new();
        for repo in self.workspace.repos.all().to_vec() {
            let Some(project) = repo.project() else {
                continue;
            };
            // The same GitLab first; a project elsewhere cannot be included.
            let elsewhere =
                repo.named.is_none() && host.is_some() && repo.host() != host.as_deref();
            if repo.root == own || !seen.insert(project.to_owned()) {
                continue;
            }
            self.value(Item {
                detail: repo.root.display().to_string(),
                rank: usize::from(elsewhere),
                ..item(project, Kind::Project)
            });
        }
        let root = self.view.site.clone();
        for project in (self.workspace).names_of_server(&root, None, What::Projects) {
            if !seen.insert(project.clone()) || is_own(&root, &project) {
                continue;
            }
            self.value(Item {
                detail: "on the GitLab server".to_owned(),
                rank: 2,
                ..item(&project, Kind::Project)
            });
        }
    }

    /// The environments the jobs of this pipeline and the project in GitLab have.
    fn environments(&mut self) {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        for (_, job) in self.view.pipeline.jobs() {
            let Some(node) = job.get("environment") else {
                continue;
            };
            let Some(name) = node.text().or_else(|| node.get("name")?.text()) else {
                continue;
            };
            if !name.contains("$[[") && seen.insert(name.to_owned()) {
                let detail = self.view.origin(self.workspace, node.span).label;
                found.push((name.to_owned(), detail));
            }
        }
        let root = self.view.site.clone();
        for name in (self.workspace).names_of_server(&root, None, What::Environments) {
            if seen.insert(name.clone()) {
                found.push((name, "exists in GitLab".to_owned()));
            }
        }
        for (name, detail) in found {
            self.value(Item {
                detail,
                ..item(&name, Kind::Value)
            });
        }
    }

    fn references_of_project(&mut self) {
        let root = self.view.site.clone();
        let include = self.view.include_at(self.offset);
        let beside = self.at.beside.get("project").cloned();
        let project = beside.or_else(|| Some(include?.entry.get("project")?.text()?.to_owned()));
        let Some(project) = project.and_then(|name| self.workspace.expand(&name, &root).ok())
        else {
            return;
        };
        let count = self.tags(&project, self.at.start);
        let site = self.project_beside(false);
        let branches = site.and_then(|site| site.repo);
        let branches = branches.map(|repo| repo.git.ref_names(RefKind::Branch));
        for branch in branches.unwrap_or_default() {
            self.value(Item {
                detail: "branch".to_owned(),
                about: "A branch moves on: your pipeline changes when the branch does.".to_owned(),
                rank: count,
                ..item(&branch, Kind::Reference)
            });
        }
    }

    /// The tags of a project from `start` on, the newest first. Returns how many there are.
    fn tags(&mut self, project: &str, start: usize) -> usize {
        let root = self.view.site.clone();
        let tags = self.workspace.tags_of(project, &root);
        for (rank, tag) in tags.iter().enumerate() {
            self.value(Item {
                detail: if rank == 0 { "newest tag" } else { "tag" }.to_owned(),
                about:
                    "A tag stays the same, so your pipeline only changes when you change the tag."
                        .to_owned(),
                rank,
                ..item(tag, Kind::Reference)
            });
            if let Some(item) = self.items.last_mut().filter(|item| item.label == *tag) {
                item.start = start;
            }
        }
        tags.len()
    }

    /// The versions a component can be included in, behind the `@`.
    fn component_versions(&mut self, path: &str) {
        let root = self.view.site.clone();
        let Ok((path, _)) = self.workspace.component_path(path, &root) else {
            return;
        };
        let address = format!("{path}@x");
        let Some(component) = Component::parse(&address) else {
            return;
        };
        let start = self.at.start + self.at.prefix.find('@').map_or(0, |at| at + 1);
        let count = self.tags(component.project, start);
        if count == 0 {
            return;
        }
        self.value(Item {
            detail: "moves on with every release".to_owned(),
            about: "Always the newest release. Your pipeline changes when there is a new one."
                .to_owned(),
            rank: count,
            ..item("~latest", Kind::Reference)
        });
        if let Some(item) = self.items.last_mut() {
            item.start = start;
        }
    }

    fn components(&mut self) {
        if let Some((path, _)) = self.at.prefix.clone().split_once('@') {
            self.component_versions(path);
            return;
        }
        let root = self.view.site.clone();
        let own_host = root.repo.as_ref().and_then(|repo| repo.host());
        let mut seen = HashSet::new();
        for repo in self.workspace.repos.all().to_vec() {
            let Some(project) = repo.project().map(str::to_owned) else {
                continue;
            };
            let found = self.workspace.repos.find(&project, own_host, None);
            let is_other = found.is_none_or(|found| found.other_host);
            if is_other && repo.named.is_none() || !seen.insert(project.clone()) {
                continue;
            }
            let site = Site {
                root: repo.root.clone(),
                repo: Some(Arc::clone(&repo)),
                at: crate::include::At::Working,
            };
            let components = self.workspace.components(&site);
            if components.is_empty() {
                continue;
            }
            let version = if repo.root == root.root {
                "$CI_COMMIT_SHA".to_owned()
            } else {
                let newest = self.workspace.tags_of(&project, &root).into_iter().next();
                newest
                    .or_else(|| repo.git.default_branch())
                    .unwrap_or_else(|| "main".to_owned())
            };
            self.components_in(&project, components, &version);
        }
        self.components_of_server(&seen);
    }

    /// Projects that are only on the server, and the components of the one that is written.
    fn components_of_server(&mut self, here: &HashSet<String>) {
        let root = self.view.site.clone();
        let written = self.at.prefix.split_once('/').map(|(_, rest)| rest);
        let written = written.unwrap_or_default().to_owned();
        for project in (self.workspace).names_of_server(&root, None, What::Projects) {
            if here.contains(&project) || is_own(&root, &project) {
                continue;
            }
            if written.starts_with(&format!("{project}/")) {
                let version = self.workspace.tags_of(&project, &root).into_iter().next();
                let site = (self.workspace).project(&project, None, version.as_deref(), &root);
                if let Ok((site, standing)) = site {
                    let components = self.workspace.components(&site);
                    let name = match standing {
                        Standing::Served { name } => Some(name),
                        _ => None,
                    };
                    let version = version.or(name).unwrap_or_else(|| "main".to_owned());
                    self.components_in(&project, components, &version);
                }
                continue;
            }
            self.value(Item {
                label: project.clone(),
                detail: "project on the GitLab server".to_owned(),
                rank: 50,
                again: true,
                ..item(&format!("$CI_SERVER_FQDN/{project}/"), Kind::Component)
            });
        }
    }

    /// Components with their address, and with fields for what they need.
    fn components_in(&mut self, project: &str, found: Vec<(String, String)>, version: &str) {
        const READ_UP_TO: usize = 40;
        let root = self.view.site.clone();
        for (name, _) in found {
            let address = format!("$CI_SERVER_FQDN/{project}/{name}@{version}");
            let (mut about, mut needed) = (String::new(), Vec::new());
            if self.items.len() < READ_UP_TO {
                let ask = Ask::Component(address.clone());
                let located = self
                    .workspace
                    .locate(&ask, &root, &root)
                    .unwrap_or_default();
                for one in located {
                    about = about_file(self.workspace, one.file);
                    needed = self.workspace.inputs(one.file, &one.site).list;
                    needed.retain(Input::is_required);
                }
            }
            self.value(Item {
                label: format!("{project}/{name}"),
                detail: version.to_owned(),
                about,
                ..item(&address, Kind::Component)
            });
            let fields = self.fields_below(&needed);
            if let Some(item) = self.items.last_mut() {
                item.snippet = fields.map(|fields| literal(&item.insert) + &fields);
            }
        }
    }

    /// Lines with a field for each input, to follow the line of the cursor. `None` if nothing is
    /// needed or something else is there already.
    fn fields_below(&self, needed: &[Input]) -> Option<String> {
        let (start, line) = self.view.source.line_at(self.offset);
        let behind = line.get(self.at.end - start..).unwrap_or_default();
        let is_free = behind.trim_matches(['"', '\'', ' ']).is_empty();
        let taken = self.at.beside.contains_key("inputs");
        if needed.is_empty() || !is_free || taken || self.at.quoted || line.contains('{') {
            return None;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        // An editor indents the new lines like the one of the cursor.
        let below = " ".repeat(line.find("component")?.checked_sub(indent)?);
        let needed: Vec<_> = needed.iter().collect();
        let fields = fields(&needed, &format!("{below}  "));
        Some(format!("\n{below}inputs:\n{fields}"))
    }

    /// The file whose inputs are set at the cursor.
    fn included_inputs(&mut self) -> Vec<Input> {
        let Some(include) = self.view.include_at(self.offset) else {
            return Vec::new();
        };
        let site = self.view.site.clone();
        let Ok(found) = self.workspace.locate(&include.ask, &site, &site) else {
            return Vec::new();
        };
        let mut inputs = Vec::new();
        for located in found {
            inputs.extend(self.workspace.inputs(located.file, &located.site).list);
        }
        inputs
    }

    fn inputs(&mut self) {
        for input in self.included_inputs() {
            let takes = if input.kind == "array" {
                Takes::List
            } else {
                Takes::Value
            };
            let has_default = (input.default.as_ref().and_then(|default| default.text()))
                .is_some_and(|text| !text.is_empty());
            let again = !input.options.is_empty() || input.kind == "boolean" || has_default;
            self.key(
                Item {
                    again,
                    ..input_item(&input)
                },
                takes,
            );
        }
    }

    fn input_values(&mut self, name: &str) {
        let inputs = self.included_inputs();
        let Some(input) = inputs.iter().find(|input| input.name == name) else {
            return;
        };
        if input.options.is_empty() && name.ends_with("stage") {
            self.stages();
        }
        let mut choices = input.options.clone();
        if input.kind == "boolean" {
            choices = vec!["true".to_owned(), "false".to_owned()];
        }
        let default = input
            .default
            .as_ref()
            .and_then(|default| default.text())
            .map(str::to_owned);
        choices.extend(
            default
                .iter()
                .filter(|default| !input.options.contains(default))
                .cloned(),
        );
        choices.dedup();
        for (rank, choice) in choices
            .iter()
            .filter(|choice| !choice.is_empty())
            .enumerate()
        {
            let is_default = default.as_ref() == Some(choice);
            self.value(Item {
                detail: if is_default {
                    "used without a value".to_owned()
                } else {
                    String::new()
                },
                rank,
                ..item(choice, Kind::Value)
            });
        }
    }
}

fn is_own(root: &Site, project: &str) -> bool {
    let own = root.repo.as_ref().and_then(|repo| repo.project());
    own.is_some_and(|own| own.eq_ignore_ascii_case(project))
}

/// What a file says about itself: the description in its header, or the comment at its top,
/// and the inputs it takes.
pub fn about_file(workspace: &Workspace, file: FileId) -> String {
    let source = workspace.files.get(file);
    let spec = parts(&source.parsed).spec;
    let described = spec
        .as_ref()
        .and_then(|spec| spec.get("description")?.text().map(str::to_owned));
    let comment = || {
        let lines = source.text.trim_start_matches('\u{feff}').lines().take(12);
        let lines = lines.map_while(|line| line.trim().strip_prefix('#'));
        let text: Vec<_> = lines
            .map(|line| line.trim_matches(['#', ' ', '=', '-', '*']))
            .collect();
        text.join("\n").trim().to_owned()
    };
    let mut about = plain(&described.unwrap_or_else(comment));
    let mut inputs = declared(source);
    inputs.sort_by_key(|input| !input.is_required());
    if !inputs.is_empty() {
        let inputs: Vec<_> = inputs.iter().map(input_line).collect();
        about = format!("{about}\n\nInputs:\n{}", inputs.join("\n"));
    }
    about.trim().to_owned()
}

/// An input in one line of a list.
pub fn input_line(input: &Input) -> String {
    let need = if input.is_required() {
        ", required".to_owned()
    } else {
        let default = input.default.as_ref().and_then(|default| default.text());
        let default = default.filter(|default| !default.is_empty());
        default.map_or_else(String::new, |default| {
            format!(
                ", {} if not set",
                code(&short(&shown(&input.name, default)))
            )
        })
    };
    let about = input.description.as_deref().unwrap_or_default();
    let about = about.lines().next().unwrap_or_default();
    let about = if about.is_empty() {
        String::new()
    } else {
        format!(": {}", plain(about))
    };
    format!(
        "- {} ({}{need}){about}",
        code(&input.name),
        plain(&input.kind)
    )
}

/// Makes `v1.10.0` greater than `v1.9.0`, and everything that is no version smaller than both.
pub fn version_key(tag: &str) -> (Vec<u64>, bool, String) {
    let bare = tag.strip_prefix('v').unwrap_or(tag);
    let (numbers, rest) = match bare.split_once('-') {
        Some((numbers, _)) => (numbers, true),
        None => (bare, false),
    };
    let parsed: Option<Vec<u64>> = numbers.split('.').map(|part| part.parse().ok()).collect();
    (parsed.unwrap_or_default(), !rest, tag.to_owned())
}

/// Whether plain text would be read as something else than itself.
fn needs_quotes(text: &str) -> bool {
    text.starts_with([
        '!', '&', '*', '[', '{', '#', '|', '>', '@', '`', '%', '"', '\'', ',',
    ]) || text.contains(": ")
        || text.contains(" #")
        || text.ends_with(':')
        || text.trim() != text
}
