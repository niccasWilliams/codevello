//! What can be set at a place that is already written, for a click instead of a key: another
//! version, one of the allowed values, and the inputs that are still missing.

use crate::complete::{complete, version_key, Item, Kind};
use crate::include::{Ask, Component, Include, Standing, Workspace};
use crate::look::value_at;
use crate::pipeline::Input;
use crate::view::View;
use crate::yaml::{Node, Span};

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Inserts fields to fill in, in the form of a snippet.
    Fill { at: usize, snippet: String },
    /// Shows what else could stand at a place.
    Choose { at: usize },
}

/// A line of text above an include, which can be clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lens {
    pub span: Span,
    pub title: String,
    pub act: Act,
}

/// The values that can replace the one at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    /// The key the value belongs to.
    pub name: String,
    pub span: Span,
    pub items: Vec<Item>,
}

/// Text as it is, where a snippet is expected.
pub fn literal(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('$', "\\$")
        .replace('}', "\\}")
}

/// A field for each of these inputs, each on a line that starts with `indent`. Where the values
/// are fixed the field is a list of them.
pub fn fields(inputs: &[&Input], indent: &str) -> String {
    let field = |(nth, input): (usize, &&Input)| {
        let choices: Vec<String> = match input.kind.as_str() {
            "boolean" => vec!["true".to_owned(), "false".to_owned()],
            _ => input.options.clone(),
        };
        let choices: Vec<_> = (choices.iter())
            .map(|one| literal(one).replace(',', "\\,").replace('|', "\\|"))
            .collect();
        let place = if choices.is_empty() {
            format!("${}", nth + 1)
        } else {
            format!("${{{}|{}|}}", nth + 1, choices.join(","))
        };
        let value = if input.kind == "array" {
            format!("[{place}]")
        } else {
            place
        };
        format!("{indent}{}: {value}", literal(&input.name))
    };
    let lines: Vec<_> = inputs.iter().enumerate().map(field).collect();
    lines.join("\n")
}

/// The inputs an include needs and does not set. Nothing while it is not certain which file
/// GitLab takes.
fn missing(workspace: &mut Workspace, view: &View, include: &Include) -> Vec<Input> {
    let site = view.site.clone();
    let found = workspace.locate(&include.ask, &site, &site);
    let given = include.entry.get("inputs").and_then(|node| node.map());
    let mut missing = Vec::new();
    for located in found.unwrap_or_default() {
        if matches!(
            located.standing,
            Standing::Other { .. } | Standing::Loading { .. }
        ) {
            continue;
        }
        let inputs = workspace.inputs(located.file, &located.site).list;
        missing.extend(inputs.into_iter().filter(|input| {
            input.is_required() && given.is_none_or(|given| given.get(&input.name).is_none())
        }));
    }
    missing
}

/// Where the missing inputs belong, and what to insert there.
fn fill(view: &View, include: &Include, missing: &[Input]) -> Option<Act> {
    let source = &view.source;
    let map = include.entry.map()?;
    let column = |offset: usize| offset - source.line_at(offset).0;
    let last = map.iter().last()?;
    let first = map.iter().next()?;
    // In brackets, on one line, there is no line to add.
    let entry_start = source.position(include.entry.span.start).line;
    let is_flow = source.slice(include.entry.span).starts_with('{');
    if is_flow || source.position(first.key_span.start).line < entry_start {
        return None;
    }
    let own = column(first.key_span.start);
    let (after, indent, head) = if let Some(entry) = map.iter().find(|entry| entry.key == "inputs")
    {
        let given = entry.value.map().and_then(|given| given.iter().last());
        match given {
            Some(_) if source.slice(entry.value.span).starts_with('{') => return None,
            Some(given) => {
                let end = given.value.span.end.max(given.key_span.end);
                (end, column(given.key_span.start), String::new())
            }
            None => (entry.key_span.end, own + 2, String::new()),
        }
    } else {
        let end = last.value.span.end.max(last.key_span.end);
        (end, own + 2, format!("{}inputs:\n", " ".repeat(own)))
    };
    // Behind the last line that says something: a value may end with the line break after it.
    let written = source.text[..after.min(source.text.len())].trim_end().len();
    let (start, line) = source.line_at(written);
    let end = start + line.len();
    let base = line.len() - line.trim_start_matches(' ').len();
    let inputs: Vec<_> = missing.iter().collect();
    let text = format!("{head}{}", fields(&inputs, &" ".repeat(indent)));
    // An editor indents what it inserts like the line it is inserted in.
    let lines: Option<Vec<_>> = text
        .lines()
        .map(|line| line.strip_prefix(&" ".repeat(base)))
        .collect();
    let snippet = format!("\n{}", lines?.join("\n"));
    Some(Act::Fill { at: end, snippet })
}

