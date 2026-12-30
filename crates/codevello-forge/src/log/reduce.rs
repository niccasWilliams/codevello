//! Which lines of a log matter.

use super::read::{Line, Part};
use super::{Kind, Mark, Reason, Section};
use crate::pipelines::RunState;
use regex::Regex;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ops::{Range, RangeInclusive};
use std::sync::LazyLock;

/// What all sections together come to at most.
const MAX_LINES: usize = 150;
const MAX_ERROR_LINES: usize = 90;
/// For lines that only sound like an error, beside real ones and without any.
const MAX_WEAK_LINES: usize = 12;
const MAX_WEAK_LINES_ALONE: usize = 40;
/// For errors before the command that failed.
const MAX_EARLIER_LINES: usize = 10;
/// Lines looked at for errors, from the end: further back it is no longer about this failure.
const MAX_LOOKED_AT: usize = 60_000;
/// How much a line sounds like the reason: it says so, it reports an error, it only mentions one.
const DECISIVE_WEIGHT: u8 = 3;
const STRONG_WEIGHT: u8 = 2;
const WEAK_WEIGHT: u8 = 1;
const COMMAND_LINES: usize = 3;
/// The last lines of the script, and of the log after it.
const SCRIPT_END: usize = 15;
const LOG_END: usize = 4;
/// The end of a log in which nothing failed.
const CALM_END: usize = 40;
const BEFORE_ERROR: usize = 2;
const AFTER_ERROR: usize = 5;
/// How far above an exception its trace is looked for, and how much of it is shown.
const TRACE_REACH: usize = 200;
const TRACE_LINES: usize = 14;
/// Lines of the same form in a row, of which the first and the last are enough.
const REPEATS: usize = 3;

type Lines<'a> = [Cow<'a, Line>];

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

/// Mentions an error to say that there is none, or is a name with such a word in it.
static HARMLESS: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?ix) \b(?:0|no|without)\s+(?:\w+\s+)?(?:errors?|failures?|failed|warnings?|problems?)\b
        | \b(?:errors?|failures?|failed)\s*[:=]\s*0\b
        | \b(?:PASSED|passed|SKIPPED|XFAIL)\b\s*(?:\[\s*\d+%\s*\])?\s*$
        | ^\s*(?:ok|✓|✔|√|PASS)\s
        | \.\.\.\s*ok\s*$
        | DeprecationWarning | npm\s+warn | ^\s*(?:warning|warn|info|debug|note)\b
        | \|\|\s*true | set\s+-e",
    )
});
/// The line itself says that this is what stopped it.
static DECISIVE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?x) ^E\s{2,}\S
        | ^(?:FAILED|ERROR)\s\S+(?:::|\.py)
        | ^(?:[A-Za-z_][\w$]*\.)*[A-Z]\w*(?:Error|Exception|Exit|Interrupt)\b(?::|$)
        | \berror(?:\[E\d+\]|\sTS\d+|\s?C\d{4}|\sCS\d{4})
        | ^npm\s(?:ERR!|error)\s(?:code|\d{3}|notarget|Missing|Cannot)
        | panicked\sat | ^panic: | ^fatal: | ^FATAL\b
        | BUILD\sFAILURE | BUILD\sFAILED | ^\[ERROR\]\s\S+\.java
        | ^Error:\s | ^ERROR:\s
        | \bAssertionError\b | Segmentation\sfault | Out\sof\smemory | ^Killed$
        | (?:command\snot\sfound|:\snot\sfound)$
        | ^---\sFAIL: | ^\s*●\s.+\s›\s | ^\s+\d+\)\s.+:$",
    )
});
static STRONG: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?x) (?i:^\s*(?:\S+\s)?(?:error|fatal|failed|failure)\b\s*[:!])
        | :\s(?:fatal\s)?error:\s
        | \bFAIL(?:ED|URE)?\b | Exception\sin\sthread | ^Caused\sby: | ^Traceback\s
        | undefined\sreference | No\ssuch\sfile\sor\sdirectory | Permission\sdenied
        | unbound\svariable | Unhandled\s",
    )
});
static WEAK: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?ix) \b(?:errors?|failed|failure|cannot|can't|could\snot|couldn't|unable\sto|denied|refused|rejected
        |not\sfound|invalid|missing|timed\sout|timeout|aborted|mismatch|conflict|unauthori[sz]ed|forbidden)\b",
    )
});
/// The runner's own last word, which belongs to the end.
static VERDICT: LazyLock<Regex> = LazyLock::new(|| regex(r"^ERROR: Job failed"));
/// Says of itself that it warns.
static WARNING: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?x) ^\s*(?:\S+\s)?\[?(?i:warn(?:ing)?)\b\s*[:!\]]
        | \bWARNING\b | Warning: | ^npm\s(?:warn|WARN)\b",
    )
});
static PROGRESS: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?x) (?:^|\s)\d{1,3}(?:\.\d+)?\s?%
        | [\#=█━▉╸.\-]{12,}
        | ^\s*[0-9a-f]{12}:\s
        | ^\s*(?:Downloading|Downloaded|Collecting|Extracting|Unpacking|Fetching|Receiving|Preparing\sto\sunpack
          |Selecting\spreviously|Get:\d+|Hit:\d+|Using\scached|Requirement\salready|Compiling|Setting\sup)\b",
    )
});
static VARYING: LazyLock<Regex> = LazyLock::new(|| regex(r"\b[0-9a-f]{7,64}\b|\d+"));

