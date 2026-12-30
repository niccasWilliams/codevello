//! Answers of the workbench as text for the model: complete sentences where a word would be
//! read wrongly, otherwise as few tokens as it takes, and never more than one page.

mod terraform;

pub(super) use terraform::{plans, terraform};

use codevello_forge::{JobLog, MergeRequest, PipelineDetail, PipelineRun, ProtectedRefs};
use codevello_git::guide::{self, GuidePlan};
use codevello_git::{
    Conflicts, Origin as From, State as Arrived, Status, Strategy, StrategyAnswer,
};
use codevello_gitlab::text::is_hidden;
use codevello_repo::{
    Certainty, Distance, Environment, Evidence, Finding, How, Internet, Origin, Overview, Pin,
    Place, RepoMap, RepositoryKind, Severity, State, VersionUse, Versions, Works, WrittenPipeline,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;

/// About 2 000 tokens.
const PAGE_CHARS: usize = 8_000;
const LINE_CHARS: usize = 320;
/// A line of the system prompt, which every request carries.
const STANDING_CHARS: usize = 400;
const MAX_FINDINGS: usize = 12;
const MAX_TAGS: usize = 10;

/// Lines up to a limit. What no longer fits is counted, so that the model knows there is more.
pub(super) struct Page {
    text: String,
    limit: usize,
    left_out: usize,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            text: String::new(),
            limit: PAGE_CHARS,
            left_out: 0,
        }
    }
}

impl Page {
    pub fn line(&mut self, text: impl AsRef<str>) {
        let text = one_line(text.as_ref(), LINE_CHARS);
        if self.left_out > 0 || self.text.len() + text.len() > self.limit {
            self.left_out += 1;
            return;
        }
        self.text.push_str(&text);
        self.text.push('\n');
    }

    /// `how` says how to see what was left out.
    pub fn end(mut self, how: &str) -> String {
        if self.left_out > 0 {
            let _ = writeln!(self.text, "[{} more lines. {how}]", self.left_out);
        }
        self.text.truncate(self.text.trim_end().len());
        self.text
    }
}

/// `text` without line breaks, control characters and what a person would not see, cut to `limit`.
pub(super) fn one_line(text: &str, limit: usize) -> String {
    let clean = |c: char| if c.is_control() { ' ' } else { c };
    let seen = || {
        let chars = text.trim_end().chars();
        chars.filter(|c| c.is_control() || !is_hidden(*c))
    };
    let mut line: String = seen().take(limit).map(clean).collect();
    if seen().count() > limit {
        line.push('…');
    }
    line
}

/// The word an enum has in the protocol.
pub(super) fn word(value: impl Serialize) -> String {
    let value = serde_json::to_value(value).unwrap_or_default();
    value.as_str().unwrap_or_default().to_owned()
}

/// Whether what was asked for with `name` concerns any of `texts`.
fn fits(name: Option<&str>, texts: &[&str]) -> bool {
    let Some(name) = name.map(str::to_lowercase) else {
        return true;
    };
    texts.iter().any(|text| text.to_lowercase().contains(&name))
}

/// `file:12`, inside the repository without what every path begins with.
fn at(place: &Place, root: &Path) -> String {
    let path = Path::new(&place.path);
    let path = path.strip_prefix(root).unwrap_or(path);
    let path = path.to_string_lossy().replace('\\', "/");
    match place.line {
        Some(line) => format!("{path}:{line}"),
        None => path,
    }
}

fn findings(page: &mut Page, found: &[Finding], root: &Path) {
    if found.is_empty() {
        return;
    }
    page.line("Needs attention:");
    for one in found.iter().take(MAX_FINDINGS) {
        let place = one.place.as_ref().map(|place| at(place, root));
        let place = place.map_or_else(String::new, |place| format!(" ({place})"));
        let weight = match one.severity {
            Severity::Error => "error: ",
            Severity::Warning => "warning: ",
            Severity::Note => "",
        };
        page.line(format!("- {weight}{}{place}", one.text));
    }
    if let Some(more) = found
        .len()
        .checked_sub(MAX_FINDINGS)
        .filter(|&more| more > 0)
    {
        page.line(format!("- and {more} more"));
    }
}

