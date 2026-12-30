//! Writes answers: Markdown for people, and YAML that says where its parts come from.

use crate::include::{Gap, Standing, Workspace};
use crate::origin::ServerVariable;
use crate::predefined::{Predefined, DOCS};
use crate::view::{redacted, shown, View};
use crate::yaml::{Map, Node, Span, Style, Value};

const MAX_LINES: usize = 60;
const MAX_WIDTH: usize = 100;

/// Whether `c` draws nothing or changes the order of what is drawn, so that a person reads
/// something else than the model.
pub fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{ad}' | '\u{34f}'
        | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180e}'
        | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
        | '\u{e0000}'..='\u{e0fff}')
}

/// Text from a file as plain text in Markdown. It may come from another repository, and must not
/// bring links or pictures with it.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in redacted(text).chars() {
        if "\\`*_{}[]()<>#+-!|~&".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.replace('\n', "  \n")
}

/// Text from a file as code in a line of Markdown.
pub fn code(text: &str) -> String {
    let text = text.replace(['\n', '\r'], " ");
    if text.contains('`') {
        return format!("`` {} ``", text.replace("``", "` `"));
    }
    format!("`{text}`")
}

/// A block of YAML in Markdown, closed by nothing that can be in it.
pub fn block(yaml: &str) -> String {
    let mut fence = "```".to_owned();
    while yaml.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}yaml\n{}\n{fence}", yaml.trim_end())
}

/// Shortens a text to one line of a sensible length.
pub fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    let more = line.len() < text.trim_end().len();
    let mut out: String = line.chars().take(MAX_WIDTH).collect();
    if more || out.len() < line.len() {
        out.push('…');
    }
    out
}

struct Writer<'a> {
    workspace: &'a Workspace,
    view: &'a View,
    lines: Vec<(String, Option<Span>)>,
}

/// `node` under `name` as YAML, each key with the place it comes from.
pub fn with_origins(workspace: &Workspace, view: &View, name: &str, node: &Node) -> String {
    let mut writer = Writer {
        workspace,
        view,
        lines: vec![(format!("{}:", key_text(name)), None)],
    };
    writer.node(node, 1, name);
    writer.finish()
}

/// `node` as YAML without anything beside it.
pub fn as_yaml(workspace: &Workspace, view: &View, node: &Node) -> String {
    let mut writer = Writer {
        workspace,
        view,
        lines: Vec::new(),
    };
    writer.node(node, 0, "");
    for line in &mut writer.lines {
        line.1 = None;
    }
    writer.finish()
}

impl Writer<'_> {
    fn finish(mut self) -> String {
        let left_out = self.lines.len().saturating_sub(MAX_LINES);
        self.lines.truncate(MAX_LINES);
        let width = self.lines.iter().filter(|(_, span)| span.is_some());
        let width = width
            .map(|(text, _)| text.chars().count())
            .filter(|&width| width <= 48)
            .max();
        let width = width.unwrap_or(0);
        let mut out = String::new();
        for (text, span) in &self.lines {
            out.push_str(text);
            if let Some(span) = span {
                let gap = width.saturating_sub(text.chars().count()) + 2;
                out.push_str(&" ".repeat(gap));
                out.push_str("# ");
                out.push_str(&self.view.origin(self.workspace, *span).label);
            }
            out.push('\n');
        }
        if left_out > 0 {
            out.push_str("# …\n");
        }
        out
    }

    fn push(&mut self, depth: usize, text: &str, span: Option<Span>) {
        let line = format!("{}{text}", "  ".repeat(depth));
        self.lines.push((line, span));
    }

    fn node(&mut self, node: &Node, depth: usize, name: &str) {
        // Enough for one look; a list of thousands is not written only to be cut off.
        if self.lines.len() > MAX_LINES * 2 {
            return;
        }
        match &node.value {
            Value::Map(map) => self.map(map, depth, name),
            Value::Seq(items) => {
                for item in items {
                    self.item(item, depth, name);
                }
            }
            _ => {
                let text = inline(node, name);
                self.push(depth, &text, None);
            }
        }
    }

    fn map(&mut self, map: &Map, depth: usize, name: &str) {
        for entry in map {
            // A credential is known by the name it is assigned to.
            let about = if name == "value" || entry.key == "value" {
                name
            } else {
                &entry.key
            };
            let key = key_text(&entry.key);
            let span = Some(entry.key_span);
            if self.lines.len() > MAX_LINES * 2 {
                return;
            }
            match nested(&entry.value) {
                Some(value) => {
                    self.push(depth, &format!("{key}:"), span);
                    self.node(value, depth + 1, about);
                }
                None => self.push(
                    depth,
                    &format!("{key}: {}", inline(&entry.value, about)),
                    span,
                ),
            }
        }
    }

    fn item(&mut self, item: &Node, depth: usize, name: &str) {
        let first = self.lines.len();
        if nested(item).is_some() {
            self.node(item, depth + 1, name);
            for line in &mut self.lines[first..] {
                // What comes from where is said once for the whole list.
                line.1 = None;
            }
            if let Some((line, _)) = self.lines.get_mut(first) {
                line.replace_range(depth * 2..depth * 2 + 2, "- ");
            }
        } else {
            self.push(depth, &format!("- {}", inline(item, name)), None);
        }
    }
}

/// The node itself if it needs lines of its own.
fn nested(node: &Node) -> Option<&Node> {
    match &node.value {
        _ if node.tag.is_some() => None,
        Value::Map(map) if !map.0.is_empty() => Some(node),
        Value::Seq(items) if !items.is_empty() => Some(node),
        _ => None,
    }
}

