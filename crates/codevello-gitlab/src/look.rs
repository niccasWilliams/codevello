//! What something in a file means and where it is defined.

use crate::complete::{about_file, input_line};
use crate::include::{Ask, Component, Gap, Include, Located, Site, Workspace};
use crate::keywords::{keyword, scope, values};
use crate::pipeline::{parts, Input, GLOBAL_KEYS};
use crate::predefined;
use crate::text::{
    as_yaml, block, code, gap, plain, set_by_gitlab, set_in_gitlab, short, standing, with_origins,
};
use crate::view::{redacted, Variable, View};
use crate::yaml::{Node, Span, Value};
use std::sync::Arc;

/// Something a file names, at a place in it.
#[derive(Debug, Clone)]
enum Target {
    Keyword {
        scope: String,
        name: String,
    },
    /// One of the fixed values of a keyword.
    Choice {
        scope: String,
        name: String,
        value: String,
    },
    Job(String),
    Stage(String),
    Variable {
        name: String,
        job: Option<String>,
    },
    /// An input this file declares.
    OwnInput(String),
    /// An input of the file that is included here.
    Input(String),
    Include,
    /// All includes of this file, at the key they stand under.
    Includes,
    /// The inputs of the file that is included here.
    Inputs,
    Reference(Vec<String>),
}

/// The keys above a place, and what is there.
struct Hit {
    path: Vec<String>,
    /// The place is on the last key of `path`, not behind it.
    on_key: bool,
    node: Arc<Node>,
    span: Span,
}

fn find(node: &Arc<Node>, offset: usize, path: &mut Vec<String>) -> Option<Hit> {
    if node.reference().is_some() && node.span.contains(offset) {
        return Some(Hit {
            path: path.clone(),
            on_key: false,
            node: Arc::clone(node),
            span: node.span,
        });
    }
    match &node.value {
        Value::Map(map) => {
            // Entries taken over from an anchor stand elsewhere in the same file.
            for entry in map {
                let on_key = entry.key_span.contains(offset);
                if !on_key && !entry.value.span.contains(offset) {
                    continue;
                }
                path.push(entry.key.clone());
                if on_key {
                    return Some(Hit {
                        path: path.clone(),
                        on_key,
                        node: Arc::clone(&entry.value),
                        span: entry.key_span,
                    });
                }
                if let Some(hit) = find(&entry.value, offset, path) {
                    return Some(hit);
                }
                path.pop();
            }
            None
        }
        Value::Seq(items) => {
            let mut items = items.iter().filter(|item| item.span.contains(offset));
            items.find_map(|item| find(item, offset, path))
        }
        _ => node.span.contains(offset).then(|| Hit {
            path: path.clone(),
            on_key: false,
            node: Arc::clone(node),
            span: node.span,
        }),
    }
}

/// The keys above the value at a place, and the value itself. The key counts as well.
pub fn value_at(view: &View, offset: usize) -> Option<(Vec<String>, Arc<Node>)> {
    let mut documents = view.source.parsed.documents.iter().rev();
    let hit = documents.find_map(|document| find(document, offset, &mut Vec::new()))?;
    Some((hit.path, hit.node))
}

/// The `$NAME`, `${NAME}` or `$[[ inputs.name ]]` at a place.
fn inserted(view: &View, offset: usize) -> Option<(Result<String, String>, Span)> {
    let (line_start, line) = view.source.line_at(offset);
    let column = offset - line_start;
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    let span = |start: usize, end: usize| Span {
        file: view.file,
        start: line_start + start,
        end: line_start + end,
    };
    for (at, _) in line.match_indices('$') {
        if at > column {
            break;
        }
        let rest = &line[at + 1..];
        if let Some(inner) = rest.strip_prefix("[[") {
            let Some(length) = inner.find("]]") else {
                continue;
            };
            let end = at + 3 + length + 2;
            let name = inner[..length].split('|').next().unwrap_or("").trim();
            if let (true, Some(name)) = (column <= end, name.strip_prefix("inputs.")) {
                return Some((Err(name.to_owned()), span(at, end)));
            }
            continue;
        }
        let braces = usize::from(rest.starts_with('{'));
        let name: String = rest[braces..].chars().take_while(|&c| is_name(c)).collect();
        let end = at + 1 + braces * 2 + name.len();
        let escaped = line[..at].ends_with(['$', '\\']);
        if !name.is_empty() && !escaped && column <= end {
            return Some((Ok(name), span(at, end.min(line.len()))));
        }
    }
    None
}