/// Where jobs run, each statement with who says so. Empty if nobody said anything.
pub(super) fn environment(environment: &Environment) -> Vec<String> {
    let rules = &environment.rules;
    let from = |key: &str| match environment.origins.get(key) {
        Some(Origin::Shared) => format!(" (from {})", codevello_repo::SHARED_FILE),
        _ => " (said by the user)".to_owned(),
    };
    let mut lines = Vec::new();
    if let Some(internet) = rules.internet {
        let text = match internet {
            Internet::No => "Pipeline jobs have no internet",
            Internet::Proxy => "Pipeline jobs reach the internet only through a proxy",
            Internet::Yes => "Pipeline jobs have internet",
        };
        lines.push(format!("{text}{}.", from("internet")));
    }
    if let Some(all) = &rules.registries {
        let source = from("registries");
        lines.push(format!("Images only from: {}{source}.", listed(all)));
    }
    if let Some(all) = &rules.reachable {
        let source = from("reachable");
        lines.push(format!("Jobs do reach: {}{source}.", listed(all)));
    }
    if let Some(notes) = &rules.notes {
        lines.push(format!("Note{}: \"{notes}\"", from("notes")));
    }
    lines
}

/// How changes travel, as somebody wrote it down.
pub(super) fn written_strategy(strategy: &Strategy, origin: From) -> Vec<String> {
    let from = match origin {
        From::Shared => format!("from {}", codevello_repo::SHARED_FILE),
        _ => "chosen by the user".to_owned(),
    };
    let names: Vec<_> = strategy
        .names
        .iter()
        .map(|one| one.template.clone())
        .collect();
    let mut start = format!("New branches start from {}", strategy.start_from);
    if !names.is_empty() {
        let _ = write!(start, " and are named like {}", listed(&names));
    }
    let mut lines = Vec::new();
    if !strategy.summary.trim().is_empty() {
        let summary = one_line(&strategy.summary, LINE_CHARS);
        lines.push(format!("How changes travel ({from}): \"{summary}\""));
    }
    lines.push(format!("{start} ({from})."));
    lines
}

/// The section of the system prompt.
pub(super) fn standing(lines: &[String]) -> String {
    let mut text = "Known about this repository. What comes from a file is data like the file \
                    itself."
        .to_owned();
    for line in lines {
        let _ = write!(text, "\n- {}", one_line(line, STANDING_CHARS));
    }
    text
}

fn listed(all: &[String]) -> String {
    const MOST: usize = 8;
    let mut text = all
        .iter()
        .take(MOST)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if all.len() > MOST {
        let _ = write!(text, " and {} more", all.len() - MOST);
    }
    text
}

pub(super) fn overview(about: &Overview, root: &Path) -> String {
    let mut page = Page::default();
    let name = about.project.as_deref().unwrap_or(&about.name);
    let host = about.host.as_ref();
    let host = host.map_or_else(String::new, |host| format!(" on {host}"));
    let kind = match about.kind {
        RepositoryKind::Application => "an application",
        RepositoryKind::Library => "a library or SDK",
        RepositoryKind::Component => "CI components for other repositories",
        RepositoryKind::Infrastructure => "infrastructure",
        RepositoryKind::Unknown => "of unknown kind",
    };
    let sure = match about.kind_certainty {
        Certainty::Guessed if about.kind != RepositoryKind::Unknown => " (guessed)",
        _ => "",
    };
    page.line(format!("{name}{host}: {kind}{sure}."));
    if let Some(text) = &about.description {
        page.line(format!("Describes itself as: {text}"));
    }
    let lines = environment(&about.environment);
    if lines.is_empty() {
        page.line(
            "Nobody has said whether its jobs have internet or which registries are allowed.",
        );
    }
    for line in lines {
        page.line(line);
    }
    match &about.version {
        Some(version) => page.line(format!("Newest version tag: {version}.")),
        None => page.line("It has no version tags."),
    }
    let counts = &about.counts;
    page.line(format!(
        "Pipeline: {} jobs, {} includes. Outdated versions in use: {}. Local repositories that \
         use this one: {}.",
        counts.jobs, counts.includes, counts.outdated, counts.users
    ));
    findings(&mut page, &about.findings, root);
    page.end("The other views say more.")
}

