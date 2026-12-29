//! Terraform for the model: what is written, and what a plan would do. Names and numbers only; a
//! value has no place here, and what is not certain says so.

use super::{at, findings, fits, listed, word, Page};
use codevello_forge::{PipelinePlan, PlanAnswer, PlanSource};
use codevello_repo::{Certainty, Terraform, TerraformUnit};
use codevello_terraform::plan::{Action, Change, Counts};
use std::fmt::Write;
use std::path::Path;

fn unsure(certainty: Certainty) -> &'static str {
    match certainty {
        Certainty::Guessed => " (a guess)",
        _ => "",
    }
}

fn unit(page: &mut Page, one: &TerraformUnit, root: &Path, is_detailed: bool) {
    let mut about = Vec::new();
    for found in one.environments {
        let name = &found.name;
        about.push(format!("environment {name}{}", unsure(found.certainty)));
    }
    if let Some(backend) = &one.backend {
        about.push(format!("state in {}", backend.kind));
    } else if one.role == "stack" {
        about.push("no backend written".to_owned());
    }
    if let Some(requires) = &one.requires {
        about.push(format!("Terraform {requires}"));
    }
    for used in one.providers {
        let mut text = format!("provider {}", used.source);
        if let Some(written) = &used.written {
            let _ = write!(text, " {written}");
        }
        if let Some(locked) = &used.locked {
            let _ = write!(text, " (locked {locked})");
        }
        about.push(text);
    }
    let groups = one.groups.iter().map(|group| {
        let unsure = unsure(group.certainty);
        format!("{} {}{unsure}", group.count, group.name)
    });
    let groups: Vec<_> = groups.collect();
    let count = one.resources;
    about.push(match groups.len() {
        0 => format!("{count} resources"),
        _ => format!("{count} resources: {}", listed(&groups)),
    });
    page.line(format!(
        "- {} {}{}: {}",
        one.role,
        one.name,
        unsure(one.role_certainty),
        about.join("; ")
    ));
    if one.incomplete {
        page.line("  NOT everything in this folder could be read, so something is missing.");
    }
    for call in one.calls {
        let version = call.version.as_deref().unwrap_or("no version");
        page.line(format!(
            "  calls {} from {} ({version}); {}",
            call.name,
            call.source,
            at(&call.place, root)
        ));
    }
    if !is_detailed {
        return;
    }
    for resource in &one.addresses {
        let many = if resource.many { ", more than one" } else { "" };
        let place = at(&resource.place, root);
        page.line(format!("  {}{many}; {place}", resource.address));
    }
    for input in one.variables {
        let mut text = format!("  input {}", input.name);
        if input.required {
            text.push_str(", required");
        }
        if input.sensitive {
            text.push_str(", secret");
        }
        page.line(text);
    }
    if !one.outputs.is_empty() {
        page.line(format!("  outputs {}", listed(&one.outputs)));
    }
}

pub(in crate::workbench) fn terraform(
    answer: &Terraform,
    root: &Path,
    name: Option<&str>,
) -> String {
    let units = answer.units();
    let (mut page, mut shown) = (Page::default(), 0);
    if units.is_empty() {
        page.line("No Terraform was found here.");
    } else {
        page.line("Terraform as the files here have it. Only a plan says what it would change.");
    }
    for one in &units {
        let mut texts = vec![one.name];
        texts.extend(one.calls.iter().map(|call| call.name.as_str()));
        texts.extend(one.addresses.iter().map(|one| one.address.as_str()));
        if fits(name, &texts) {
            shown += 1;
            unit(&mut page, one, root, name.is_some());
        }
    }
    if shown == 0 && !units.is_empty() {
        page.line("No folder, module or resource has a name like that.");
    }
    let (found, unread, truncated) = answer.gaps();
    for (what, place) in unread {
        page.line(format!("{what} is not read; {}", at(place, root)));
    }
    if truncated {
        page.line("There is more than was read, so something is missing.");
    }
    if name.is_none() {
        findings(&mut page, found, root);
    }
    page.end("Ask for one folder, module or resource with `name`.")
}

fn counted(counts: &Counts) -> String {
    let all = [
        (counts.delete, "delete"),
        (counts.replace, "replace"),
        (counts.forget, "forget"),
        (counts.update, "update"),
        (counts.create, "create"),
    ];
    let some = all.iter().filter(|(count, _)| *count > 0);
    let some: Vec<_> = some
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    some.join(", ")
}

