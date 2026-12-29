//! What a plan would change, read from the output of `terraform show -json`.
//!
//! Such a file holds every value in clear text, secrets among them. Only names leave here:
//! addresses, attributes, the group a resource is in. No value does, whether it is marked as
//! sensitive or not.

mod text;

use crate::module::GroupKind;
use crate::types::{about, azure_type, provider_of};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::fmt;

pub use text::parse as parse_text;

/// Changes that are listed; all of them are counted.
const MAX_CHANGES: usize = 2_000;
const MAX_ATTRIBUTES: usize = 40;
/// Reasons for one replacement; there are rarely more than two.
const MAX_PATHS: usize = 100;
const MAX_OUTPUTS: usize = 200;
const MAX_NAME: usize = 300;

/// Ordered by how much is at stake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Delete,
    Replace,
    Forget,
    Update,
    Create,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub create: usize,
    pub update: usize,
    pub replace: usize,
    pub delete: usize,
    pub forget: usize,
    pub none: usize,
}

impl Counts {
    fn add(&mut self, action: Action) {
        *match action {
            Action::Create => &mut self.create,
            Action::Update => &mut self.update,
            Action::Replace => &mut self.replace,
            Action::Delete => &mut self.delete,
            Action::Forget => &mut self.forget,
            Action::None => &mut self.none,
        } += 1;
    }
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub counts: Counts,
    /// The most dangerous first.
    pub changes: Vec<Change>,
    pub dangers: usize,
    pub outputs: Vec<String>,
    pub is_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InGroup {
    pub kind: GroupKind,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub address: String,
    pub action: Action,
    #[serde(rename = "type")]
    pub kind: String,
    pub type_name: String,
    pub service: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    pub group: InGroup,
    pub attributes: Vec<Attribute>,
    pub more_attributes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub danger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<String>,
    pub imported: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attribute {
    pub name: String,
    pub forces_replacement: bool,
    pub sensitive: bool,
    pub known: bool,
}

/// What a file turned out to be.
#[derive(Debug, Clone)]
pub enum Report {
    Full(Plan),
    /// The report for GitLab, which only has numbers. What is replaced counts twice in it.
    Counts(Counts),
}

/// What is known of a change before it has a name and a danger.
struct Found {
    address: String,
    action: Action,
    kind: String,
    azure: Option<String>,
    module: Option<String>,
    group: Option<InGroup>,
    attributes: Vec<Attribute>,
    reason: Option<String>,
    moved_from: Option<String>,
    imported: bool,
}

fn cut(text: &str) -> String {
    text.chars().take(MAX_NAME).collect()
}

/// `module.a.module.b["x"]` of `module.a.module.b["x"].azurerm_subnet.main`.
fn module_of<'a>(address: &'a str, kind: &str) -> Option<&'a str> {
    let at = address.rfind(&format!(".{kind}."))?;
    let module = address[..at].trim_end_matches(".data");
    module.starts_with("module.").then_some(module)
}

impl Found {
    fn into_change(mut self) -> Change {
        let about = about(&self.kind, self.azure.as_deref());
        let is_lost = matches!(self.action, Action::Delete | Action::Replace);
        let danger = about.loses.filter(|_| is_lost).map(|what| {
            let how = if self.action == Action::Delete {
                "is deleted"
            } else {
                "is deleted and made anew"
            };
            format!("This {} {how}. Lost with it: {what}.", about.name)
        });
        self.attributes.sort_by(|one, two| {
            let force = two.forces_replacement.cmp(&one.forces_replacement);
            force.then_with(|| one.name.cmp(&two.name))
        });
        let more_attributes = self.attributes.len().saturating_sub(MAX_ATTRIBUTES);
        self.attributes.truncate(MAX_ATTRIBUTES);
        Change {
            address: cut(&self.address),
            action: self.action,
            kind: cut(self.azure.as_deref().unwrap_or(&self.kind)),
            type_name: cut(&about.name),
            service: about.service.to_owned(),
            provider: cut(&about.provider),
            module: self.module.as_deref().map(cut),
            group: self.group.unwrap_or_else(|| InGroup {
                kind: GroupKind::Service,
                name: about.service.to_owned(),
            }),
            attributes: self.attributes,
            more_attributes,
            reason: self.reason,
            danger,
            moved_from: self.moved_from.as_deref().map(cut),
            imported: self.imported,
        }
    }
}

