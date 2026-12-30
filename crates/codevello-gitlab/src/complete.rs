//! What can be written at a place.

use crate::cursor::{cursor, insertion, Cursor, Insertion, Slot};
use crate::git::RefKind;
use crate::include::{Site, Workspace};
use crate::keywords::{keywords, scope, values, Takes, PIPELINE_SOURCES};
use crate::pipeline::{parts, Input};
use crate::predefined::{self, PREDEFINED};
use crate::source::Source;
use crate::text::{as_yaml, block, code, plain, short};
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

/// Whether a list of suggestions helps on a line that is still empty, before anybody asked: where
/// the names cannot be known by heart.
pub fn opens_by_itself(view: &View, offset: usize) -> bool {
    cursor(&view.source, offset).is_some_and(|at| {
        at.slot == Slot::Open && !at.in_text && takes_inputs(&at.path) && at.prefix.is_empty()
    })
}

/// Whether a key at this place is an input of an included file.
fn takes_inputs(path: &[String]) -> bool {
    scope(path) == "include.inputs"
}

/// In the middle of a key, `$` starts nothing.
fn is_key_place(at: &Cursor) -> bool {
    at.has_colon && !at.in_text
}

fn inserted(workspace: &Workspace, view: &View, at: &Cursor, insertion: &Insertion) -> Vec<Item> {
    match *insertion {
        Insertion::Variable { start, end, braced } => {
            let closes = braced && !view.source.text[end..].starts_with('}');
            let tail = if closes { "}" } else { "" };
            let job = at.path.first().map(String::as_str);
            variables(workspace, view, job)
                .into_iter()
                .map(|item| Item {
                    insert: format!("{}{tail}", item.insert),
                    start,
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
    }
}

/// Every variable once, with the value that counts and where it comes from.
fn variables(workspace: &Workspace, view: &View, job: Option<&str>) -> Vec<Item> {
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
            detail: origin.unwrap_or_else(|| "GitLab settings".to_owned()),
            about: about.trim().to_owned(),
            rank: usize::from(variable.level == Level::Global),
            ..item(&variable.name, Kind::Variable)
        });
    }
    if workspace.settings.predefined_variables {
        let known = PREDEFINED.iter().filter(|(name, _)| !seen.contains(*name));
        items.extend(known.map(|(name, about)| Item {
            detail: "set by GitLab".to_owned(),
            about: format!("{about}\n\n[GitLab documentation]({})", predefined::DOCS),
            rank: 2,
            ..item(name, Kind::Variable)
        }));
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

/// The names of the variables in a text.
fn variables_in(text: &str) -> Vec<&str> {
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    text.split('$')
        .skip(1)
        .map(|part| part.trim_start_matches('{'))
        .map(|part| part.split(|c| !is_name(c)).next().unwrap_or(""))
        .collect()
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
        (item.start, item.end) = (self.at.start, self.at.end);
        self.items.push(item);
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
        for item in variables(self.workspace, self.view, job.map(String::as_str)) {
            if item.rank < 2 {
                self.key(item, Takes::Value);
            }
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
            ("job" | "default", "tags") => self.tags(),
            ("" | "job" | "default", "image" | "services") => self.images(),
            (_, "name") if scope.ends_with("image") || scope.ends_with("services") => {
                self.images();
            }
            ("" | "spec" | "job.trigger", "include") | ("include", "local") => self.local_files(),
            ("include", "file") => self.project_files(),
            ("include" | "job.trigger" | "job.needs", "project") => self.projects(),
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

    fn tags(&mut self) {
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
                    .all(|name| known.contains(*name) || predefined::predefined(name).is_some());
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
    }

    fn references_of_project(&mut self) {
        let Some(site) = self.project_beside(false) else {
            return;
        };
        let Some(repo) = site.repo else { return };
        let mut tags = repo.git.ref_names(RefKind::Tag);
        // The newest release first, as far as the names can be compared as versions.
        tags.sort_by_key(|tag| std::cmp::Reverse(version_key(tag)));
        for (rank, tag) in tags.iter().enumerate() {
            self.value(Item {
                detail: "tag".to_owned(),
                about:
                    "A tag stays the same, so your pipeline only changes when you change the tag."
                        .to_owned(),
                rank,
                ..item(tag, Kind::Reference)
            });
        }
        for branch in repo.git.ref_names(RefKind::Branch) {
            self.value(Item {
                detail: "branch".to_owned(),
                about: "A branch moves on: your pipeline changes when the branch does.".to_owned(),
                rank: tags.len(),
                ..item(&branch, Kind::Reference)
            });
        }
    }

    fn components(&mut self) {
        let own_host = self
            .view
            .site
            .repo
            .as_ref()
            .and_then(|repo| repo.host())
            .map(str::to_owned);
        for repo in self.workspace.repos.all().to_vec() {
            let Some(project) = repo.project().map(str::to_owned) else {
                continue;
            };
            let same = own_host.is_none() || repo.host() == own_host.as_deref();
            let is_own = repo.root == self.view.site.root;
            if !same && repo.named.is_none() {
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
            let mut tags = repo.git.ref_names(RefKind::Tag);
            tags.sort_by_key(|tag| version_key(tag));
            let newest = tags
                .pop()
                .or_else(|| repo.git.default_branch())
                .unwrap_or_else(|| "main".to_owned());
            for (name, path) in components {
                let version = if is_own {
                    "$CI_COMMIT_SHA".to_owned()
                } else {
                    newest.clone()
                };
                let about = self.file_about(&site, &path);
                let address = format!("$CI_SERVER_FQDN/{project}/{name}@{version}");
                self.value(Item {
                    label: format!("{project}/{name}"),
                    detail: version,
                    about,
                    ..item(&address, Kind::Component)
                });
            }
        }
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