/// The part of a log a failure is looked for in.
pub(super) struct Failing {
    /// The command that ran last.
    pub command: Option<usize>,
    pub range: Range<usize>,
}

impl Failing {
    pub fn find(lines: &Lines) -> Self {
        let last = |wanted: &dyn Fn(&Line) -> bool| lines.iter().rposition(|line| wanted(line));
        let command = last(&|line| line.command && line.part == Part::Script).or_else(|| {
            // Without any marker the script cannot be told apart.
            let marked = lines.iter().any(|line| line.part == Part::Script);
            (!marked)
                .then(|| last(&|line| line.command && line.part != Part::AfterScript))
                .flatten()
        });
        let script = || lines.iter().position(|line| line.part == Part::Script);
        let start = command.or_else(script).unwrap_or(0);
        Self {
            command,
            range: start.max(lines.len().saturating_sub(MAX_LOOKED_AT))..lines.len(),
        }
    }
}

/// How much a line sounds like the reason of a failure.
pub(super) fn weight(line: &Line) -> u8 {
    let text = line.text.as_str();
    if line.part == Part::AfterScript || line.command || VERDICT.is_match(text) {
        return 0;
    }
    if DECISIVE.is_match(text) {
        return DECISIVE_WEIGHT;
    }
    if HARMLESS.is_match(text) || !WEAK.is_match(text) && !STRONG.is_match(text) {
        return 0;
    }
    if STRONG.is_match(text) {
        STRONG_WEIGHT
    } else {
        WEAK_WEIGHT
    }
}

/// What a line is, for whoever draws it. An error is a line that reports one, not one that
/// only mentions the word.
pub(super) fn kind(line: &Line) -> Option<Kind> {
    let text = line.text.as_str();
    if line.command {
        Some(Kind::Command)
    } else if VERDICT.is_match(text) || weight(line) >= STRONG_WEIGHT {
        Some(Kind::Error)
    } else if WARNING.is_match(text) {
        Some(Kind::Warning)
    } else {
        None
    }
}

fn form(text: &str) -> String {
    VARYING.replace_all(text.trim(), "#").into_owned()
}

/// Lines that say nothing on their own: progress, and all but the first and last of a row of
/// lines that have the same form.
fn noise(lines: &Lines) -> Vec<bool> {
    let mut noise = vec![false; lines.len()];
    let mut start = 0;
    let mut current: Option<String> = None;
    for at in 0..=lines.len() {
        let next = lines.get(at).map(|line| form(&line.text));
        if next.is_some() && next == current {
            continue;
        }
        let run = start..at;
        if run.len() >= REPEATS {
            noise[run.start + 1..run.end - 1].fill(true);
        }
        (start, current) = (at, next);
    }
    for (noise, line) in noise.iter_mut().zip(lines) {
        *noise |= weight(line) < DECISIVE_WEIGHT && PROGRESS.is_match(&line.text);
    }
    noise
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    Command,
    Error,
    /// Sounds like an error, no more.
    Hint,
    /// An error before the command that failed.
    Earlier,
    End,
}

