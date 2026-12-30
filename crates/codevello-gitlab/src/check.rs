//! Finds what is certain to fail, and says what could not be looked at.
//!
//! A finding that is wrong costs more trust than a missing one brings, so every check about
//! something that is not there runs only when everything that could contain it was read, in the
//! state GitLab would take.

use crate::complete::phase_at;
use crate::images::{registry, written};
use crate::include::{variables_in, Gap, Include, Standing, Workspace};
use crate::keywords::KEYWORDS;
use crate::merge::is_open;
use crate::offer::{nearest, version_of};
use crate::pipeline::{ExtendsProblem, Input, Inputs};
use crate::predefined::{predefined, Phase};
use crate::text::gap;
use crate::view::View;
use crate::yaml::{IssueKind, Node, Span};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    /// Nothing is wrong; something could not be seen.
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub span: Span,
    pub severity: Severity,
    /// Names the check, so that a user can switch it off.
    pub code: &'static str,
    pub message: String,
    /// What to write instead, and where.
    pub fix: Option<(Span, String)>,
}

/// The codes findings can carry.
pub const CODES: [&str; 16] = [
    "duplicate-key",
    "extends-circle",
    "image-not-reachable",
    "include-not-found",
    "include-not-read",
    "input-missing",
    "input-unknown",
    "input-value",
    "job-without-script",
    "keyword-spelling",
    "needs-later-stage",
    "unknown-job",
    "unknown-needs",
    "unknown-reference",
    "unknown-stage",
    "variable-not-yet",
];

pub fn check(workspace: &mut Workspace, view: &View) -> Vec<Finding> {
    let mut check = Check {
        view,
        findings: Vec::new(),
        // What was read of another repository may be older or newer than what GitLab has.
        severity: if view.pipeline.is_own() {
            Severity::Error
        } else {
            Severity::Warning
        },
    };
    check.keys(workspace);
    check.includes(workspace);
    check.jobs(workspace);
    check.images(workspace);
    check.early_variables(workspace);
    let mut findings = check.findings;
    findings.retain(|finding| !workspace.settings.disabled_checks.contains(finding.code));
    findings.sort_by_key(|finding| finding.span.start);
    findings.dedup();
    findings
}

struct Check<'a> {
    view: &'a View,
    findings: Vec<Finding>,
    severity: Severity,
}

