//! Job logs: thousands of lines, of which a few dozen say what went wrong.
//!
//! The log is read once, line by line, and reduced by rules, without a model: the command that
//! failed, the error with its surroundings, and the end. Every line keeps the number it has in
//! the whole log, so that more can be asked for. Nothing leaves here with a credential in it that
//! can be recognised.
//!
//! Beside the text of a line goes what a page needs to draw it: what the line is, the colours it
//! was written in, and the sections of the runner with how long each took. Colours are numbers
//! and places, never the escape sequences themselves.

mod diagnose;
mod read;
mod reduce;
mod secrets;

use crate::client::{locked, Client};
use crate::error::ForgeError;
use crate::jobs::Job;
use crate::pipelines::RunState;
use codevello_core::SecretRedactor;
pub use read::{Colour, Run, Style};
use read::{Line, Reader};
use reqwest::header::CONTENT_RANGE;
use reqwest::{Response, StatusCode};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{Mutex as Gate, OwnedMutexGuard};

/// GitLab itself stops at 100 MB unless told otherwise, and runners at 4.
const MAX_LOG_BYTES: u64 = 128 * 1024 * 1024;
/// Logs kept for further questions.
const MAX_KEPT_LOGS: usize = 4;
/// Lines handed out for one question.
const MAX_ASKED: usize = 500;
const DEFAULT_ASKED: usize = 100;
/// Lines handed out for something that was looked for; how many there are is said beside them.
const MAX_FOUND: usize = 200;
const MAX_TITLE_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobLog {
    pub job: u64,
    pub total_lines: usize,
    /// The job is over and its whole log was looked at.
    pub complete: bool,
    pub sections: Vec<Section>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnosis: Option<Diagnosis>,
    /// What the runner did, in order, as far as the log marks it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// How many lines have what was looked for. Of many, only the first are in `sections`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found: Option<usize>,
}

/// Lines that follow each other in the log: the first has the number `first_line`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub title: String,
    pub reason: Reason,
    pub first_line: usize,
    pub lines: Vec<String>,
    /// One for every line, or none if no line has anything to mark.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Error,
    Command,
    End,
    Asked,
    Found,
}

/// What a line is, where its words tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// The runner shows the command it is about to run.
    Command,
    Error,
    Warning,
}

/// How a line is drawn: what it is, and the colours it was written in.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Mark {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
}

impl Mark {
    fn of(line: &Line) -> Self {
        Self {
            kind: reduce::kind(line),
            runs: line.runs.clone(),
        }
    }
}

/// A part of the job as the runner marks it in the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    /// As the runner names it: `step_script`.
    pub name: String,
    pub title: String,
    pub first_line: usize,
    pub lines: usize,
    /// How long it took. Missing while it goes on, and where the log does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
}

/// What it most likely is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnosis {
    pub text: String,
    /// Counts from 1; 0 if it is known from the job and not from a line.
    pub line: usize,
}

/// What GitLab says about the job besides its log.
#[derive(Debug, Clone)]
pub struct Facts {
    pub state: RunState,
    pub failure: Option<String>,
    pub tags: Vec<String>,
}

impl From<&Job> for Facts {
    fn from(job: &Job) -> Self {
        Self {
            state: job.state,
            failure: job.failure.clone(),
            tags: job.tags.clone(),
        }
    }
}

/// `text` without anything that looks like a credential.
pub(crate) fn clean(redactor: &SecretRedactor, text: &str) -> String {
    secrets::clean(redactor, text)
}

/// Reduces a log that is at hand.
pub fn reduce(job: u64, log: &[u8], facts: &Facts, redactor: &SecretRedactor) -> JobLog {
    let mut reader = Reader::new(redactor.clone());
    reader.feed(log);
    reduced(job, &reader, facts, redactor)
}

/// Takes the credentials out of a section. A line that loses something loses its colours too:
/// where they were is no longer where they would be drawn.
fn hide(section: &mut Section, redactor: &SecretRedactor) {
    for (line, mark) in section.lines.iter_mut().zip(&mut section.marks) {
        let clean = secrets::clean(redactor, line);
        if clean != *line {
            mark.runs.clear();
            *line = clean;
        }
    }
    if section.marks.iter().all(|mark| *mark == Mark::default()) {
        section.marks.clear();
    }
}

/// The sections of the runner. The heading of one it does not know is the line it begins with.
fn steps(reader: &Reader, lines: &[Cow<Line>], redactor: &SecretRedactor) -> Vec<Step> {
    let heading = |first: usize| {
        let at = lines
            .binary_search_by_key(&first, |line| line.number)
            .ok()?;
        let text = secrets::clean(redactor, lines[at].text.trim());
        (!text.is_empty()).then(|| text.chars().take(MAX_TITLE_CHARS).collect::<String>())
    };
    let step = |marked: &read::Marked| {
        let known = step_title(&marked.name).map(str::to_owned);
        let title = known.or_else(|| heading(marked.first));
        Step {
            title: title.unwrap_or_else(|| marked.name.replace('_', " ")),
            name: marked.name.clone(),
            first_line: marked.first,
            lines: marked.last.unwrap_or(reader.total()).max(marked.first) + 1 - marked.first,
            seconds: marked.seconds,
        }
    };
    reader.marked().iter().map(step).collect()
}