fn plan(page: &mut Page, one: &PipelinePlan) {
    let mut text = format!(
        "- {} (job {} {}",
        one.job.name,
        one.job.id,
        word(one.job.state)
    );
    if let Some(project) = &one.project {
        let _ = write!(text, " in {project}");
    }
    if let Some(environment) = &one.environment {
        let kind = if environment.production {
            ", PRODUCTION"
        } else {
            ""
        };
        let _ = write!(
            text,
            "; environment {}{kind}, by its name",
            environment.name
        );
    }
    let counts = counted(&one.counts);
    let counts = match (counts.is_empty(), one.complete) {
        (true, true) => "no resource changes".to_owned(),
        (true, false) => "no change seen".to_owned(),
        _ => counts,
    };
    let _ = write!(text, "): {counts}");
    if one.dangers > 0 {
        let _ = write!(text, "; {} DANGEROUS", one.dangers);
    }
    if !one.outputs.is_empty() {
        let _ = write!(text, "; outputs {}", listed(&one.outputs));
    }
    page.line(text);
    if !one.complete {
        page.line("  INCOMPLETE: there may be more changes. Do not call this plan harmless.");
    }
    match one.source {
        PlanSource::Json => {}
        PlanSource::Log => page.line("  Read from the log of the job."),
        PlanSource::Counts => page.line("  Only these numbers were kept, not which resources."),
    }
}

fn change(page: &mut Page, one: &Change) {
    let mut text = format!("  {} {}", word(one.action), one.address);
    if let Some(from) = &one.moved_from {
        let _ = write!(text, ", moved from {from}");
    }
    if one.imported {
        text.push_str(", imported");
    }
    if let Some(danger) = &one.danger {
        let _ = write!(text, "; DANGER: {danger}");
    }
    let forcing = one.attributes.iter().filter(|one| one.forces_replacement);
    let forcing: Vec<_> = forcing.map(|one| one.name.clone()).collect();
    if !forcing.is_empty() {
        let _ = write!(text, "; replaced because of {}", listed(&forcing));
    } else if one.action == Action::Update {
        let names: Vec<_> = one.attributes.iter().map(|one| one.name.clone()).collect();
        let _ = write!(text, "; {}", listed(&names));
    }
    page.line(text);
}

/// `checked_out` is the commit the user has here.
pub(in crate::workbench) fn plans(
    answer: &PlanAnswer,
    checked_out: Option<&str>,
    name: Option<&str>,
) -> String {
    let mut page = Page::default();
    let pipeline = answer
        .pipeline
        .map_or_else(String::new, |id| format!(" of pipeline {id}"));
    let short = |id: &str| id.chars().take(8).collect::<String>();
    page.line(match (answer.commit.as_deref(), checked_out) {
        (Some(ran), Some(here)) if ran == here => format!(
            "Terraform plans{pipeline}, for the commit that is checked out here ({}). What is not committed is not in them.",
            short(ran)
        ),
        (Some(ran), Some(here)) => format!(
            "Terraform plans{pipeline}, for commit {}. That is NOT the commit checked out here ({}), so they do not speak for the files here.",
            short(ran),
            short(here)
        ),
        (Some(ran), None) => format!("Terraform plans{pipeline}, for commit {}.", short(ran)),
        (None, _) => format!("Terraform plans{pipeline}, for a commit that is not known."),
    });
    if answer.plans.is_empty() {
        page.line("No plan was found. That does not mean that nothing would change.");
    }
    // First what speaks against trusting them, then the numbers of all, then what is in them.
    for note in &answer.notes {
        page.line(note);
    }
    for one in &answer.plans {
        plan(&mut page, one);
    }
    for one in &answer.plans {
        let is_whole = fits(name, &[&one.job.name]);
        let changes = one.changes.iter().filter(|change| {
            change.action != Action::None && (is_whole || fits(name, &[&change.address]))
        });
        let changes: Vec<_> = changes.collect();
        if changes.is_empty() {
            continue;
        }
        page.line(format!("{} would:", one.job.name));
        for one in &changes {
            change(&mut page, one);
        }
        let listed = one.changes.len();
        let counts = &one.counts;
        let all = counts.create + counts.update + counts.replace + counts.delete + counts.forget;
        if listed < all {
            page.line(format!("  Of {all} changes only {listed} are listed."));
        }
    }
    page.end("Ask for one job or resource with `name`.")
}