impl Check<'_> {
    fn add(&mut self, span: Span, severity: Severity, code: &'static str, message: String) {
        // An anchor can bring in something that is written elsewhere.
        if span.file == self.view.file {
            self.findings.push(Finding {
                span,
                severity,
                code,
                message,
                fix: None,
            });
        }
    }

    /// Adds to the finding that was just made what was probably meant.
    fn fix(&mut self, span: Span, meant: Option<&str>) {
        let last = self.findings.last_mut();
        if let (Some(last), Some(meant)) = (last.filter(|last| last.span == span), meant) {
            last.fix = Some((span, meant.to_owned()));
        }
    }

    fn keys(&mut self, workspace: &Workspace) {
        // Extensions for YAML in general report this too.
        if !workspace.settings.keywords {
            return;
        }
        for issue in &self.view.source.parsed.issues {
            if let IssueKind::Duplicate { key, again } = &issue.kind {
                let line = self.view.source.position(again.start).line + 1;
                let message = format!(
                    "`{key}` is written again in line {line}. Only the last one counts, so this one has no effect."
                );
                self.add(issue.span, Severity::Warning, "duplicate-key", message);
            }
        }
    }

    fn includes(&mut self, workspace: &mut Workspace) {
        let site = self.view.site.clone();
        for include in self.view.includes() {
            match workspace.locate(&include.ask, &site, &site) {
                // What the server says follows in a moment.
                Err(Gap::Unclear | Gap::Loading) => {}
                Err(reason) => {
                    let (severity, code) = match &reason {
                        // Its rules may be there to leave out a file that does not exist.
                        Gap::NoFile { .. } | Gap::NotOnServer { .. } if include.conditional => {
                            continue
                        }
                        // The file may be made by a job or be ignored by Git, but GitLab reads
                        // includes from the commit, where it is missing then as well.
                        Gap::NoFile { own: true, .. } | Gap::Outside(_) | Gap::Circle(_) => {
                            (Severity::Error, "include-not-found")
                        }
                        Gap::NoFile { certain: true, .. } | Gap::NotOnServer { .. } => {
                            (Severity::Warning, "include-not-found")
                        }
                        _ => (Severity::Note, "include-not-read"),
                    };
                    self.add(include.span, severity, code, gap(&reason));
                }
                Ok(found) => {
                    for located in found {
                        if let Standing::Other { wanted, why } = &located.standing {
                            let message = format!("`{wanted}` was asked for, but {why}. What is suggested here may differ from what GitLab uses.");
                            self.add(include.span, Severity::Note, "include-not-read", message);
                            self.other_version(workspace, &include);
                            continue;
                        }
                        if matches!(located.standing, Standing::Loading { .. }) {
                            continue;
                        }
                        let inputs = workspace.inputs(located.file, &located.site);
                        self.inputs(&include, &inputs, located.standing == Standing::Beside);
                    }
                }
            }
        }
        let gaps = self.view.pipeline.gaps.iter();
        let circles: Vec<_> = gaps
            .filter(|(_, gap)| matches!(gap, Gap::Circle(_)))
            .cloned()
            .collect();
        for (include, reason) in circles {
            self.add(
                include.span,
                Severity::Error,
                "include-not-found",
                gap(&reason),
            );
        }
    }

    fn inputs(&mut self, include: &Include, inputs: &Inputs, own: bool) {
        let severity = if own {
            Severity::Error
        } else {
            Severity::Warning
        };
        let given = include.entry.get("inputs").and_then(|node| node.map());
        for input in inputs.list.iter().filter(|input| input.is_required()) {
            if given.is_none_or(|given| given.get(&input.name).is_none()) {
                let about = input
                    .description
                    .as_deref()
                    .map_or(String::new(), |about| format!(" ({about})"));
                let message = format!(
                    "This file needs a value for `{}`{about}. Set it under `inputs`.",
                    input.name
                );
                self.add(include.span, severity, "input-missing", message);
            }
        }
        for entry in given.into_iter().flatten() {
            match inputs.get(&entry.key) {
                Some(input) => {
                    if let Some(message) = wrong_value(input, &entry.value) {
                        self.add(entry.value.span, severity, "input-value", message);
                        let written = entry.value.text().unwrap_or_default();
                        let choices: Vec<&str> = match input.kind.as_str() {
                            "boolean" => vec!["true", "false"],
                            _ => input.options.iter().map(String::as_str).collect(),
                        };
                        self.fix(entry.value.span, nearest(written, choices));
                    }
                }
                None if inputs.complete => {
                    let known: Vec<_> = inputs
                        .list
                        .iter()
                        .map(|input| format!("`{}`", input.name))
                        .collect();
                    let known = if known.is_empty() {
                        "It declares none.".to_owned()
                    } else {
                        format!("It takes {}.", known.join(", "))
                    };
                    let message =
                        format!("The included file has no input `{}`. {known}", entry.key);
                    self.add(entry.key_span, severity, "input-unknown", message);
                    let open = inputs.list.iter().map(|input| input.name.as_str());
                    let open =
                        open.filter(|name| given.is_none_or(|given| given.get(name).is_none()));
                    self.fix(entry.key_span, nearest(&entry.key, open));
                }
                None => {}
            }
        }
    }

    fn jobs(&mut self, workspace: &Workspace) {
        let pipeline = &self.view.pipeline;
        // In a file that others include, what is missing may be in one of them.
        let certain = self.view.is_entry && pipeline.is_whole();
        let stages = pipeline.stages();
        for (name, key_span, node) in self.view.own_jobs() {
            if is_open(&name) {
                continue;
            }
            if workspace.settings.keywords {
                self.spelling(&node);
            }
            let Some(job) = pipeline.job(&name) else {
                continue;
            };
            let mut is_whole = true;
            for problem in job.problems {
                is_whole = false;
                match problem {
                    ExtendsProblem::Unknown { name, span } if certain && !is_open(&name) => {
                        let message = format!(
                            "There is no job or template `{name}` in this pipeline.{}",
                            self.similar(&name, true)
                        );
                        self.add(span, self.severity, "unknown-job", message);
                        self.fix(span, self.meant(&name, true).as_deref());
                    }
                    ExtendsProblem::Circle { name, span } => {
                        let message = format!(
                            "`{name}` is built on this job itself, so neither can be put together."
                        );
                        self.add(span, Severity::Error, "extends-circle", message);
                    }
                    ExtendsProblem::TooDeep { span } => {
                        let message =
                            "GitLab follows `extends` over at most eleven levels.".to_owned();
                        self.add(span, Severity::Error, "extends-circle", message);
                    }
                    ExtendsProblem::Unknown { .. } => {}
                }
            }
            self.references(&node, certain, 0);
            if !certain || name.starts_with('.') {
                continue;
            }
            self.stage(&node, &stages);
            self.needs(&name, &job.node, &stages);
            let runs = ["script", "run", "trigger"];
            // Somebody is about to say where the rest comes from.
            let is_begun = node.get("extends").is_some_and(|extends| extends.is_null());
            if is_whole && !is_begun && !runs.iter().any(|key| job.node.get(key).is_some()) {
                let message = format!("`{name}` does nothing yet: a job needs a `script`, or a `trigger` for another pipeline.");
                self.add(key_span, self.severity, "job-without-script", message);
            }
        }
    }

    /// Only a keyword that is almost right is reported. One that is unknown may be newer than
    /// this program.
    fn spelling(&mut self, node: &Node) {
        let known = || {
            KEYWORDS
                .iter()
                .filter(|keyword| keyword.scope == "job")
                .map(|keyword| keyword.name)
        };
        for entry in node.map().into_iter().flatten() {
            if known().any(|name| name == entry.key) || entry.key.len() < 4 {
                continue;
            }
            if let Some(name) = known().find(|name| is_typo(&entry.key, name)) {
                let message = format!(
                    "GitLab does not know `{}`. Did you mean `{name}`?",
                    entry.key
                );
                self.add(
                    entry.key_span,
                    Severity::Warning,
                    "keyword-spelling",
                    message,
                );
                self.fix(entry.key_span, Some(name));
            }
        }
    }

    fn references(&mut self, node: &Arc<Node>, certain: bool, depth: usize) {
        if depth > 20 || !certain {
            return;
        }
        if let Some(path) = node.reference() {
            let is_written = path.len() > 1 || path.first().is_some_and(|first| !first.is_empty());
            if is_written
                && !path.iter().any(|part| is_open(part))
                && self.view.pipeline.reference(&path).is_none()
            {
                let message = format!("Nothing in this pipeline is called `{}`.", path.join(" › "));
                self.add(node.span, self.severity, "unknown-reference", message);
            }
            return;
        }
        let entries = node.map().into_iter().flatten().map(|entry| &entry.value);
        for child in entries.chain(node.seq().into_iter().flatten()) {
            self.references(child, certain, depth + 1);
        }
    }

    fn stage(&mut self, node: &Node, stages: &[String]) {
        let Some(node) = node.get("stage") else {
            return;
        };
        let Some(stage) = node
            .text()
            .filter(|stage| !stage.is_empty() && !is_open(stage))
        else {
            return;
        };
        if !stages.iter().any(|known| known == stage) {
            let known: Vec<_> = stages[1..stages.len() - 1]
                .iter()
                .map(|stage| format!("`{stage}`"))
                .collect();
            let message = format!(
                "There is no stage `{stage}`. The stages are {}; add it to `stages` to use it.",
                known.join(", ")
            );
            self.add(node.span, self.severity, "unknown-stage", message);
            self.fix(node.span, nearest(stage, stages.iter().map(String::as_str)));
        }
    }

    fn needs(&mut self, name: &str, job: &Node, stages: &[String]) {
        let pipeline = &self.view.pipeline;
        let place = |job: &Node| {
            let stage = job
                .get("stage")
                .map_or(Some("test"), |stage| stage.text())?;
            stages.iter().position(|known| known == stage)
        };
        for key in ["needs", "dependencies"] {
            for item in job.get(key).map(Node::items).unwrap_or_default() {
                let of_other = ["project", "pipeline"]
                    .iter()
                    .any(|key| item.get(key).is_some());
                let target = item.get("job").unwrap_or(item);
                let Some(wanted) = target.text().filter(|name| !name.is_empty()) else {
                    continue;
                };
                if of_other || is_open(wanted) {
                    continue;
                }
                let optional = item.get("optional").and_then(|node| node.text()) == Some("true");
                let Some(other) = pipeline.job(wanted).filter(|_| !wanted.starts_with('.')) else {
                    // A copy of a job with a matrix is addressed as `job: [value]`.
                    let is_copy = wanted
                        .split_once(": [")
                        .is_some_and(|(job, _)| pipeline.has_job(job));
                    if !optional && !is_copy {
                        let message = format!(
                            "There is no job `{wanted}` in this pipeline.{}",
                            self.similar(wanted, false)
                        );
                        self.add(target.span, self.severity, "unknown-needs", message);
                        self.fix(target.span, self.meant(wanted, false).as_deref());
                    }
                    continue;
                };
                let later = place(&other.node)
                    .zip(place(job))
                    .is_some_and(|(other, own)| other > own);
                if later && other.problems.is_empty() {
                    let message = format!("`{wanted}` runs in a later stage than `{name}`, so it cannot be waited for.");
                    self.add(target.span, self.severity, "needs-later-stage", message);
                }
            }
        }
    }

    /// Variables of GitLab at places that are read before they have a value.
    fn early_variables(&mut self, workspace: &Workspace) {
        let Some(config) = self.view.config() else {
            return;
        };
        let known = workspace.variables(self.view, None);
        let known: HashSet<_> = known.into_iter().map(|variable| variable.name).collect();
        for entry in config.map().into_iter().flatten() {
            let mut path = vec![entry.key.clone()];
            self.early_in(&entry.value, &mut path, &known);
        }
    }

    fn early_in(&mut self, node: &Node, path: &mut Vec<String>, known: &HashSet<String>) {
        // Deeper than any condition is written.
        if path.len() > 8 {
            return;
        }
        for entry in node.map().into_iter().flatten() {
            path.push(entry.key.clone());
            self.early_in(&entry.value, path, known);
            path.pop();
        }
        for item in node.seq().into_iter().flatten() {
            self.early_in(item, path, known);
        }
        let phase = phase_at(path);
        let Some(text) = node.text().filter(|_| phase < Phase::Job) else {
            return;
        };
        for name in variables_in(text) {
            let early = predefined(name).filter(|one| one.phase > phase && !known.contains(name));
            if let Some(one) = early {
                let message = format!("`${name}` has no value here yet. {}", one.phase.describe());
                self.add(node.span, Severity::Warning, "variable-not-yet", message);
            }
        }
    }

    fn images(&mut self, workspace: &Workspace) {
        let config = self.view.config();
        for (image, node) in config.iter().flat_map(|config| written(config)) {
            if workspace.settings.is_reachable(image) {
                continue;
            }
            let from = registry(image).unwrap_or_default();
            let comes = if image.starts_with(from) {
                format!("`{from}` is not among the registries your runners can reach")
            } else {
                // A runner can be set up to look elsewhere, which no file says.
                format!("`{image}` names no registry, so it comes from Docker Hub, which is not among those your runners can reach")
            };
            let allowed: Vec<_> = (workspace.settings.registries.iter())
                .map(|registry| format!("`{registry}`"))
                .collect();
            let message = format!(
                "{comes}: {}. The list is the setting `codevello.gitlab.registries`.",
                allowed.join(", ")
            );
            self.add(node.span, Severity::Warning, "image-not-reachable", message);
        }
    }

    fn similar(&self, name: &str, with_hidden: bool) -> String {
        let meant = self.meant(name, with_hidden);
        meant.map_or(String::new(), |job| format!(" Did you mean `{job}`?"))
    }

    /// The job or template that comes closest to a name.
    fn meant(&self, name: &str, with_hidden: bool) -> Option<String> {
        let jobs = self.view.pipeline.jobs().map(|(job, _)| job);
        let mut jobs = jobs.filter(|job| with_hidden || !job.starts_with('.'));
        let dotted = jobs.find(|job| job.trim_start_matches('.') == name.trim_start_matches('.'));
        let jobs = self.view.pipeline.jobs().map(|(job, _)| job);
        let jobs = jobs.filter(|job| with_hidden || !job.starts_with('.'));
        dotted.or_else(|| nearest(name, jobs)).map(str::to_owned)
    }

    /// Offers a version that exists in place of one that nobody knows.
    fn other_version(&mut self, workspace: &mut Workspace, include: &Include) {
        let Some((_, version, span)) = version_of(self.view, include) else {
            return;
        };
        let versions = workspace.versions(&include.ask, &self.view.site);
        if versions.contains(&version) {
            return;
        }
        let known = versions.iter().map(String::as_str);
        let meant = nearest(&version, known).or(versions.first().map(String::as_str));
        if let (Some(last), Some(meant)) = (self.findings.last_mut(), meant) {
            last.fix = Some((span, meant.to_owned()));
        }
    }
}