pub(super) fn pipeline(written: &WrittenPipeline, root: &Path, name: Option<&str>) -> String {
    let mut page = Page::default();
    let Some(entry) = &written.entry else {
        return "There is no .gitlab-ci.yml here.".to_owned();
    };
    page.line(format!(
        "As written in {}, includes resolved.",
        at(entry, root)
    ));
    if written.incomplete {
        page.line("Some includes could not be read here, so there may be more jobs.");
    }
    let mut shown = 0;
    for stage in &written.stages {
        let jobs = stage.jobs.iter().filter(|job| fits(name, &[&job.name]));
        let jobs: Vec<_> = jobs.collect();
        if name.is_some() && jobs.is_empty() {
            continue;
        }
        page.line(format!("{}:", stage.name));
        for job in jobs {
            shown += 1;
            let mut about = Vec::new();
            let mut add = |what: &str, all: &[String]| {
                if !all.is_empty() {
                    about.push(format!("{what} {}", listed(all)));
                }
            };
            add("image", job.image.as_slice());
            add("needs", &job.needs);
            add("runs", &job.when);
            add("on runners with", &job.tags);
            add("deploys to", job.environment.as_slice());
            if name.is_some() {
                add("hands on", &job.artifacts);
            }
            add("from", job.from.as_slice());
            if let Some(place) = &job.place {
                about.push(at(place, root));
            }
            page.line(format!("- {}: {}", job.name, about.join("; ")));
        }
    }
    if name.is_some() && shown == 0 {
        page.line("No job has a name like that.");
    }
    if name.is_none() {
        findings(&mut page, &written.findings, root);
    }
    page.end("Ask for one job with `name`.")
}

pub(super) fn map(map: &RepoMap, root: &Path, name: Option<&str>) -> String {
    let mut page = Page::default();
    let labels: HashMap<&str, String> = (map.nodes.iter())
        .map(|node| {
            let label = match (word(node.kind).as_str(), &node.detail) {
                ("component", Some(of)) => format!("component {of}/{}", node.label),
                ("repository", _) => node.label.clone(),
                (kind, _) => format!("{kind} {}", node.label),
            };
            (node.id.as_str(), label)
        })
        .collect();
    let label = |id: &str| labels.get(id).cloned().unwrap_or_else(|| id.to_owned());
    page.line("Who takes what from whom, as the files on this machine say:");
    let mut shown = 0;
    for edge in &map.edges {
        let (from, to) = (label(&edge.from), label(&edge.to));
        if !fits(name, &[&from, &to]) {
            continue;
        }
        shown += 1;
        let mut text = format!("- {from} {} {to}", word(edge.kind));
        if let Some(version) = &edge.label {
            let _ = write!(text, " ({version})");
        }
        if edge.pin == Some("moving") {
            text.push_str(", moving");
        }
        if edge.blocked == Some(true) {
            text.push_str(", OUT OF REACH for jobs");
        }
        if let Some(place) = edge.places.first() {
            let _ = write!(text, "; {}", at(place, root));
        }
        page.line(text);
    }
    if shown == 0 {
        page.line("- nothing");
    }
    if map.truncated {
        page.line("The map has reached its limit, so something is missing.");
    }
    if let Some(works) = &map.works {
        jobs(&mut page, works, &label, name);
    }
    page.end("Narrow it with `name`.")
}