fn target(view: &View, offset: usize) -> Option<(Target, Span)> {
    let documents = &view.source.parsed.documents;
    let hit = documents
        .iter()
        .rev()
        .find_map(|document| find(document, offset, &mut Vec::new()));
    if hit.as_ref().is_none_or(|hit| !hit.on_key) {
        if let Some((name, span)) = inserted(view, offset) {
            let job = hit.and_then(|hit| hit.path.first().cloned());
            let target = match name {
                Ok(name) => Target::Variable { name, job },
                Err(input) => Target::OwnInput(input),
            };
            return Some((target, span));
        }
    }
    let hit = hit?;
    let (name, above) = hit.path.split_last()?;
    let place = scope(above);
    let target = if hit.on_key {
        on_key(&place, name, above)
    } else {
        on_value(&place, name, &hit.node, above.is_empty())?
    };
    Some((target, hit.span))
}

fn on_key(place: &str, name: &str, above: &[String]) -> Target {
    let name = name.to_owned();
    if above.is_empty() && !GLOBAL_KEYS.contains(&name.as_str()) {
        return Target::Job(name);
    }
    if place == "spec.inputs" {
        return Target::OwnInput(name);
    }
    match (place, name.as_str()) {
        ("include.inputs", _) => return Target::Input(name),
        ("include", "inputs") => return Target::Inputs,
        ("include", "local" | "project" | "component" | "file" | "remote" | "template") => {
            return Target::Include;
        }
        ("", "include") => return Target::Includes,
        _ => {}
    }
    if place == "variables" || place.ends_with(".variables") {
        let job = above.first().filter(|_| above.len() > 1).cloned();
        return Target::Variable { name, job };
    }
    let scope = place.to_owned();
    Target::Keyword { scope, name }
}

fn on_value(place: &str, name: &str, node: &Node, is_top: bool) -> Option<Target> {
    if let Some(path) = node.reference() {
        return Some(Target::Reference(
            path.into_iter().map(str::to_owned).collect(),
        ));
    }
    let text = node.text()?.to_owned();
    match (place, name) {
        ("job", "extends" | "needs" | "dependencies")
        | ("job.rules", "needs")
        | ("job.needs", "job")
        | ("job.environment", "on_stop") => Some(Target::Job(text)),
        ("job", "stage") => Some(Target::Stage(text)),
        (_, "stages") if is_top => Some(Target::Stage(text)),
        ("" | "spec" | "job.trigger", "include")
        | ("include", "local" | "file" | "project" | "component" | "remote" | "template" | "ref") => {
            Some(Target::Include)
        }
        ("include.inputs", _) => Some(Target::Input(name.to_owned())),
        _ if values(place, name).iter().any(|(value, _)| *value == text) => Some(Target::Choice {
            scope: place.to_owned(),
            name: name.to_owned(),
            value: text,
        }),
        _ => None,
    }
}