fn wrong_value(input: &Input, value: &Node) -> Option<String> {
    let text = value.text();
    // A variable or another input is only known later.
    if text.is_some_and(|text| text.contains('$')) || value.tag.is_some() {
        return None;
    }
    let fits = match input.kind.as_str() {
        "number" => text.is_some_and(|text| text.parse::<f64>().is_ok()),
        "boolean" => text.is_some_and(|text| ["true", "false"].contains(&text)),
        "array" => value.seq().is_some(),
        "string" => text.is_some() || value.is_null(),
        _ => true,
    };
    if value.is_null() {
        // Still being written.
        return None;
    }
    if !fits {
        let wanted = match input.kind.as_str() {
            "number" => "a number",
            "boolean" => "`true` or `false`",
            "array" => "a list",
            _ => "a text",
        };
        return Some(format!("`{}` has to be {wanted}.", input.name));
    }
    let text = text.filter(|_| !input.options.is_empty() && !input.has_rules)?;
    if input.options.iter().any(|option| option == text) {
        return None;
    }
    let options: Vec<_> = input
        .options
        .iter()
        .map(|option| format!("`{option}`"))
        .collect();
    Some(format!(
        "`{}` has to be one of {}.",
        input.name,
        options.join(", ")
    ))
}

/// Whether one letter was left out, added, mistaken or swapped with its neighbour.
fn is_typo(written: &str, meant: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (written.chars().collect(), meant.chars().collect());
    if a == b || a.len().abs_diff(b.len()) > 1 || b.len() < 4 {
        return false;
    }
    let same = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let (rest_a, rest_b) = (&a[same..], &b[same..]);
    let swapped = rest_a.len() >= 2
        && rest_b.len() >= 2
        && rest_a[0] == rest_b[1]
        && rest_a[1] == rest_b[0]
        && rest_a[2..] == rest_b[2..];
    let after = |rest: &[char], skip: usize| rest.get(skip..).map(<[char]>::to_vec);
    swapped
        || after(rest_a, 1) == after(rest_b, 1) && !rest_a.is_empty() && !rest_b.is_empty()
        || after(rest_a, 1).as_deref() == Some(rest_b)
        || Some(rest_a) == after(rest_b, 1).as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typo_is_one_slip_of_the_finger() {
        for (written, meant) in [
            ("scirpt", "script"),
            ("scrpt", "script"),
            ("scripts", "script"),
            ("stagr", "stage"),
        ] {
            assert!(is_typo(written, meant), "{written}");
        }
        for (written, meant) in [
            ("script", "script"),
            ("image", "stage"),
            ("sirptc", "script"),
            ("tag", "tags2"),
        ] {
            assert!(!is_typo(written, meant), "{written}");
        }
    }

    #[test]
    fn the_codes_are_in_order() {
        assert!(CODES.is_sorted());
    }
}