impl Plan {
    fn add(&mut self, found: Found) {
        self.counts.add(found.action);
        let is_quiet =
            found.action == Action::None && !found.imported && found.moved_from.is_none();
        if is_quiet {
            return;
        }
        let change = found.into_change();
        self.dangers += usize::from(change.danger.is_some());
        self.changes.push(change);
        // Sorting only now and then keeps the ones that matter without holding all.
        if self.changes.len() >= 2 * MAX_CHANGES {
            self.keep_worst();
        }
    }

    fn keep_worst(&mut self) {
        self.changes
            .sort_by_key(|change| (change.danger.is_none(), change.action));
        if self.changes.len() > MAX_CHANGES {
            self.changes.truncate(MAX_CHANGES);
            self.is_complete = false;
        }
    }
}

/// Reads a JSON file if it is a plan or the short report. Anything else is `None`.
pub fn parse_json(text: &[u8]) -> Option<Report> {
    let mut deserializer = serde_json::Deserializer::from_slice(text);
    let read = (&mut deserializer).deserialize_map(Top).ok()?;
    if read.is_plan {
        let mut plan = read.plan;
        plan.keep_worst();
        plan.is_complete &= deserializer.end().is_ok();
        return Some(Report::Full(plan));
    }
    let [create, update, delete] = read.numbers;
    Some(Report::Counts(Counts {
        create: create?,
        update: update?,
        delete: delete?,
        ..Counts::default()
    }))
}

struct Read {
    plan: Plan,
    is_plan: bool,
    numbers: [Option<usize>; 3],
}

/// The top of the file. One resource after the other is read and let go, because the whole can be
/// many times larger than what is needed of it.
struct Top;

impl<'de> Visitor<'de> for Top {
    type Value = Read;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a plan")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Read, A::Error> {
        let mut read = Read {
            plan: Plan {
                is_complete: true,
                ..Plan::default()
            },
            is_plan: false,
            numbers: [None; 3],
        };
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "resource_changes" => {
                    read.is_plan = true;
                    map.next_value_seed(Changes(&mut read.plan))?;
                }
                "output_changes" => {
                    let outputs: Value = map.next_value()?;
                    read.plan.outputs = changed_outputs(&outputs);
                }
                // The state is written the same way, with `values`; it plans nothing.
                "planned_values" => {
                    read.is_plan = true;
                    map.next_value::<IgnoredAny>()?;
                }
                "errored" => {
                    let errored: Value = map.next_value()?;
                    read.plan.is_complete &= errored != Value::Bool(true);
                }
                // It was asked for a part only, or could plan no more.
                "complete" => {
                    let complete: Value = map.next_value()?;
                    read.plan.is_complete &= complete != Value::Bool(false);
                }
                // What is put off, and actions that are run: neither is among the changes.
                "deferred_changes" | "action_invocations" | "deferred_action_invocations" => {
                    let more: Value = map.next_value()?;
                    read.plan.is_complete &= more.as_array().is_none_or(Vec::is_empty);
                }
                "create" | "update" | "delete" => {
                    let place = ["create", "update", "delete"];
                    let place = place.iter().position(|name| *name == key);
                    let number: Value = map.next_value()?;
                    let number = number.as_u64().and_then(|one| usize::try_from(one).ok());
                    if let Some(place) = place {
                        read.numbers[place] = number;
                    }
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(read)
    }
}

struct Changes<'a>(&'a mut Plan);

impl<'de> DeserializeSeed<'de> for Changes<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Changes<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list of changes")
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        while let Some(value) = list.next_element::<Value>()? {
            // What is only read changes nothing.
            if value["mode"] == "data" {
                continue;
            }
            match change(&value) {
                Some(found) => self.0.add(found),
                None => self.0.is_complete = false,
            }
        }
        Ok(())
    }
}

fn changed_outputs(outputs: &Value) -> Vec<String> {
    let outputs = outputs.as_object().into_iter().flatten();
    let changed = outputs.filter(|(_, change)| action(&change["actions"]) != Some(Action::None));
    changed
        .map(|(name, _)| cut(name))
        .take(MAX_OUTPUTS)
        .collect()
}