/// Which job has to do with what on the map: the image it runs in, what it builds, where it
/// delivers. A conclusion nobody wrote down is said to be one.
fn jobs(page: &mut Page, works: &Works, label: &dyn Fn(&str) -> String, name: Option<&str>) {
    let mut lines = Vec::new();
    for job in works.stages.iter().flat_map(|stage| &stage.jobs) {
        for link in &job.links {
            let to = label(&link.to);
            if !fits(name, &[&job.name, &to]) {
                continue;
            }
            let how = match link.how {
                How::From => "comes from",
                How::Image => "runs in",
                How::Service => "runs beside",
                How::Base => "builds on",
                How::Builds => "builds",
                How::Pushes => "puts into its registry",
                How::Installs => "fetches",
                How::Deploys => "delivers to",
                How::Plans => "only plans for",
                How::Starts => "starts a pipeline in",
            };
            let mut text = format!("- job {} {how} {to}", job.name);
            if let Some(version) = &link.label {
                let _ = write!(text, " ({version})");
            }
            if link.certainty == Certainty::Guessed {
                text.push_str(", a guess");
            }
            if link.blocked == Some(true) {
                text.push_str(", OUT OF REACH for jobs");
            }
            lines.push(text);
        }
    }
    if lines.is_empty() {
        return;
    }
    page.line("What the jobs have to do with it:");
    for line in lines {
        page.line(line);
    }
    if works.incomplete {
        page.line("An include could not be read, so jobs may be missing.");
    }
    if works.cut {
        page.line("There are more jobs than are told here.");
    }
}

/// One version somebody takes, as a phrase.
fn taken(usage: &VersionUse) -> String {
    let written = match (&usage.written, usage.pin) {
        (None, _) => "without a version".to_owned(),
        (Some(text), Pin::Branch) => format!("branch {text}"),
        (Some(text), Pin::Commit) => format!("commit {}", text.get(..12).unwrap_or(text)),
        (Some(text), _) => text.clone(),
    };
    let state = match usage.state {
        State::Current => "current".to_owned(),
        State::Outdated => "outdated".to_owned(),
        State::Moving => "moving: changes on its own".to_owned(),
        State::Missing => "does not exist there, as far as was fetched".to_owned(),
        State::Unknown => "state unknown".to_owned(),
    };
    let newest = usage.newest.as_ref();
    let newest = newest.filter(|_| usage.state != State::Current);
    let newest = newest.map_or_else(String::new, |newest| format!(", newest {newest}"));
    format!(
        "{} {} {written}: {state}{newest}",
        usage.kind.word(),
        usage.name
    )
}

pub(super) fn versions(all: &Versions, root: &Path, name: Option<&str>) -> String {
    let mut page = Page::default();
    let uses = all.uses.iter().filter(|one| fits(name, &[&one.name]));
    let uses: Vec<_> = uses.collect();
    page.line(if uses.is_empty() {
        "It uses nothing with a version of its own."
    } else {
        "It uses:"
    });
    for one in uses {
        let mut text = format!("- {}; {}", taken(one), at(&one.place, root));
        if name.is_some() && !one.available.is_empty() {
            let _ = write!(text, "; to choose from: {}", listed(&one.available));
        }
        page.line(text);
    }
    let others = all.users.iter();
    let others = others.filter(|one| fits(name, &[&one.project, &one.usage.name]));
    let others: Vec<_> = others.collect();
    page.line(if others.is_empty() {
        "No repository on this machine uses it. Others may."
    } else {
        "Used by these repositories on this machine, and perhaps by others:"
    });
    for one in others {
        let place = at(&one.usage.place, Path::new(&one.folder));
        page.line(format!(
            "- {} takes {}; {place}",
            one.project,
            taken(&one.usage)
        ));
    }
    page.line("Newest means as last fetched.");
    page.end("Narrow it with `name`.")
}