/// What the sections of the runner are, in plain words.
fn step_title(name: &str) -> Option<&'static str> {
    Some(match name {
        "resolve_secrets" => "Getting secrets",
        "prepare_executor" => "Preparing the runner",
        "prepare_script" => "Preparing the environment",
        "get_sources" => "Getting the sources",
        "restore_cache" => "Restoring the cache",
        "download_artifacts" => "Getting artifacts of earlier jobs",
        "step_script" | "build_script" | "user_script" => "The script",
        "release" => "Creating the release",
        "after_script" => "After the script",
        "archive_cache" | "archive_cache_on_failure" => "Saving the cache",
        "upload_artifacts_on_success" | "upload_artifacts_on_failure" => "Keeping artifacts",
        "cleanup_file_variables" => "Cleaning up",
        _ => return None,
    })
}

fn reduced(job: u64, reader: &Reader, facts: &Facts, redactor: &SecretRedactor) -> JobLog {
    let lines = reader.lines();
    let clean = |text: &str| secrets::clean(redactor, text);
    let found = diagnose::diagnose(&lines, facts);
    let keep = found.as_ref().and_then(|found| found.at);
    let mut sections = reduce::reduce(&lines, facts.state, keep);
    for section in &mut sections {
        hide(section, redactor);
    }
    let line = keep.map_or(0, |at| lines[at].number);
    JobLog {
        job,
        total_lines: reader.total(),
        complete: facts.state.is_over() && reader.is_whole(),
        sections,
        diagnosis: found.map(|found| Diagnosis {
            text: clean(&found.text),
            line,
        }),
        steps: steps(reader, &lines, redactor),
        found: None,
    }
}

fn asked(
    job: u64,
    reader: &Reader,
    facts: &Facts,
    redactor: &SecretRedactor,
    from: usize,
    count: usize,
) -> Result<JobLog, ForgeError> {
    let from = from.max(1);
    let end = from.saturating_add(count.clamp(1, MAX_ASKED));
    let lines = reader.lines();
    let mut wanted = lines
        .iter()
        .filter(|line| (from..end).contains(&line.number))
        .peekable();
    let Some(first_line) = wanted.peek().map(|line| line.number) else {
        return Err(ForgeError::NotFound(if from > reader.total() {
            format!("The log has {} lines.", reader.total())
        } else {
            "This part of a very long log is not kept. Open the job in GitLab to see it.".into()
        }));
    };
    // A gap would shift the numbers of all lines after it.
    let wanted = wanted
        .enumerate()
        .take_while(|(offset, line)| line.number == first_line + offset)
        .map(|(_, line)| line);
    let wanted: Vec<&Cow<Line>> = wanted.collect();
    let mut section = Section {
        title: "Lines from the log".to_owned(),
        reason: Reason::Asked,
        first_line,
        lines: wanted.iter().map(|line| line.text.clone()).collect(),
        marks: wanted.iter().map(|line| Mark::of(line)).collect(),
    };
    hide(&mut section, redactor);
    Ok(JobLog {
        job,
        total_lines: reader.total(),
        complete: facts.state.is_over() && reader.is_whole(),
        sections: vec![section],
        diagnosis: None,
        steps: steps(reader, &lines, redactor),
        found: None,
    })
}

/// The lines that have `needle` in them, whatever its case.
fn found(
    job: u64,
    reader: &Reader,
    facts: &Facts,
    redactor: &SecretRedactor,
    needle: &str,
) -> JobLog {
    let needle = needle.trim().to_lowercase();
    let lines = reader.lines();
    // Looked for in what is shown. What is hidden cannot be found, and so not be guessed at
    // letter by letter. Only a line that may show it is cleaned, which is the slow part.
    let hidden = "[redacted]".contains(&needle);
    let has = |line: &&Cow<Line>| {
        let may = hidden || line.text.to_lowercase().contains(&needle);
        may && secrets::clean(redactor, &line.text)
            .to_lowercase()
            .contains(&needle)
    };
    let mut sections: Vec<Section> = Vec::new();
    let mut count = 0;
    for line in lines.iter().filter(|_| !needle.is_empty()).filter(has) {
        count += 1;
        if count > MAX_FOUND {
            continue;
        }
        let follows = |last: &&mut Section| last.first_line + last.lines.len() == line.number;
        match sections.last_mut().filter(follows) {
            Some(last) => {
                last.lines.push(line.text.clone());
                last.marks.push(Mark::of(line));
            }
            None => sections.push(Section {
                title: "Found".to_owned(),
                reason: Reason::Found,
                first_line: line.number,
                lines: vec![line.text.clone()],
                marks: vec![Mark::of(line)],
            }),
        }
    }
    for section in &mut sections {
        hide(section, redactor);
    }
    JobLog {
        job,
        total_lines: reader.total(),
        complete: facts.state.is_over() && reader.is_whole(),
        sections,
        diagnosis: None,
        steps: steps(reader, &lines, redactor),
        found: Some(count),
    }
}