fn action(actions: &Value) -> Option<Action> {
    let actions: Vec<&str> = actions
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    Some(match actions.as_slice() {
        ["create"] => Action::Create,
        ["update"] => Action::Update,
        ["delete"] => Action::Delete,
        ["no-op" | "read"] => Action::None,
        // With `create`, it is made anew while the old one is left behind.
        ["forget"] | ["create", "forget"] | ["forget", "create"] => Action::Forget,
        ["delete", "create"] | ["create", "delete"] => Action::Replace,
        _ => return None,
    })
}

fn change(value: &Value) -> Option<Found> {
    let text = |name: &str| value[name].as_str().map(str::to_owned);
    let change = &value["change"];
    let action = action(&change["actions"])?;
    let kind = text("type")?;
    let (before, after) = (&change["before"], &change["after"]);
    let mut diff = Diff::default();
    if matches!(action, Action::Update | Action::Replace) {
        let sides = Sides {
            before,
            after,
            unknown: &change["after_unknown"],
            hidden_before: &change["before_sensitive"],
            hidden_after: &change["after_sensitive"],
        };
        diff.compare(&sides, "", 0);
        diff.force(&change["replace_paths"]);
    }
    let either = |name: &str| after[name].as_str().or(before[name].as_str());
    let azure = either("type").filter(|_| kind == "azapi_resource");
    let azure = azure.and_then(azure_type).map(str::to_owned);
    let address = text("address")?;
    let hidden = [&change["before_sensitive"], &change["after_sensitive"]];
    Some(Found {
        action,
        group: [after, before]
            .iter()
            .find_map(|side| group(&kind, side, &hidden)),
        azure,
        module: text("module_address"),
        attributes: diff.found,
        reason: text("action_reason").as_deref().and_then(reason),
        moved_from: text("previous_address").filter(|former| *former != address),
        imported: change["importing"].is_object(),
        address,
        kind,
    })
}

/// The group a resource is in, from the setting that names it or from the id of something in it.
fn group(kind: &str, side: &Value, hidden: &[&Value]) -> Option<InGroup> {
    let (group, setting) = GroupKind::of(provider_of(kind))?;
    let is_open = |name: &str| hidden.iter().all(|marks| !has_true(&marks[name]));
    let found = |name: &str| {
        (!name.is_empty()).then(|| InGroup {
            kind: group,
            name: cut(name),
        })
    };
    let own = if GroupKind::is_group(kind) && group != GroupKind::Namespace {
        "name"
    } else {
        setting
    };
    let metadata = &side["metadata"][0];
    let named = if group == GroupKind::Namespace && metadata.is_object() {
        let own = if GroupKind::is_group(kind) {
            "name"
        } else {
            setting
        };
        metadata[own].as_str().filter(|_| is_open("metadata"))
    } else {
        side[own].as_str().filter(|_| is_open(own))
    };
    if let Some(name) = named {
        return found(name);
    }
    if group != GroupKind::ResourceGroup {
        return None;
    }
    let ids = side.as_object()?.iter();
    let mut ids = ids.filter(|(name, _)| (*name == "id" || name.ends_with("_id")) && is_open(name));
    ids.find_map(|(_, id)| found(resource_group_in(id.as_str()?)?))
}

/// `rg-shop` of `/subscriptions/…/resourceGroups/rg-shop/providers/…`.
fn resource_group_in(id: &str) -> Option<&str> {
    let mut parts = id.strip_prefix("/subscriptions/")?.split('/');
    parts.find(|part| part.eq_ignore_ascii_case("resourceGroups"))?;
    parts.next()
}

fn reason(reason: &str) -> Option<String> {
    let text = match reason {
        "replace_because_tainted" => "It was marked as damaged, mostly by a run that failed.",
        "replace_by_request" => "The command for the plan asks for it.",
        "replace_by_triggers" => "Something it is told to be replaced with changes.",
        "delete_because_no_resource_config" => "It is no longer in the files.",
        "delete_because_no_module" => "The module it was in is no longer called.",
        "delete_because_wrong_repetition" => "`count` or `for_each` was added or removed.",
        "delete_because_count_index" => "`count` is smaller than before.",
        "delete_because_each_key" => "Its key is no longer in `for_each`.",
        "delete_because_no_move_target" => "It was moved to an address that is not in the files.",
        _ => return None,
    };
    Some(text.to_owned())
}