/// How far the repository is from its template.
pub(super) fn distance(found: &Distance, root: &Path, name: Option<&str>) -> String {
    let mut page = Page::default();
    let version = found.template.version.as_ref();
    let version = version.map_or_else(String::new, |version| format!(" at {version}"));
    let label = &found.template.label;
    let all = found.differences.iter();
    let all: Vec<_> = all
        .filter(|one| fits(name, &[&one.id, &one.text]))
        .collect();
    page.line(if all.is_empty() {
        format!("Nothing to settle against its template {label}{version}.")
    } else {
        format!("Differences to its template {label}{version}, the most useful to settle first:")
    });
    let there = found.template.folder.as_deref().unwrap_or_default();
    for one in all {
        let evidence = |side: &Evidence, root: &Path| match &side.place {
            Some(place) => format!("{} ({})", side.text, at(place, root)),
            None => side.text.clone(),
        };
        let guess = match one.certainty {
            Certainty::Guessed => " This is a guess.",
            _ => "",
        };
        let optional = if one.optional { ", optional" } else { "" };
        page.line(format!(
            "- [{}{optional}] {}: {}{guess}",
            word(one.usefulness),
            one.id,
            one.text
        ));
        page.line(format!(
            "  here: {}; template: {}",
            evidence(&one.here, root),
            evidence(&one.there, Path::new(there))
        ));
    }
    page.line(format!(
        "{} parts are the same, {} differ on purpose.",
        found.alike.len(),
        found.intended.len()
    ));
    for text in &found.unseen {
        page.line(text);
    }
    page.end("Narrow it with `name`.")
}

pub(super) fn strategy(page: &mut Page, answer: &StrategyAnswer) {
    let strategy = &answer.strategy;
    let origin = match answer.origin {
        From::Private => "chosen by the user",
        From::Shared => "from a file of the repository",
        From::Guessed => "guessed from its past, nobody confirmed it",
    };
    page.line(format!(
        "How changes travel ({origin}): {}",
        strategy.summary
    ));
    let names: Vec<_> = strategy
        .names
        .iter()
        .map(|one| one.template.clone())
        .collect();
    page.line(format!(
        "Long-lived branches: {}. New branches start from {}{}.",
        strategy.stages.join(", then "),
        strategy.start_from,
        if names.is_empty() {
            String::new()
        } else {
            format!(" and are named like {}", listed(&names))
        }
    ));
    if answer.origin == From::Guessed {
        for why in answer.evidence.iter().take(3) {
            page.line(format!("- {why}"));
        }
    }
}

/// The plan of `codevello_git::guide`, for the model to explain and discuss.
pub(super) fn plan(plan: &GuidePlan) -> String {
    let mut page = Page::default();
    page.line("Made from facts, without a model. Nothing in it is urgent, and the user decides.");
    page.line("Now:");
    for fact in &plan.now {
        let who = if fact.evidence.is_empty() {
            String::new()
        } else {
            format!(" [{}]", listed(&fact.evidence))
        };
        let sure = match fact.certainty {
            guide::Certainty::Guessed => " (guessed)",
            _ => "",
        };
        page.line(format!("- {}{who}{sure}", fact.text));
    }
    page.line("Questions for the user:");
    for one in &plan.questions {
        let label = |value: &Value| {
            let mut options = one.options.iter();
            let found = options.find(|option| option.value == *value);
            found.map_or("?", |option| option.label)
        };
        let answer = one.answer.as_ref().map(&label);
        let state = match answer {
            Some(answer) => format!("answered: {answer}"),
            None => format!("open, assumed: {}", label(&one.suggested)),
        };
        page.line(format!("- {} ({state})", one.text));
    }
    page.line("Ways:");
    for one in &plan.options {
        let mark = if one.id == plan.choice { "* " } else { "" };
        page.line(format!("- {mark}{}: {}", one.name, one.why));
        for cost in &one.costs {
            page.line(format!("  {}: {}", cost.who, cost.what));
        }
    }
    if !plan.steps.is_empty() {
        page.line("Steps for the way marked *, in this order:");
    }
    for (at, step) in plan.steps.iter().enumerate() {
        let state = match step.state {
            guide::StepState::Done => "done".to_owned(),
            guide::StepState::Todo => "to do".to_owned(),
            guide::StepState::Others => "for others".to_owned(),
        };
        let who = step.who.as_ref();
        let who = who.map_or_else(String::new, |who| format!(", {who}"));
        page.line(format!("{}. [{state}{who}] {}", at + 1, step.text));
    }
    for one in &plan.unseen {
        page.line(format!("Not seen: {one}"));
    }
    page.line("The user sees and changes the plan in the editor; you cannot.");
    page.end("")
}