/// An explanation in Markdown for what is at `offset`, and the part of the file it is about.
pub fn hover(workspace: &mut Workspace, view: &View, offset: usize) -> Option<(String, Span)> {
    let (target, span) = target(view, offset)?;
    let explain = workspace.settings.keywords;
    let text = match target {
        Target::Keyword { scope, name } => explain.then(|| explained(&scope, &name))??,
        Target::Includes => {
            let own = explain.then(|| explained("", "include")).flatten();
            let includes = view.includes().into_iter().take(MAX_SHOWN);
            let lines: Vec<_> = includes.filter_map(|one| include_line(&one)).collect();
            let list = (!lines.is_empty()).then(|| lines.join("\n"));
            let parts: Vec<_> = list.into_iter().chain(own).collect();
            (!parts.is_empty()).then(|| parts.join("\n\n"))?
        }
        Target::Inputs => {
            let own = explain.then(|| explained("include", "inputs")).flatten();
            let list = match included(workspace, view, offset) {
                Ok(found) => {
                    let inputs = found.iter();
                    let inputs = inputs.flat_map(|one| workspace.inputs(one.file, &one.site).list);
                    let mut inputs: Vec<_> = inputs.collect();
                    inputs.sort_by_key(|input| !input.is_required());
                    let lines: Vec<_> = inputs.iter().map(input_line).collect();
                    (!lines.is_empty()).then(|| lines.join("\n"))
                }
                Err(Gap::Unclear) => None,
                Err(reason) => Some(gap(&reason)),
            };
            let parts: Vec<_> = list.into_iter().chain(own).collect();
            (!parts.is_empty()).then(|| parts.join("\n\n"))?
        }
        Target::Choice { scope, name, value } => {
            let choice = values(&scope, &name)
                .iter()
                .find(|(known, _)| *known == value);
            let about = choice.filter(|_| explain)?.1;
            (!about.is_empty()).then(|| format!("{}: {about}", code(&value)))?
        }
        Target::Job(name) => job(workspace, view, &name)?,
        Target::Stage(name) => stage(view, &name)?,
        Target::Variable { name, job } => variable(workspace, view, &name, job.as_deref()),
        Target::OwnInput(name) => {
            let inputs = workspace.inputs(view.file, &view.site);
            input(inputs.get(&name)?)
        }
        Target::Input(name) => match included(workspace, view, offset) {
            Ok(found) => {
                let inputs = found
                    .iter()
                    .map(|file| workspace.inputs(file.file, &file.site));
                let inputs: Vec<_> = inputs.collect();
                input(inputs.iter().find_map(|inputs| inputs.get(&name))?)
            }
            Err(Gap::Unclear) => return None,
            Err(reason) => gap(&reason),
        },
        Target::Include => include(workspace, view, offset)?,
        Target::Reference(path) => {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let node = view.pipeline.reference(&path)?;
            let node = view.pipeline.without_references(&node);
            let origin = view.origin(workspace, node.span).label;
            format!(
                "{} stands for\n\n{}\n\nfrom {}",
                code(&path.join(" › ")),
                block(&as_yaml(workspace, view, &node)),
                code(&origin)
            )
        }
    };
    Some((text, span))
}

/// Includes and components named in one explanation.
const MAX_SHOWN: usize = 20;

fn explained(scope: &str, name: &str) -> Option<String> {
    let keyword = keyword(scope, name)?;
    Some(format!(
        "**{}**\n\n{}\n\n[GitLab documentation]({})",
        plain(name),
        keyword.about,
        keyword.link()
    ))
}

/// An include in one line of a list: what it is and where it comes from.
fn include_line(include: &Include) -> Option<String> {
    Some(match &include.ask {
        Ask::Component(address) => match Component::parse(address) {
            Some(parsed) => format!(
                "- Component {} at {}, from {}",
                code(parsed.name),
                code(parsed.version),
                code(parsed.project)
            ),
            None => format!("- Component {}", code(address)),
        },
        Ask::Project {
            project,
            file: Some(file),
            reference,
        } => {
            let version = reference.as_deref().map(code);
            let version = version.unwrap_or_else(|| "the default branch".to_owned());
            format!("- {} at {version}, from {}", code(file), code(project))
        }
        Ask::Local(path) => format!("- {} of this repository", code(path)),
        Ask::Remote(address) => format!("- {} from the web", code(&redacted(address))),
        Ask::Template(name) => format!("- Template {} of GitLab", code(name)),
        Ask::Project { file: None, .. } | Ask::Unclear => return None,
    })
}

fn job(workspace: &Workspace, view: &View, name: &str) -> Option<String> {
    let found = view.pipeline.job(name)?;
    let definition = view.pipeline.definitions(name).last();
    let source = definition.map(|definition| workspace.files.get(definition.key_span.file));
    let comment = source.zip(definition);
    let comment =
        comment.and_then(|(source, definition)| source.comment_above(definition.key_span.start));
    let mut text = format!("**{}**", plain(name));
    if let Some(comment) = comment {
        text = format!("{text}\n\n{}", plain(&comment));
    }
    if !found.bases.is_empty() {
        let bases: Vec<_> = found.bases.iter().map(|base| code(base)).collect();
        text = format!("{text}\n\nBuilt on {}", bases.join(", "));
    }
    let node = view.pipeline.without_references(&found.node);
    text = format!(
        "{text}\n\n{}",
        block(&with_origins(workspace, view, name, &node))
    );
    let defaults = defaults(view, &node);
    if !defaults.is_empty() && !name.starts_with('.') {
        text = format!(
            "{text}\n\nAlso gets {} from `default`.",
            defaults.join(", ")
        );
    }
    let open: Vec<_> = (found.problems.iter())
        .filter_map(|problem| match problem {
            crate::pipeline::ExtendsProblem::Unknown { name, .. } => Some(code(name)),
            _ => None,
        })
        .collect();
    if !open.is_empty() {
        text = format!(
            "{text}\n\nIncomplete: {} is not known here.",
            open.join(", ")
        );
    }
    Some(text)
}

