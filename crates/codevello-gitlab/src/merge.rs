//! Puts configuration together the way GitLab does. Every value keeps the place it was
//! written at, so that a result can say where each part of it comes from.

use crate::yaml::{Entry, Map, Node, Scalar, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// Mappings below this size are searched, larger ones get an index.
const INDEX_FROM: usize = 16;

/// Limits the work on mappings that share parts through aliases: written in a few lines, they
/// could otherwise unfold into millions of entries.
#[derive(Debug)]
pub struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(3_000_000)
    }
}

impl Budget {
    pub fn spend(&mut self, amount: usize) -> bool {
        self.0 = self.0.saturating_sub(amount);
        self.0 > 0
    }
}

/// `over` laid on `under`: mappings are merged at any depth, everything else is replaced.
pub fn deep(under: &Arc<Node>, over: &Arc<Node>, budget: &mut Budget) -> Arc<Node> {
    let (Some(lower), Some(upper)) = (under.map(), over.map()) else {
        return Arc::clone(over);
    };
    if lower.0.is_empty() || !budget.spend(lower.0.len() + upper.0.len()) {
        return Arc::clone(over);
    }
    if upper.0.is_empty() {
        return Arc::clone(under);
    }
    let mut entries = lower.0.clone();
    let index: Option<HashMap<&str, usize>> = (entries.len() >= INDEX_FROM).then(|| {
        let keys = lower.iter().enumerate();
        keys.map(|(place, entry)| (entry.key.as_str(), place))
            .collect()
    });
    for entry in upper {
        let place = match &index {
            Some(index) => index.get(entry.key.as_str()).copied(),
            None => lower.iter().position(|known| known.key == entry.key),
        };
        match place {
            Some(place) => {
                let value = deep(&entries[place].value, &entry.value, budget);
                entries[place] = Entry {
                    value,
                    ..entry.clone()
                };
            }
            None => entries.push(entry.clone()),
        }
    }
    Arc::new(Node {
        value: Value::Map(Map(entries)),
        span: over.span,
        tag: None,
    })
}

/// Fills in `$[[ inputs.name ]]`. What has no value is left as it is written.
pub(crate) fn fill(
    node: &Arc<Node>,
    inputs: &HashMap<String, Arc<Node>>,
    budget: &mut Budget,
) -> Arc<Node> {
    if !budget.spend(1) {
        return Arc::clone(node);
    }
    let value = match &node.value {
        Value::Null => return Arc::clone(node),
        Value::Scalar(scalar) => {
            if !scalar.text.contains("$[[") {
                return Arc::clone(node);
            }
            if let Some(input) = whole(&scalar.text).and_then(|name| inputs.get(name)) {
                // The place that uses the input is the one to show, not where its value stands.
                let span = node.span;
                return Arc::new(Node {
                    span,
                    ..Node::clone(input)
                });
            }
            Value::Scalar(Scalar {
                text: filled(&scalar.text, inputs),
                style: scalar.style,
            })
        }
        Value::Seq(items) => {
            let mut all = Vec::with_capacity(items.len());
            for item in items {
                let filled = fill(item, inputs, budget);
                // A list given for one item becomes several items.
                match (&filled.value, item.text()) {
                    (Value::Seq(more), Some(_)) => all.extend(more.iter().cloned()),
                    _ => all.push(filled),
                }
            }
            Value::Seq(all)
        }
        Value::Map(map) => Value::Map(Map(map
            .iter()
            .map(|entry| Entry {
                key: filled(&entry.key, inputs),
                key_span: entry.key_span,
                value: fill(&entry.value, inputs, budget),
            })
            .collect())),
    };
    Arc::new(Node {
        value,
        span: node.span,
        tag: node.tag.clone(),
    })
}

/// The name in a text that is one `$[[ inputs.name ]]` and nothing else.
fn whole(text: &str) -> Option<&str> {
    let inner = text.trim().strip_prefix("$[[")?.strip_suffix("]]")?;
    (!inner.contains("]]")).then(|| input_name(inner)).flatten()
}

fn input_name(inner: &str) -> Option<&str> {
    let first = inner.split('|').next().unwrap_or(inner).trim();
    first.strip_prefix("inputs.")
}

fn filled(text: &str, inputs: &HashMap<String, Arc<Node>>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("$[[") {
        let Some(length) = rest[start..].find("]]") else {
            break;
        };
        let block = &rest[start..start + length + 2];
        out.push_str(&rest[..start]);
        let inner = &block[3..block.len() - 2];
        match input_name(inner).and_then(|name| inputs.get(name)) {
            Some(value) => out.push_str(&changed(&in_text(value), inner)),
            None => out.push_str(block),
        }
        rest = &rest[start + length + 2..];
    }
    out + rest
}

/// Applies `truncate(from, length)`; the other functions change nothing that matters here.
fn changed(value: &str, inner: &str) -> String {
    let mut value = value.to_owned();
    for step in inner.split('|').skip(1) {
        let numbers = step
            .trim()
            .strip_prefix("truncate(")
            .and_then(|rest| rest.strip_suffix(')'));
        let numbers = numbers.and_then(|numbers| {
            let (from, length) = numbers.split_once(',')?;
            Some((from.trim().parse().ok()?, length.trim().parse().ok()?))
        });
        if let Some((from, length)) = numbers {
            value = value.chars().skip(from).take(length).collect();
        }
    }
    value
}

/// A value inside a longer text. Lists come out roughly the way GitLab writes them.
fn in_text(node: &Node) -> String {
    match &node.value {
        Value::Null => String::new(),
        Value::Scalar(scalar) => scalar.text.clone(),
        Value::Seq(items) => {
            let items: Vec<_> = items
                .iter()
                .map(|item| format!("{:?}", in_text(item)))
                .collect();
            format!("[{}]", items.join(", "))
        }
        Value::Map(_) => "{…}".to_owned(),
    }
}

/// Whether a text still contains something only the use of the file decides.
pub fn is_open(text: &str) -> bool {
    text.contains("$[[")
}