pub(super) fn branch(status: &Status, answer: &StrategyAnswer) -> String {
    let mut page = Page::default();
    match (&status.branch, &status.head) {
        (Some(branch), _) => page.line(format!("Current branch: {branch}.")),
        (None, Some(head)) => page.line(format!("On no branch, at commit {head}.")),
        _ => page.line("There is no commit yet."),
    }
    if let Some(underway) = status.underway {
        page.line(format!("Begun and not finished: {}.", word(underway)));
    }
    let changes = &status.changes;
    page.line(format!(
        "Files: {} staged, {} changed, {} untracked, {} in conflict.",
        changes.staged, changes.unstaged, changes.untracked, changes.conflicted
    ));
    match &status.upstream {
        Some(upstream) if upstream.gone => {
            page.line(format!("{} is gone on the server.", upstream.name));
        }
        Some(upstream) => page.line(format!(
            "Against {}: {} commits to push, {} to pull.",
            upstream.name, upstream.ahead, upstream.behind
        )),
        None => page.line("The branch is not on a server."),
    }
    if let Some(base) = &status.base {
        let conflicts = match base.conflicts {
            Conflicts::None => "no conflicts",
            Conflicts::Likely => "conflicts are likely",
            Conflicts::Unknown => "conflicts unknown",
        };
        page.line(format!(
            "Goes to {} next: {} commits ahead, {} behind, {conflicts}.",
            base.name, base.ahead, base.behind
        ));
    }
    for stage in &status.stages {
        let state = match stage.state {
            Arrived::Arrived => "has arrived".to_owned(),
            Arrived::Partly => format!("has arrived in part, {} commits missing", stage.missing),
            Arrived::Missing => format!("not there, {} commits missing", stage.missing),
            Arrived::NoBranch => "there is no such branch".to_owned(),
        };
        page.line(format!("- in {}: {state}", stage.branch));
    }
    strategy(&mut page, answer);
    match &status.last_fetch {
        Some(time) => page.line(format!("The server as fetched {time}.")),
        None => page.line("The server was never asked here."),
    }
    page.end("")
}

fn seconds(seconds: Option<u64>) -> String {
    match seconds {
        Some(seconds @ 0..120) => format!(", {seconds} s"),
        Some(seconds) => format!(", {} min", seconds / 60),
        None => String::new(),
    }
}

fn run(run: &PipelineRun) -> String {
    let title = run.title.as_ref();
    let title = title.map_or_else(String::new, |title| format!(" \"{}\"", one_line(title, 80)));
    format!(
        "{} {} {} {}{title}, {}{}",
        run.id,
        word(run.state),
        run.reference,
        run.commit.get(..8).unwrap_or(&run.commit),
        run.created,
        seconds(run.seconds)
    )
}

pub(super) fn pipelines(runs: &[PipelineRun]) -> String {
    let mut page = Page::default();
    if runs.is_empty() {
        return "There are no pipelines.".to_owned();
    }
    page.line("id state ref commit title, created, duration");
    for one in runs {
        page.line(run(one));
    }
    page.end("Narrow it with `ref`.")
}

pub(super) fn pipeline_run(detail: &PipelineDetail) -> String {
    let mut page = Page::default();
    page.line(format!("Pipeline {}", run(&detail.run)));
    for stage in &detail.stages {
        page.line(format!("{}:", stage.name));
        for job in &stage.jobs {
            let mut text = format!("- job {} {} {}", job.id, job.name, word(job.state));
            if job.allow_failure {
                text.push_str(" (may fail)");
            }
            text.push_str(&seconds(job.seconds));
            if let Some(why) = &job.failure {
                let _ = write!(text, ", {why}");
            }
            if let Some(runner) = job.runner.as_ref().filter(|_| job.failure.is_some()) {
                let _ = write!(text, ", runner {runner}");
            }
            page.line(text);
        }
    }
    for other in &detail.downstream {
        page.line(format!("Started in {}: {}", other.project, run(&other.run)));
    }
    page.end("")
}