/// The version an include names, and where it starts.
pub fn version_of(view: &View, include: &Include) -> Option<(String, String, Span)> {
    match &include.ask {
        Ask::Component(address) => {
            let node = include.entry.get("component")?;
            let span = inner(view, node);
            let at = view.source.slice(span).find('@')? + 1;
            let version = Component::parse(address)?.version.to_owned();
            let path = address.split_once('@')?.0.to_owned();
            let start = span.start + at;
            Some((path, version, Span { start, ..span }))
        }
        Ask::Project { project, .. } => {
            let node = include.entry.get("ref")?;
            Some((project.clone(), node.text()?.to_owned(), inner(view, node)))
        }
        _ => None,
    }
}

/// The place of a value without its quotes.
fn inner(view: &View, node: &Node) -> Span {
    let text = view.source.slice(node.span);
    let is_quoted = text.len() >= 2 && text.starts_with(['"', '\'']);
    Span {
        file: node.span.file,
        start: node.span.start + usize::from(is_quoted),
        end: node.span.end - usize::from(is_quoted),
    }
}

/// The clickable lines of a file: one above an include that lacks something, and no other. That a
/// version is behind is said by the version hints, from what the whole repository takes.
pub fn lenses(workspace: &mut Workspace, view: &View) -> Vec<Lens> {
    let mut lenses = Vec::new();
    for include in view.includes() {
        // Has the server asked ahead, so that a click on another version finds them all.
        if version_of(view, &include).is_some() {
            workspace.versions(&include.ask, &view.site);
        }
        let missing = missing(workspace, view, &include);
        if let Some(act) = Some(&missing)
            .filter(|missing| !missing.is_empty())
            .and_then(|missing| fill(view, &include, missing))
        {
            let names: Vec<_> = missing.iter().map(|input| input.name.as_str()).collect();
            let title = match names.as_slice() {
                [name] => format!("1 required input missing: {name}"),
                names => format!(
                    "{} required inputs missing: {}",
                    names.len(),
                    names.join(", ")
                ),
            };
            lenses.push(Lens {
                span: include.entry.span,
                title,
                act,
            });
        }
    }
    lenses
}

/// Whether a tag is a version that is finished.
pub fn is_release(tag: &str) -> bool {
    let (numbers, is_finished, _) = version_key(tag);
    is_finished && !numbers.is_empty()
}

/// What else could stand where the value at `offset` is.
pub fn choices(workspace: &mut Workspace, view: &View, offset: usize) -> Option<Choices> {
    let (path, node) = value_at(view, offset)?;
    let text = node.text().filter(|text| !text.is_empty())?;
    let mut span = inner(view, &node);
    // A text over several lines is nothing to choose.
    if view.source.slice(span).contains('\n') {
        return None;
    }
    if path.last().is_some_and(|key| key == "component") {
        span.start += view.source.slice(span).find('@')? + 1;
    }
    let current = view.source.slice(span).to_owned();
    let mut items = complete(workspace, view, span.start);
    items.retain(|item| {
        item.kind != Kind::Variable && item.insert != current && item.insert != text
    });
    (!items.is_empty()).then(|| Choices {
        name: path.last().cloned().unwrap_or_default(),
        span,
        items,
    })
}

/// The inputs the include at a place still needs, as fields.
pub fn fill_at(workspace: &mut Workspace, view: &View, offset: usize) -> Option<(usize, Act)> {
    let include = view.include_at(offset)?;
    let end = include.entry.span.end.max(include.span.end);
    if offset > end {
        return None;
    }
    let missing = missing(workspace, view, &include);
    let act = (!missing.is_empty()).then(|| fill(view, &include, &missing))??;
    Some((missing.len(), act))
}

/// The one of `known` that was probably meant.
pub fn nearest<'a>(written: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let lower = written.to_lowercase();
    let far = |other: &str| distance(&lower, &other.to_lowercase());
    let known = known.into_iter().map(|one| (far(one), one));
    let limit = (written.chars().count() / 2).clamp(1, 4);
    let near = known.filter(|(far, one)| *far <= limit && *one != written);
    near.min_by_key(|(far, _)| *far).map(|(_, one)| one)
}

/// How many letters have to be added, removed or changed to get from one word to the other.
fn distance(one: &str, other: &str) -> usize {
    let other: Vec<char> = other.chars().take(80).collect();
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (nth, a) in one.chars().take(80).enumerate() {
        let mut above_left = row[0];
        row[0] = nth + 1;
        for (at, b) in other.iter().enumerate() {
            let changed = above_left + usize::from(a != *b);
            above_left = row[at + 1];
            row[at + 1] = changed.min(row[at] + 1).min(above_left + 1);
        }
    }
    row[other.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_word_is_one_that_could_have_been_meant() {
        let known = ["staging", "production", "review"];
        assert_eq!(nearest("stagin", known), Some("staging"));
        assert_eq!(nearest("Prod", known), None);
        assert_eq!(nearest("prodction", known), Some("production"));
        assert_eq!(nearest("staging", known), None);
        assert_eq!(nearest("nothing-like-it", known), None);
        assert_eq!(nearest("1.4.3", ["2.0.0", "1.4.2"]), Some("1.4.2"));
    }
}