fn inline(node: &Node, name: &str) -> String {
    let text = match &node.value {
        Value::Null => String::new(),
        Value::Scalar(scalar) => {
            let text = short(&shown(name, &scalar.text));
            match scalar.style {
                Style::Quoted => format!("{text:?}"),
                _ => text,
            }
        }
        Value::Map(_) => "{}".to_owned(),
        Value::Seq(items) => {
            let items: Vec<_> = items.iter().map(|item| inline(item, name)).collect();
            format!("[{}]", items.join(", "))
        }
    };
    match &node.tag {
        Some(tag) => format!("{tag} {text}"),
        None => text,
    }
}

fn key_text(key: &str) -> String {
    let special = key.contains(": ")
        || key.contains(" #")
        || key.starts_with(['[', '{', '*', '&', '!', '"', '\'']);
    if special {
        format!("{key:?}")
    } else {
        key.to_owned()
    }
}

/// What a variable of GitLab means, when it is set, and what it is here if that is known.
pub fn set_by_gitlab(one: &Predefined, value: Option<&str>) -> String {
    let mut text = one.about.to_owned();
    if let Some(value) = value {
        text = format!("{text}\n\nHere: {}", code(value));
    } else if !one.example.is_empty() {
        text = format!("{text}\n\nExample: {}", code(one.example));
    }
    if let Some(only) = one.only() {
        text = format!("{text}\n\nOnly set {only}.");
    }
    format!(
        "{text}\n\n{}\n\nSet by GitLab. [GitLab documentation]({DOCS})",
        one.phase.describe()
    )
}

/// What is known of a variable somebody set in GitLab.
pub fn set_in_gitlab(one: &ServerVariable) -> String {
    let place = match &one.group {
        Some(group) => format!("Set in GitLab for the group {}.", plain(group)),
        None => "Set in GitLab for this project.".to_owned(),
    };
    let mut text = format!("{}\n\n{place}", plain(&one.about));
    if one.protected {
        text += " Only pipelines for protected branches and tags get it.";
    }
    if one.scope != "*" {
        text = format!(
            "{text} Only jobs for the environment {} get it.",
            code(&one.scope)
        );
    }
    (text + " Its value is not read.").trim().to_owned()
}

/// Where an included file was read, for a person.
pub fn standing(standing: &Standing) -> String {
    match standing {
        Standing::Beside => "from this repository".to_owned(),
        Standing::CheckedOut { branch } => format!(
            "as it is in your folder, where {} is checked out",
            code(branch)
        ),
        Standing::Fetched { name, .. } => format!("at {}, as last fetched", code(name)),
        Standing::Served { name } => format!("at {}, from the GitLab server", code(name)),
        Standing::Loading { wanted } => format!(
            "from your folder for now: {} is being read from the GitLab server",
            code(wanted)
        ),
        Standing::Other { wanted, why } => {
            format!(
                "not certain: {} was asked for, but {}",
                code(wanted),
                escape_keeping_code(why)
            )
        }
    }
}

/// Texts of this program may contain code; names inside of them come from files.
fn escape_keeping_code(text: &str) -> String {
    text.replace(['<', '[', '!'], " ")
}

/// Why an `include` led nowhere, and what can be done about it.
pub fn gap(gap: &Gap) -> String {
    match gap {
        Gap::Remote(_) => {
            "This file is on the web, and Codevello downloads nothing. Jobs and variables from it are not known here.".to_owned()
        }
        Gap::Template(_) => {
            "This template is part of GitLab. Jobs and variables from it are not known here.".to_owned()
        }
        Gap::NoProject {
            project,
            server,
            resolved,
            cut_short,
        } => {
            let mut text = String::new();
            for (name, value) in resolved {
                text = format!(
"{text}{} is {} here. ", code(&format!("${name}")), code(value));
            }
            text = format!(
"{text}No local copy of {} was found in the folders of this window, in those of `codevello.gitlab.roots` or next to this repository, so its jobs and variables are not known here.",
                code(project)
            );
            if *cut_short {
                text += " There were too many folders to look through all of them.";
            }
            if !server.is_empty() {
                text = format!(
"{text} {}", escape_keeping_code(server));
            }
            text + " If you have a copy, add the folder it is in to `codevello.gitlab.roots`; a copy without a remote is assigned in `codevello.gitlab.projects`."
        }
        Gap::Loading => "This is being looked up.".to_owned(),
        Gap::NotSent { project, why } => format!(
            "This part of {} is not known here. {}",
            code(project),
            escape_keeping_code(why)
        ),
        Gap::NotOnServer { project, path } => format!(
            "{} has no file {} in the version that is included, says the GitLab server.",
            code(project),
            code(path)
        ),
        Gap::NoFile { path, own: true, .. } => format!("This repository has no file {}.", code(path)),
        Gap::NoFile { path, repo, certain: true, .. } => {
            format!(
                "{} has no file {} in the state that is included, as far as your local copy knows.",
                code(repo),
                code(path)
            )
        }
        Gap::NoFile { path, repo, .. } => format!(
            "{} was not found in your local copy of {}, which is not in the state that is included. A `git fetch` there may help.",
            code(path),
            code(repo)
        ),
        Gap::Variable(name) => format!(
            "Which file this is depends on {}, whose value only GitLab knows. You can enter it in `codevello.gitlab.variables`.",
            code(&format!("${name}"))
        ),
        Gap::Outside(path) => format!(
            "{} leads out of the repository, which GitLab does not allow.",
            code(path)
        ),
        Gap::Unclear => "This include does not name a file yet.".to_owned(),
        Gap::Circle(path) => format!(
            "{} includes itself, directly or through other files.",
            code(path)
        ),
        Gap::TooMany => "There are more included files than GitLab accepts.".to_owned(),
    }
}