impl Why {
    fn title(self, failed: bool) -> (&'static str, Reason) {
        match self {
            Self::Command => ("The command that failed", Reason::Command),
            Self::Error => ("The error", Reason::Error),
            Self::Hint => ("Perhaps part of it", Reason::Error),
            Self::Earlier => ("Said earlier in the job", Reason::Error),
            Self::End if failed => ("The end", Reason::End),
            Self::End => ("The end of the log", Reason::End),
        }
    }
}

/// Which lines are shown, and why.
struct Chosen<'a, 'b> {
    lines: &'a Lines<'b>,
    noise: Vec<bool>,
    kept: BTreeMap<usize, Why>,
}

impl Chosen<'_, '_> {
    fn is_empty_line(&self, at: usize) -> bool {
        self.lines[at].text.trim().is_empty()
    }

    /// Adds what of `range` says something, as long as fewer than `limit` lines are chosen.
    fn add(&mut self, range: Range<usize>, reason: Why, limit: usize) {
        for at in range {
            if self.kept.len() >= limit {
                return;
            }
            if !self.noise[at] && !self.is_empty_line(at) {
                self.kept.entry(at).or_insert(reason);
            }
        }
    }

    /// The last `count` lines of `range` that say something.
    fn add_end(&mut self, range: Range<usize>, count: usize, limit: usize) {
        let telling = |at: &usize| !self.noise[*at] && !self.is_empty_line(*at);
        let mut last: Vec<usize> = range.rev().filter(telling).take(count).collect();
        last.reverse();
        for at in last {
            self.add(at..at + 1, Why::End, limit);
        }
    }

    /// Adds the line `at`, always, with its surroundings.
    fn add_error(&mut self, at: usize, why: Why, within: &Range<usize>, limit: usize) {
        self.kept.insert(at, why);
        if let Some(trace) = self.trace_above(at, within) {
            self.add(trace..trace + 1, why, limit);
            let near = at.saturating_sub(TRACE_LINES).max(trace);
            self.add(near..at, why, limit);
        }
        let before = at.saturating_sub(BEFORE_ERROR).max(within.start);
        self.add(before..at, why, limit);
        let after = (at + 1 + AFTER_ERROR).min(within.end);
        self.add(at + 1..after, why, limit);
    }

    /// Where the trace of the exception in line `at` begins, if it ends one.
    fn trace_above(&self, at: usize, within: &Range<usize>) -> Option<usize> {
        let is_indented = |at: usize| self.lines[at].text.starts_with([' ', '\t']);
        if at == 0 || is_indented(at) || !is_indented(at - 1) {
            return None;
        }
        let from = at.saturating_sub(TRACE_REACH).max(within.start);
        let begins = |at: &usize| self.lines[*at].text.starts_with("Traceback ");
        (from..at)
            .rev()
            .take_while(|at| is_indented(*at) || begins(at))
            .find(begins)
    }

    /// The errors in `within`, the most telling first, until `limit` lines are chosen.
    fn add_errors(
        &mut self,
        why: Why,
        within: &Range<usize>,
        limit: usize,
        weights: RangeInclusive<u8>,
    ) {
        let mut by_weight: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        // Of errors that say the same, the first is closest to the cause and the last to the end.
        let mut forms: HashMap<String, (usize, usize)> = HashMap::new();
        for at in within.clone() {
            let weight = weight(&self.lines[at]);
            if weights.contains(&weight) {
                let ends = forms.entry(form(&self.lines[at].text)).or_insert((at, at));
                ends.1 = at;
                by_weight.entry(weight).or_default().push(at);
            }
        }
        for errors in by_weight.values().rev() {
            let telling = errors.iter().copied().filter(|&at| {
                let (first, last) = forms[&form(&self.lines[at].text)];
                at == first || at == last
            });
            let telling: Vec<usize> = telling.collect();
            // From both ends inwards: a compiler says it first, a test run last.
            let half = telling.len().div_ceil(2);
            let (first, last) = telling.split_at(half);
            for place in 0..half {
                for at in [first.get(place), last.iter().rev().nth(place)] {
                    if self.kept.len() >= limit {
                        return;
                    }
                    if let Some(&at) = at {
                        self.add_error(at, why, within, limit);
                    }
                }
            }
        }
    }
}