/// The same place in all that a plan says about it.
struct Sides<'a> {
    before: &'a Value,
    after: &'a Value,
    unknown: &'a Value,
    hidden_before: &'a Value,
    hidden_after: &'a Value,
}

#[derive(Default)]
struct Diff {
    found: Vec<Attribute>,
    /// Where each name is in `found`.
    names: HashMap<String, usize>,
}

impl Diff {
    fn add(&mut self, name: &str, sensitive: bool, known: bool) {
        let name = cut(name);
        if let Some(one) = self.names.get(&name).map(|at| &mut self.found[*at]) {
            one.sensitive |= sensitive;
            one.known &= known;
        } else {
            self.names.insert(name.clone(), self.found.len());
            self.found.push(Attribute {
                name,
                forces_replacement: false,
                sensitive,
                known,
            });
        }
    }

    // As deep as the JSON is, which its reader limits.
    fn compare(&mut self, sides: &Sides, name: &str, depth: usize) {
        let marked = |value: &Value| *value == Value::Bool(true);
        let sensitive = marked(sides.hidden_before) || marked(sides.hidden_after);
        let known = !marked(sides.unknown);
        let has_unknown = known && has_true(sides.unknown);
        if known && !has_unknown && sides.before == sides.after {
            return;
        }
        // Blocks, one for one. Of a list of texts only that it changes can be told.
        let lists = |before: &[Value], after: &Value| {
            before.iter().all(Value::is_object)
                && after
                    .as_array()
                    .is_some_and(|after| after.len() == before.len())
        };
        if !sensitive && known {
            let empty = Map::new();
            match (sides.before, sides.after) {
                (Value::Object(before), Value::Object(after)) => {
                    let unknown = sides.unknown.as_object().unwrap_or(&empty);
                    let names: BTreeSet<&String> = before
                        .keys()
                        .chain(after.keys())
                        .chain(unknown.keys())
                        .collect();
                    for key in names {
                        let inner = Sides {
                            before: &sides.before[key],
                            after: &sides.after[key],
                            unknown: &sides.unknown[key],
                            hidden_before: &sides.hidden_before[key],
                            hidden_after: &sides.hidden_after[key],
                        };
                        let name = if name.is_empty() {
                            key.clone()
                        } else {
                            format!("{name}.{key}")
                        };
                        self.compare(&inner, &name, depth + 1);
                    }
                    return;
                }
                (Value::Array(before), after) if lists(before, after) => {
                    for place in 0..before.len() {
                        let inner = Sides {
                            before: &sides.before[place],
                            after: &sides.after[place],
                            unknown: &sides.unknown[place],
                            hidden_before: &sides.hidden_before[place],
                            hidden_after: &sides.hidden_after[place],
                        };
                        self.compare(&inner, name, depth + 1);
                    }
                    return;
                }
                _ => {}
            }
        }
        if depth > 0 {
            self.add(
                name,
                sensitive || has_true(sides.hidden_before) || has_true(sides.hidden_after),
                known && !has_unknown,
            );
        }
    }

    /// Marks what `replace_paths` names: `[["rule", 0, "name"], …]`.
    fn force(&mut self, paths: &Value) {
        for path in paths.as_array().into_iter().flatten().take(MAX_PATHS) {
            let steps = path.as_array().into_iter().flatten();
            let names: Vec<&str> = steps.filter_map(Value::as_str).collect();
            let name = cut(&names.join("."));
            if name.is_empty() {
                continue;
            }
            let mut is_found = false;
            for one in &mut self.found {
                // The path can lead into something that is only shown as a whole.
                let is_same =
                    one.name == name || is_inside(&one.name, &name) || is_inside(&name, &one.name);
                one.forces_replacement |= is_same;
                is_found |= is_same;
            }
            if !is_found {
                self.add(&name, false, true);
                if let Some(one) = self.found.last_mut() {
                    one.forces_replacement = true;
                }
            }
        }
    }
}

fn is_inside(name: &str, outer: &str) -> bool {
    name.strip_prefix(outer)
        .is_some_and(|rest| rest.starts_with('.'))
}

fn has_true(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Array(items) => items.iter().any(has_true),
        Value::Object(entries) => entries.values().any(has_true),
        _ => false,
    }
}
