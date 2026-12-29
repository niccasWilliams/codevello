//! What a plan would change, read from the text `terraform plan` writes for people.
//!
//! The text is the same over many versions: a comment says what happens to a resource, and what
//! changes stands below it, four blanks deeper for every block. Values are skipped, and what a
//! value spreads over several lines is recognised by how far it is indented.

use super::{Action, Attribute, Counts, Found, InGroup, Plan};
use crate::module::GroupKind;
use crate::types::{azure_type, provider_of};
use regex::Regex;
use std::sync::LazyLock;

/// How a comment above a resource ends, and what it means.
const ENDINGS: [(&str, Action, Option<&str>); 12] = [
    (" will be created", Action::Create, None),
    (" will be updated in-place", Action::Update, None),
    (" will be destroyed", Action::Delete, None),
    (" must be replaced", Action::Replace, None),
    (
        " will be replaced, as requested",
        Action::Replace,
        Some("replace_by_request"),
    ),
    (
        " will be replaced due to changes in replace_triggered_by",
        Action::Replace,
        Some("replace_by_triggers"),
    ),
    (
        " is tainted, so must be replaced",
        Action::Replace,
        Some("replace_because_tainted"),
    ),
    (
        " is tainted, so it must be replaced",
        Action::Replace,
        Some("replace_because_tainted"),
    ),
    (" will be imported", Action::None, None),
    (
        " will no longer be managed by Terraform, but will not be destroyed",
        Action::Forget,
        None,
    ),
    (
        " will no longer be managed by OpenTofu, but will not be destroyed",
        Action::Forget,
        None,
    ),
    (
        " will be removed from the OpenTofu state but will not be destroyed",
        Action::Forget,
        None,
    ),
];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^\s*Plan: (?:\d+ to import, )?(\d+) to add, (\d+) to change, (\d+) to destroy(?:, \d+ to forget)?\.(?: Actions: ([1-9]))?",
    )
});
/// The whole beginning, because other programs of a job have no changes either.
static NO_CHANGES: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^\s*No changes\. (?:Your infrastructure |Infrastructure is |No objects need )")
});
/// Says that more is planned than what is listed.
static ONLY_PART: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^[\s│|]*(?:Warning: )?(?:Resource targeting is in effect|Planning failed\.|Note: This is a partial plan)",
    )
});
/// Above the changes of a plan.
static INTRODUCTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^\s*(?:Terraform|OpenTofu) (?:will perform|(planned)) the following actions\b")
});
static RESOURCE: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"^\s*(?:[-+~]|-/\+|\+/-)?\s*(resource|data) "([^"]+)" "[^"]+" \{"#));
static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    regex(r#"^(\s*(?:(?:-/\+|\+/-|[-+~])\s+)?)(?:"([^"]+)"|([A-Za-z_][\w-]*))\s*(=|\{)(.*)$"#)
});
static RESOURCE_GROUP: LazyLock<Regex> =
    LazyLock::new(|| regex(r#""/subscriptions/[^/"]+/(?i:resourceGroups)/([^/"]+)"#));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#""([^"\\]*)""#));
static OUTPUT: LazyLock<Regex> = LazyLock::new(|| regex(r"^  [-+~] ([A-Za-z_][\w-]*)\s*="));

/// A resource whose lines are being read.
struct Open {
    found: Found,
    /// How far its own line is indented, once that was seen.
    base: Option<usize>,
    blocks: Vec<String>,
    /// Lines further in than this belong to a value.
    value: Option<Value>,
}

struct Value {
    column: usize,
    /// The attribute it is the value of, if that changes.
    place: Option<usize>,
}

#[derive(Default)]
struct Reader {
    plans: Vec<Plan>,
    plan: Plan,
    open: Option<Open>,
    /// Numbers of the line `Plan: …`.
    summary: Option<[usize; 3]>,
    has_begun: bool,
    in_outputs: bool,
    /// The text says itself that the plan is not whole.
    is_part: bool,
}

/// The plans in a text, line by line. A log can hold several.
pub fn parse<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<Plan> {
    let mut reader = Reader::default();
    for line in lines {
        reader.line(line.trim_end());
    }
    reader.finish();
    reader.plans
}

/// What a comment above a resource says.
fn header(line: &str) -> Option<(&str, Action, Option<&'static str>)> {
    let text = line.trim_start().strip_prefix("# ")?;
    if let Some((from, to)) = text.split_once(" has moved to ") {
        return is_address(from).then_some((to, Action::None, None));
    }
    let known = ENDINGS
        .iter()
        .find_map(|(end, action, why)| Some((text.strip_suffix(end)?, *action, *why)))?;
    // `data.x.y will be read during apply` ends differently and changes nothing.
    is_address(known.0).then_some(known)
}

fn is_address(text: &str) -> bool {
    text.contains('.') && !text.starts_with('(')
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

impl Reader {
    fn line(&mut self, line: &str) {
        // Further in than the resource, it is a line of some value.
        let base = self.open.as_ref().and_then(|open| open.base);
        let above = header(line).filter(|_| base.is_none_or(|base| indent(line) < base));
        if self.open.is_none() {
            if let Some(found) = INTRODUCTION.captures(line) {
                if self.summary.is_some() {
                    self.finish();
                }
                // `planned the following actions, but then encountered a problem`.
                self.is_part |= found.get(1).is_some();
            }
            self.is_part |= ONLY_PART.is_match(line);
        }
        if let Some((address, action, why)) = above {
            self.close();
            if self.summary.is_some() {
                self.finish();
            }
            self.begin(line, address, action, why);
        } else if let Some(numbers) = SUMMARY.captures(line) {
            self.close();
            if self.summary.is_some() {
                self.finish();
            }
            let number = |at: usize| numbers[at].parse().unwrap_or(usize::MAX);
            self.summary = Some([number(1), number(2), number(3)]);
            self.has_begun = true;
            // Which actions are run is not listed.
            self.is_part |= numbers.get(4).is_some();
        } else if NO_CHANGES.is_match(line) {
            self.finish();
            self.summary = Some([0; 3]);
            self.has_begun = true;
        } else if line.trim() == "Changes to Outputs:" {
            self.close();
            self.has_begun = true;
            self.in_outputs = true;
        } else if self.in_outputs {
            self.output(line);
        } else {
            self.inside(line);
        }
    }

    fn output(&mut self, line: &str) {
        if let Some(found) = OUTPUT.captures(line) {
            if self.plan.outputs.len() < super::MAX_OUTPUTS {
                self.plan.outputs.push(super::cut(&found[1]));
            }
        } else if !line.is_empty() && !line.starts_with(' ') {
            self.in_outputs = false;
        }
    }

    fn begin(&mut self, line: &str, address: &str, action: Action, why: Option<&str>) {
        self.has_begun = true;
        self.in_outputs = false;
        let moved = line.split_once(" has moved to ");
        let moved = moved.and_then(|(from, _)| from.trim_start().strip_prefix("# "));
        self.open = Some(Open {
            found: Found {
                address: address.to_owned(),
                action,
                kind: String::new(),
                azure: None,
                module: None,
                group: None,
                attributes: Vec::new(),
                reason: why.and_then(super::reason),
                moved_from: moved.map(str::to_owned),
                imported: line.ends_with(" will be imported"),
            },
            base: None,
            blocks: Vec::new(),
            value: None,
        });
    }

    fn inside(&mut self, line: &str) {
        let Some(open) = &mut self.open else { return };
        let Some(base) = open.base else {
            open.above(line);
            return;
        };
        if indent(line) <= base && line.trim() == "}" {
            self.close();
        } else {
            open.entry(line, base);
        }
    }

    fn close(&mut self) {
        let Some(open) = self.open.take() else { return };
        let mut found = open.found;
        if found.kind.is_empty() {
            // Its lines are missing. The address has the type before the name.
            found.kind = kind_in(&found.address)
                .map(str::to_owned)
                .unwrap_or_default();
            self.plan.is_complete = false;
        }
        found.module = super::module_of(&found.address, &found.kind).map(str::to_owned);
        self.plan.add(found);
    }

    fn finish(&mut self) {
        self.close();
        let mut plan = std::mem::take(&mut self.plan);
        let summary = self.summary.take();
        if std::mem::take(&mut self.has_begun) {
            let own = plan.counts;
            let seen = [
                own.create + own.replace,
                own.update,
                own.delete + own.replace,
            ];
            // Without the summary, the plan failed or its end is missing.
            let has_outputs = !plan.outputs.is_empty() && seen == [0; 3];
            let fits = summary == Some(seen) || summary.is_none() && has_outputs;
            plan.is_complete = !std::mem::take(&mut self.is_part) && fits;
            if let Some([create, update, delete]) = summary.filter(|numbers| *numbers != seen) {
                plan.counts = Counts {
                    create: create.saturating_sub(own.replace),
                    update,
                    delete: delete.saturating_sub(own.replace),
                    ..own
                };
            }
            plan.keep_worst();
            self.plans.push(plan);
        }
        self.in_outputs = false;
    }
}

fn kind_in(address: &str) -> Option<&str> {
    let mut parts = address.rsplit('.');
    parts.next()?;
    parts.next()
}

impl Open {
    /// Lines between the comment and the resource.
    fn above(&mut self, line: &str) {
        let text = line.trim();
        if let Some(found) = RESOURCE.captures(line) {
            found[2].clone_into(&mut self.found.kind);
            self.base = found.get(1).map(|word| word.start());
        } else if let Some(from) = between(text, "# (moved from ") {
            self.found.moved_from = Some(from.to_owned());
        } else if text.starts_with("# (imported from ") {
            self.found.imported = true;
        } else if let Some(why) = between(text, "# (because ") {
            let reasons = [
                (
                    " is not in configuration",
                    "delete_because_no_resource_config",
                ),
                (" does not use count", "delete_because_wrong_repetition"),
                (" does not use for_each", "delete_because_wrong_repetition"),
                (" is not in for_each map", "delete_because_each_key"),
                (" is out of range for count", "delete_because_count_index"),
            ];
            let known = reasons.iter().find(|(end, _)| why.ends_with(end));
            let is_module = why.starts_with("module.") && why.matches('.').count() % 2 == 1;
            self.found.reason = known.and_then(|(_, name)| {
                let is_gone = *name == "delete_because_no_resource_config" && is_module;
                super::reason(if is_gone {
                    "delete_because_no_module"
                } else {
                    name
                })
            });
        }
    }

    fn entry(&mut self, line: &str, base: usize) {
        let forces = line.ends_with("# forces replacement");
        if let Some(value) = &self.value {
            let column = indent(line);
            if column > value.column {
                self.force(value.place, forces);
                return;
            }
            let place = value.place;
            self.value = None;
            // The line that closes it.
            if column == value_end(line) {
                self.force(place, forces);
                return;
            }
        }
        let Some(found) = ENTRY.captures(line) else {
            return;
        };
        let before = found.get(1).map_or("", |one| one.as_str());
        let column = before.len();
        // Four blanks for every block it is in; anything else is no line of a plan.
        let Some(depth) = column.checked_sub(base + 4).filter(|deep| deep % 4 == 0) else {
            return;
        };
        let depth = depth / 4;
        if depth > self.blocks.len() {
            return;
        }
        self.blocks.truncate(depth);
        let name = found.get(2).or(found.get(3)).map_or("", |one| one.as_str());
        let rest = found[5].trim();
        let changes = !before.trim().is_empty();
        if &found[4] == "{" {
            self.blocks.push(name.to_owned());
            let place = (changes && forces).then(|| self.add(name, line)).flatten();
            self.force(place, forces);
            // `- site_config {}` as a whole.
            if rest.starts_with('}') {
                self.blocks.pop();
            }
            return;
        }
        if depth == 0 {
            self.group(name, rest);
        }
        let place = changes.then(|| self.add(name, line)).flatten();
        self.force(place, forces);
        let shown = rest.trim_end_matches("# forces replacement").trim_end();
        let is_open = shown.ends_with(['{', '[', '(']) || shown.contains("<<");
        if is_open {
            self.value = Some(Value { column, place });
        }
    }

    /// Keeps the name of an attribute that changes. What a new resource gets is no change.
    fn add(&mut self, name: &str, line: &str) -> Option<usize> {
        if !matches!(self.found.action, Action::Update | Action::Replace) {
            return None;
        }
        let mut parts: Vec<&str> = self.blocks.iter().map(String::as_str).collect();
        if parts.last() != Some(&name) || !line.contains('{') {
            parts.push(name);
        }
        let name = super::cut(&parts.join("."));
        let sensitive = line.contains("(sensitive value)");
        let known = !line.contains("(known after apply)");
        let attributes = &mut self.found.attributes;
        if let Some(at) = attributes.iter().position(|one| one.name == name) {
            attributes[at].sensitive |= sensitive;
            attributes[at].known &= known;
            return Some(at);
        }
        // Only a hostile text has more, and searching it would take longer every time.
        if attributes.len() >= 10 * super::MAX_ATTRIBUTES {
            return None;
        }
        attributes.push(Attribute {
            name,
            forces_replacement: false,
            sensitive,
            known,
        });
        Some(attributes.len() - 1)
    }

    fn force(&mut self, place: Option<usize>, forces: bool) {
        if let Some(one) = place.and_then(|at| self.found.attributes.get_mut(at)) {
            one.forces_replacement |= forces;
        }
    }

    fn group(&mut self, name: &str, value: &str) {
        // The last text is the new one in `"a" -> "b"`.
        let last = QUOTED
            .captures_iter(value)
            .last()
            .map(|one| one[1].to_owned());
        if self.found.kind == "azapi_resource" && name == "type" {
            let azure = last.as_deref().and_then(azure_type);
            self.found.azure = azure.map(str::to_owned);
            return;
        }
        let Some((kind, setting)) = GroupKind::of(provider_of(&self.found.kind)) else {
            return;
        };
        let is_group = GroupKind::is_group(&self.found.kind) && kind != GroupKind::Namespace;
        let setting = if is_group { "name" } else { setting };
        let is_own = name == setting;
        let named = if is_own {
            last
        } else if kind == GroupKind::ResourceGroup && self.found.group.is_none() {
            let is_id = name == "id" || name.ends_with("_id");
            let id = RESOURCE_GROUP.captures(value).filter(|_| is_id);
            id.map(|one| one[1].to_owned())
        } else {
            None
        };
        if let Some(name) = named.filter(|name| !name.is_empty()) {
            self.found.group = Some(InGroup {
                kind,
                name: super::cut(&name),
            });
        }
    }
}

fn between<'a>(text: &'a str, before: &str) -> Option<&'a str> {
    text.strip_prefix(before)?.strip_suffix(')')
}

/// How far a line is indented if it closes a value, and a number no line has otherwise.
fn value_end(line: &str) -> usize {
    let text = line.trim_start();
    let closes = text.starts_with(['}', ']', ')'])
        || text.chars().all(|c| c.is_ascii_uppercase() || c == '_');
    if closes {
        indent(line)
    } else {
        usize::MAX
    }
}