impl Chosen<'_, '_> {
    /// Lines that only sound like an error, from the end backwards.
    fn add_hints(&mut self, within: &Range<usize>) {
        let certain = self.kept.values().any(|why| *why == Why::Error);
        let share = if certain {
            MAX_WEAK_LINES
        } else {
            MAX_WEAK_LINES_ALONE
        };
        let limit = MAX_LINES.min(self.kept.len() + share);
        for at in within.clone().rev() {
            if self.kept.len() >= limit {
                return;
            }
            if weight(&self.lines[at]) == WEAK_WEIGHT && !self.noise[at] {
                self.add(at..(at + 2).min(within.end), Why::Hint, limit);
            }
        }
    }
}

/// The sections to show. The line `keep` is always among them.
pub(super) fn reduce(lines: &Lines, state: RunState, keep: Option<usize>) -> Vec<Section> {
    let failing = Failing::find(lines);
    let noise = noise(lines);
    let mut chosen = Chosen {
        lines,
        noise,
        kept: BTreeMap::new(),
    };
    if state != RunState::Failed {
        chosen.add_end(0..lines.len(), CALM_END, MAX_LINES);
        return chosen.sections(false);
    }
    if let Some(command) = failing.command {
        chosen.kept.insert(command, Why::Command);
        let after = (command + COMMAND_LINES).min(lines.len());
        chosen.add(command + 1..after, Why::Command, COMMAND_LINES);
    }
    let within = &failing.range;
    if let Some(keep) = keep.filter(|&at| !lines[at].command && !VERDICT.is_match(&lines[at].text))
    {
        let around = keep.min(within.start)..within.end;
        chosen.add_error(keep, Why::Error, &around, MAX_ERROR_LINES);
    }
    chosen.add_errors(Why::Error, within, MAX_ERROR_LINES, STRONG_WEIGHT..=u8::MAX);
    let earlier = 0..within.start;
    if !earlier.is_empty() {
        let earlier = earlier
            .start
            .max(within.start.saturating_sub(MAX_LOOKED_AT))..earlier.end;
        let limit = chosen.kept.len() + MAX_EARLIER_LINES;
        chosen.add_errors(Why::Earlier, &earlier, limit, DECISIVE_WEIGHT..=u8::MAX);
    }
    // The end of the script, and that of the log, between which much may be cleaned up.
    let verdict = lines.iter().rposition(|line| VERDICT.is_match(&line.text));
    let is_script = |line: &Cow<Line>| line.part == Part::Script;
    let script_end = lines
        .iter()
        .rposition(is_script)
        .map_or(lines.len(), |at| at + 1);
    let script_end = verdict.map_or(script_end, |verdict| script_end.min(verdict));
    let limit = MAX_LINES - LOG_END;
    chosen.add_end(within.start.min(script_end)..script_end, SCRIPT_END, limit);
    chosen.add_end(script_end..lines.len(), LOG_END, MAX_LINES);
    if let Some(verdict) = verdict {
        chosen.kept.entry(verdict).or_insert(Why::End);
    }
    chosen.add_hints(within);
    chosen.sections(true)
}

impl Chosen<'_, '_> {
    /// Joins neighbours. A gap of a line or two costs less than a section of its own.
    fn sections(mut self, failed: bool) -> Vec<Section> {
        let places: Vec<(usize, Why)> = self.kept.iter().map(|(at, why)| (*at, *why)).collect();
        for pair in places.windows(2) {
            let [(before, reason), (after, _)] = pair else {
                continue;
            };
            let gap = before + 1..*after;
            if gap.len() <= 2 && self.kept.len() + gap.len() <= MAX_LINES {
                for at in gap {
                    self.kept.insert(at, *reason);
                }
            }
        }
        let mut sections: Vec<Section> = Vec::new();
        let mut last: Option<(usize, Why)> = None;
        for (&at, &why) in &self.kept {
            let line = &self.lines[at];
            let joins = last.is_some_and(|(before, of)| {
                // In a log with a gap, neighbours here may be far apart.
                before + 1 == at && of == why && self.lines[before].number + 1 == line.number
            });
            last = Some((at, why));
            if let (true, Some(section)) = (joins, sections.last_mut()) {
                section.lines.push(line.text.clone());
                section.marks.push(Mark::of(line));
                continue;
            }
            let (title, reason) = why.title(failed);
            sections.push(Section {
                title: title.to_owned(),
                reason,
                first_line: line.number,
                lines: vec![line.text.clone()],
                marks: vec![Mark::of(line)],
            });
        }
        sections
    }
}