struct KeptLog {
    used: Instant,
    reader: Arc<Gate<Reader>>,
}

/// Logs that were read. That of a running job is continued where it ended.
#[derive(Default)]
pub(crate) struct Logs(Mutex<HashMap<(u64, u64), KeptLog>>);

impl Logs {
    fn reader(&self, at: (u64, u64), redactor: &SecretRedactor) -> Arc<Gate<Reader>> {
        let mut kept = locked(&self.0);
        if kept.len() >= MAX_KEPT_LOGS && !kept.contains_key(&at) {
            let oldest = kept.iter().min_by_key(|(_, log)| log.used);
            if let Some(oldest) = oldest.map(|(at, _)| *at) {
                kept.remove(&oldest);
            }
        }
        let log = kept.entry(at).or_insert_with(|| KeptLog {
            used: Instant::now(),
            reader: Arc::new(Gate::new(Reader::new(redactor.clone()))),
        });
        log.used = Instant::now();
        log.reader.clone()
    }
}

impl Client {
    /// The parts of a job's log that matter or, with `from`, those lines as they are.
    pub async fn log(
        &self,
        project: u64,
        job: u64,
        from: Option<usize>,
        lines: Option<usize>,
    ) -> Result<JobLog, ForgeError> {
        let (facts, reader) = self.log_read(project, job, from.is_none()).await?;
        match from {
            Some(from) => {
                let count = lines.unwrap_or(DEFAULT_ASKED);
                asked(job, &reader, &facts, &self.redactor, from, count)
            }
            None => Ok(reduced(job, &reader, &facts, &self.redactor)),
        }
    }

    /// The lines of a job's log that have `needle` in them, and how many there are.
    pub async fn log_with(
        &self,
        project: u64,
        job: u64,
        needle: &str,
    ) -> Result<JobLog, ForgeError> {
        let (facts, reader) = self.log_read(project, job, true).await?;
        Ok(found(job, &reader, &facts, &self.redactor, needle))
    }

    /// The log of a job as far as it is written, read on from where it was left. With
    /// `may_be_missing`, a job that never ran has an empty log.
    async fn log_read(
        &self,
        project: u64,
        job: u64,
        may_be_missing: bool,
    ) -> Result<(Facts, OwnedMutexGuard<Reader>), ForgeError> {
        let facts = Facts::from(&self.job(project, job).await?);
        let reader = self.logs.reader((project, job), &self.redactor);
        let mut reader = reader.lock_owned().await;
        if !reader.is_final() {
            match self.read_on(project, job, &mut reader).await {
                // A job that never ran has no log, and that is what its state explains.
                Err(ForgeError::NotFound(_)) if may_be_missing && reader.total() == 0 => {}
                read => read?,
            }
            if facts.state.is_over() && reader.total() > 0 {
                reader.finish();
            }
        }
        Ok((facts, reader))
    }

    /// The lines of a log as they are, and whether that is all of it. Credentials in them are
    /// not hidden, so they must not go anywhere.
    pub(crate) async fn log_lines(
        &self,
        project: u64,
        job: u64,
        state: RunState,
    ) -> Result<(Vec<String>, bool), ForgeError> {
        let reader = self.logs.reader((project, job), &self.redactor);
        let mut reader = reader.lock().await;
        if !reader.is_final() {
            self.read_on(project, job, &mut reader).await?;
            if state.is_over() && reader.total() > 0 {
                reader.finish();
            }
        }
        let lines = reader.lines();
        let lines = lines.iter().map(|line| line.text.clone()).collect();
        Ok((lines, state.is_over() && reader.is_whole()))
    }

    async fn read_on(&self, project: u64, job: u64, reader: &mut Reader) -> Result<(), ForgeError> {
        let Some(mut response) = self.trace(project, job, reader.bytes()).await? else {
            return Ok(());
        };
        if reader.bytes() > 0 && !continues(&response, reader.bytes()) {
            *reader = Reader::new(self.redactor.clone());
        }
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.offline(&error))?
        {
            reader.feed(&chunk);
            if reader.bytes() > MAX_LOG_BYTES {
                reader.cut();
                break;
            }
        }
        Ok(())
    }
}

/// Whether an answer begins at byte `from`. Many servers send the whole log all the same.
fn continues(response: &Response, from: u64) -> bool {
    let range = response.headers().get(CONTENT_RANGE);
    let range = range.and_then(|range| range.to_str().ok());
    response.status() == StatusCode::PARTIAL_CONTENT
        && range.is_some_and(|range| range.starts_with(&format!("bytes {from}-")))
}

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;