/// What a job takes over from `default` because it says nothing about it itself.
fn defaults(view: &View, job: &Node) -> Vec<String> {
    let entries = view.pipeline.get("default").and_then(|node| node.map());
    let inherit = job
        .get("inherit")
        .and_then(|inherit| inherit.get("default"));
    let takes = |key: &str| match inherit {
        Some(node) if node.text() == Some("false") => false,
        Some(node) if node.seq().is_some() => {
            node.items().iter().any(|item| item.text() == Some(key))
        }
        _ => true,
    };
    let entries = entries.into_iter().flatten();
    entries
        .filter(|entry| job.get(&entry.key).is_none() && takes(&entry.key))
        .map(|entry| code(&entry.key))
        .collect()
}

fn stage(view: &View, name: &str) -> Option<String> {
    let stages = view.pipeline.stages();
    let place = stages.iter().position(|stage| stage == name)?;
    let shown: Vec<_> = stages[1..stages.len() - 1]
        .iter()
        .map(|stage| {
            if stage == name {
                format!("**{}**", plain(stage))
            } else {
                plain(stage)
            }
        })
        .collect();
    let when = match place {
        0 => "Runs before all other stages.".to_owned(),
        _ if place == stages.len() - 1 => "Runs after all other stages.".to_owned(),
        _ => shown.join(" → "),
    };
    let jobs = view
        .pipeline
        .jobs()
        .filter(|(job, _)| !job.starts_with('.'));
    let jobs = jobs.filter(|(job, _)| {
        let job = view.pipeline.job(job);
        let stage = job.as_ref().and_then(|job| job.node.get("stage")?.text());
        stage.unwrap_or("test") == name
    });
    let jobs: Vec<_> = jobs.map(|(job, _)| code(job)).take(20).collect();
    let jobs = if jobs.is_empty() {
        "No jobs yet.".to_owned()
    } else {
        format!("Jobs: {}", jobs.join(", "))
    };
    Some(format!("{when}\n\n{jobs}"))
}

fn variable(workspace: &mut Workspace, view: &View, name: &str, job: Option<&str>) -> String {
    let found: Vec<Variable> = workspace.variables(view, job);
    let found: Vec<_> = found
        .iter()
        .filter(|variable| variable.name == name)
        .collect();
    let about = predefined::predefined(name);
    let in_gitlab = workspace.variables_of_server(&view.site);
    let in_gitlab: Vec<_> = in_gitlab.iter().filter(|one| one.name == name).collect();
    let mut text = format!("**{}**", plain(name));
    if let Some(about) = about {
        let value = workspace.value_of(name, &view.site);
        text = format!("{text}\n\n{}", set_by_gitlab(&about, value.as_deref()));
    }
    for one in &in_gitlab {
        text = format!("{text}\n\n{}", set_in_gitlab(one));
    }
    if found.is_empty() && about.is_none() && in_gitlab.is_empty() {
        text += "\n\nNo file that was read sets this variable, and GitLab does not set it itself. It may be set for the project or group in GitLab, by whoever starts the pipeline, or in the script.";
    }
    for (nth, variable) in found.iter().enumerate() {
        let value = variable.value.as_deref().filter(|value| !value.is_empty());
        let value = value.map_or_else(String::new, |value| format!("{} ", code(&short(value))));
        let origin = variable.span.map(|span| view.origin(workspace, span).label);
        let origin = origin.map_or_else(String::new, |origin| format!(", {}", code(&origin)));
        let line = format!("{value}{}{origin}", variable.level.describe());
        text = format!("{text}\n\n{}. {line}", nth + 1);
        if !variable.about.is_empty() {
            text = format!("{text}: {}", plain(&variable.about));
        }
    }
    if !found.is_empty() {
        text += "\n\nThe first one counts. A variable set in GitLab for the project or group wins over all that are written in files.";
    }
    text
}

