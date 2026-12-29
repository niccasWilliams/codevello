//! Job logs: thousands of lines, of which a few dozen say what went wrong.
//!
//! The log is read once, line by line, and reduced by rules, without a model: the command that
//! failed, the error with its surroundings, and the end. Every line keeps the number it has in
//! the whole log, so that more can be asked for. Nothing leaves here with a credential in it that
//! can be recognised.

mod diagnose;
mod read;
mod reduce;
mod secrets;

use crate::client::{locked, Client};
use crate::error::ForgeError;
use crate::jobs::Job;
use crate::pipelines::RunState;
use codevello_core::SecretRedactor;
use read::Reader;
use reqwest::header::CONTENT_RANGE;
use reqwest::{Response, StatusCode};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::Mutex as Gate;

/// GitLab itself stops at 100 MB unless told otherwise, and runners at 4.
const MAX_LOG_BYTES: u64 = 128 * 1024 * 1024;
/// Logs kept for further questions.
const MAX_KEPT_LOGS: usize = 4;
/// Lines handed out for one question.
const MAX_ASKED: usize = 500;
const DEFAULT_ASKED: usize = 100;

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
}

/// Lines that follow each other in the log: the first has the number `first_line`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub title: String,
    pub reason: Reason,
    pub first_line: usize,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    Error,
    Command,
    End,
    Asked,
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

fn reduced(job: u64, reader: &Reader, facts: &Facts, redactor: &SecretRedactor) -> JobLog {
    let lines = reader.lines();
    let clean = |text: &str| secrets::clean(redactor, text);
    let found = diagnose::diagnose(&lines, facts);
    let keep = found.as_ref().and_then(|found| found.at);
    let mut sections = reduce::reduce(&lines, facts.state, keep);
    for line in sections.iter_mut().flat_map(|section| &mut section.lines) {
        *line = clean(line);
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
    let texts = wanted
        .enumerate()
        .take_while(|(offset, line)| line.number == first_line + offset)
        .map(|(_, line)| secrets::clean(redactor, &line.text));
    let section = Section {
        title: "Lines from the log".to_owned(),
        reason: Reason::Asked,
        first_line,
        lines: texts.collect(),
    };
    Ok(JobLog {
        job,
        total_lines: reader.total(),
        complete: facts.state.is_over() && reader.is_whole(),
        sections: vec![section],
        diagnosis: None,
    })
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
        let facts = Facts::from(&self.job(project, job).await?);
        let reader = self.logs.reader((project, job), &self.redactor);
        let mut reader = reader.lock().await;
        if !reader.is_final() {
            match self.read_on(project, job, &mut reader).await {
                // A job that never ran has no log, and that is what its state explains.
                Err(ForgeError::NotFound(_)) if from.is_none() && reader.total() == 0 => {}
                read => read?,
            }
            if facts.state.is_over() && reader.total() > 0 {
                reader.finish();
            }
        }
        match from {
            Some(from) => {
                let count = lines.unwrap_or(DEFAULT_ASKED);
                asked(job, &reader, &facts, &self.redactor, from, count)
            }
            None => Ok(reduced(job, &reader, &facts, &self.redactor)),
        }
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