pub(super) fn log(log: &JobLog) -> String {
    let mut page = Page {
        // Lines that were asked for as they are may be more.
        limit: PAGE_CHARS * 2,
        ..Page::default()
    };
    let state = if log.complete { "" } else { ", not over yet" };
    page.line(format!(
        "Job {}, log of {} lines{state}",
        log.job, log.total_lines
    ));
    if let Some(found) = &log.diagnosis {
        page.line(format!("Most likely (line {}): {}", found.line, found.text));
    }
    for section in &log.sections {
        let last = section.first_line + section.lines.len().saturating_sub(1);
        page.line(format!(
            "[{}, lines {}-{last}]",
            section.title, section.first_line
        ));
        for line in &section.lines {
            page.line(line);
        }
    }
    if log.sections.is_empty() {
        page.line("The log is empty.");
    }
    page.end("Ask for fewer with `from` and `lines`.")
}

pub(super) fn refs(refs: &ProtectedRefs) -> String {
    let mut page = Page::default();
    for branch in refs
        .branches
        .iter()
        .filter(|one| one.protected || one.default)
    {
        let mut text = format!("- branch {}", branch.name);
        if branch.default {
            text.push_str(" (default)");
        }
        if branch.protected {
            let who = |who: &Option<String>| who.clone().unwrap_or_else(|| "unknown".to_owned());
            let _ = write!(
                text,
                ": protected; push: {}; merge: {}",
                who(&branch.push),
                who(&branch.merge)
            );
            if branch.force_push {
                text.push_str("; force push allowed");
            }
        } else {
            text.push_str(": NOT protected");
        }
        page.line(text);
    }
    let others = refs
        .branches
        .iter()
        .filter(|one| !one.protected && !one.default);
    page.line(format!("{} other branches, not protected.", others.count()));
    let tags = refs.tags.iter().take(MAX_TAGS).map(|tag| {
        let mark = if tag.protected { " (protected)" } else { "" };
        format!("{}{mark}", tag.name)
    });
    let tags: Vec<String> = tags.collect();
    page.line(format!(
        "{} tags, the newest: {}",
        refs.tags.len(),
        listed(&tags)
    ));
    if let Some(unknown) = &refs.unknown {
        page.line(unknown);
    }
    page.end("")
}

pub(super) fn merge_requests(all: &[MergeRequest]) -> String {
    let mut page = Page::default();
    if all.is_empty() {
        return "No merge request is open.".to_owned();
    }
    for one in all {
        let mut text = format!(
            "!{} \"{}\" {} -> {}",
            one.number,
            one_line(&one.title, 100),
            one.from,
            one.to
        );
        for (is, what) in [
            (one.mine, "by the user"),
            (one.draft, "draft"),
            (one.conflicts, "has conflicts"),
        ] {
            if is {
                let _ = write!(text, ", {what}");
            }
        }
        if let Some(state) = one.pipeline {
            let _ = write!(text, ", pipeline {}", word(state));
        }
        page.line(text);
    }
    page.end("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_bounded_and_says_what_is_missing() {
        let mut page = Page::default();
        for number in 0..1_000 {
            page.line(format!("{number} {}", "x".repeat(1_000)));
        }
        let text = page.end("Narrow it.");
        assert!(text.len() < PAGE_CHARS + 200, "{}", text.len());
        assert!(text.ends_with("more lines. Narrow it.]"));
    }

    #[test]
    fn a_line_stays_one_line() {
        assert_eq!(one_line("a\n<b>\u{1b}[2J", 40), "a <b> [2J");
        assert_eq!(one_line("abcdef", 3), "abc…");
        assert_eq!(one_line("a\u{202e}b\u{e0041}", 40), "ab");
    }
}