fn input(input: &Input) -> String {
    let need = if input.is_required() {
        "required"
    } else {
        "optional"
    };
    let mut text = format!(
        "**{}** · {}, {need}",
        plain(&input.name),
        plain(&input.kind)
    );
    if let Some(about) = &input.description {
        text = format!("{text}\n\n{}", plain(about));
    }
    if !input.options.is_empty() {
        let options: Vec<_> = input.options.iter().map(|option| code(option)).collect();
        text = format!("{text}\n\nOne of {}", options.join(", "));
    }
    if let Some(regex) = &input.regex {
        text = format!("{text}\n\nHas to match {}", code(regex));
    }
    if let Some(default) = input.default.as_ref().and_then(|default| default.text()) {
        let default = crate::view::shown(&input.name, default);
        text = format!("{text}\n\nWithout a value: {}", code(&short(&default)));
    }
    text
}

fn included(workspace: &mut Workspace, view: &View, offset: usize) -> Result<Vec<Located>, Gap> {
    let ask = view
        .include_at(offset)
        .map_or(Ask::Unclear, |include| include.ask);
    let site: Site = view.site.clone();
    workspace.locate(&ask, &site, &site)
}

fn include(workspace: &mut Workspace, view: &View, offset: usize) -> Option<String> {
    let found = match included(workspace, view, offset) {
        Ok(found) => found,
        Err(Gap::Unclear) => return None,
        Err(reason) => return Some(gap(&reason)),
    };
    let ask = view.include_at(offset).map(|include| include.ask);
    let component = match &ask {
        Some(Ask::Component(address)) => Component::parse(address).map(|parsed| parsed.name),
        _ => None,
    };
    let mut texts = Vec::new();
    for located in found.iter().take(5) {
        let repo = located.site.label().unwrap_or_default();
        let title = match component {
            Some(name) => format!("**{}** · component of {}", plain(name), code(&repo)),
            None => format!("**{}** in {}", plain(&located.path), code(&repo)),
        };
        let mut text = format!("{title}\n\nRead {}", standing(&located.standing));
        let about = about_file(workspace, located.file);
        if !about.is_empty() {
            text = format!("{text}\n\n{about}");
        }
        let source = workspace.files.get(located.file);
        let config = parts(&source.parsed).config;
        let jobs = config.iter().filter_map(|config| config.map()).flatten();
        let jobs: Vec<_> = jobs
            .filter(|entry| !GLOBAL_KEYS.contains(&entry.key.as_str()))
            .map(|entry| code(&entry.key))
            .take(30)
            .collect();
        if !jobs.is_empty() {
            text = format!("{text}\n\nBrings in {}", jobs.join(", "));
        }
        texts.push(text);
    }
    (!texts.is_empty()).then(|| texts.join("\n\n---\n\n"))
}

/// The places where what is at `offset` is defined, the one that counts most first.
pub fn definition(workspace: &mut Workspace, view: &View, offset: usize) -> Vec<Span> {
    let Some((target, own)) = target(view, offset) else {
        return Vec::new();
    };
    let mut places = match target {
        Target::Job(name) => {
            let places = view.pipeline.definitions(&name).iter().rev();
            places.map(|definition| definition.key_span).collect()
        }
        Target::Stage(name) => {
            let stages = view
                .pipeline
                .get("stages")
                .map(Node::items)
                .unwrap_or_default();
            let stages = stages.iter().filter(|stage| stage.text() == Some(&name));
            stages.map(|stage| stage.span).collect()
        }
        Target::Variable { name, job } => {
            let found = workspace.variables(view, job.as_deref()).into_iter();
            found
                .filter(|variable| variable.name == name)
                .filter_map(|variable| variable.span)
                .collect()
        }
        Target::OwnInput(name) => {
            let inputs = workspace.inputs(view.file, &view.site);
            inputs
                .get(&name)
                .map(|input| input.key_span)
                .into_iter()
                .collect()
        }
        Target::Input(name) => {
            let files = included(workspace, view, offset)
                .unwrap_or_default()
                .into_iter();
            files
                .filter_map(|file| {
                    Some(workspace.inputs(file.file, &file.site).get(&name)?.key_span)
                })
                .collect()
        }
        Target::Include | Target::Inputs => {
            let files = included(workspace, view, offset)
                .unwrap_or_default()
                .into_iter();
            files
                .map(|located| Span {
                    file: located.file,
                    start: 0,
                    end: 0,
                })
                .collect()
        }
        Target::Reference(path) => {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            let node = view.pipeline.reference(&path);
            node.map(|node| node.span).into_iter().collect()
        }
        Target::Keyword { .. } | Target::Choice { .. } | Target::Includes => Vec::new(),
    };
    // A place that leads to itself is of no use, unless it is all there is.
    if places.len() > 1 {
        places.retain(|place| *place != own);
    }
    places.dedup();
    places
}
