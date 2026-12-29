//! Notices a model that repeats what has just failed, long before the limit on rounds does.

use codevello_llm::ToolCall;
use codevello_tools::AnswerOption;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The same call with the same outcome: the second time the model is told, the third time the
/// user is asked.
const REPEATS_TO_ASK: usize = 3;
/// Looks at background commands without any news. More than for other calls, since something may
/// have happened each time.
const IDLE_LOOKS_TO_ASK: usize = 10;
/// Rounds in a row in which nothing worked, even if each one tried something else.
const FAILED_ROUNDS_TO_ASK: usize = 6;
/// Rounds without a word to the user before the model is reminded of them: soon at the start of a
/// turn, when nobody knows yet what it is doing, and later less often.
const SILENT_START: usize = 2;
const SILENT_ROUNDS: usize = 4;
pub(crate) const SPEAK_UP: &str =
    "[The user has read nothing from you for a while. Along with your next step, \
    tell them in one short sentence what you found and what you are doing.]";
/// For a turn that did its work and then ended without an answer.
pub(crate) const REPORT: &str =
    "[You were about to end without a word, and the user reads neither your calls nor their \
    output. Tell them the result now: what you found or changed, how it was checked, and what is \
    left for them to do, if anything.]";
const STOP: &str = "Stop here";
const GO_ON: &str = "Try another way";

const HINT: &str = "[You made this very call before and nothing has changed since. Do not repeat \
    it: use what you know, or try something else.]";

const WAIT: &str = "[Nothing has happened since you last looked. Leave out `wait_secs`: the call \
    then returns as soon as something ends, and costs one step instead of many.]";

/// How a tool call went, as far as it matters for a loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    Failed,
    /// It only read something. Reading the same again brings nothing new.
    Read,
    /// It worked and may have changed something, so earlier attempts may work now.
    Progress,
    /// It waited for something or heard news of it. However often: time has passed.
    Waited,
    /// It looked for news and there was none.
    Polled,
}

/// What one turn has tried so far.
#[derive(Debug, Default)]
pub(crate) struct Attempts {
    seen: HashMap<u64, usize>,
    idle_looks: usize,
    failed_rounds: usize,
    silent_rounds: usize,
    /// The user has read something in this turn, or the model was reminded of them.
    has_begun: bool,
    asked_for_report: bool,
    round_worked: bool,
    /// The call that was made once too often, if there is one.
    stuck_on: Option<(String, usize)>,
}

impl Attempts {
    /// Notes a call and its answer. Returns what to tell the model along with the answer.
    pub fn note(&mut self, call: &ToolCall, answer: &str, effect: Effect) -> Option<&'static str> {
        self.round_worked |= effect != Effect::Failed;
        match effect {
            Effect::Progress => {
                self.seen.clear();
                self.idle_looks = 0;
                return None;
            }
            Effect::Waited => {
                self.idle_looks = 0;
                return None;
            }
            Effect::Polled => {
                self.idle_looks += 1;
                if self.idle_looks >= IDLE_LOOKS_TO_ASK {
                    self.stuck_on = Some((call.name.clone(), IDLE_LOOKS_TO_ASK));
                }
                return Some(WAIT);
            }
            Effect::Failed | Effect::Read => {}
        }
        let mut hasher = DefaultHasher::new();
        (&call.name, call.arguments.to_string(), answer).hash(&mut hasher);
        let count = self.seen.entry(hasher.finish()).or_default();
        *count += 1;
        if *count >= REPEATS_TO_ASK {
            self.stuck_on = Some((call.name.clone(), REPEATS_TO_ASK));
        }
        (*count > 1).then_some(HINT)
    }

    /// Notes what the model wrote to the user. Returns a reminder once it has long been nothing.
    pub fn heard(&mut self, words: &str) -> Option<&'static str> {
        self.silent_rounds += 1;
        if !words.trim().is_empty() {
            self.silent_rounds = 0;
            self.has_begun = true;
        }
        let most = if self.has_begun {
            SILENT_ROUNDS
        } else {
            SILENT_START
        };
        let is_due = self.silent_rounds >= most;
        if is_due {
            self.silent_rounds = 0;
            self.has_begun = true;
        }
        is_due.then_some(SPEAK_UP)
    }

    /// Whether a model that ends without a word may be asked for a report: only once.
    pub fn ask_for_report(&mut self) -> bool {
        !std::mem::replace(&mut self.asked_for_report, true)
    }

    /// Ends a round. Returns the question for the user when the turn goes round in circles.
    pub fn round_ended(&mut self) -> Option<String> {
        if std::mem::take(&mut self.round_worked) {
            self.failed_rounds = 0;
        } else {
            self.failed_rounds += 1;
        }
        let problem = if let Some((tool, times)) = &self.stuck_on {
            format!("The model has called `{tool}` {times} times with the same outcome.")
        } else if self.failed_rounds >= FAILED_ROUNDS_TO_ASK {
            format!("Nothing the model tried in the last {FAILED_ROUNDS_TO_ASK} steps worked.")
        } else {
            return None;
        };
        *self = Self::default();
        Some(format!(
            "{problem} How should it go on? You can also tell it in your own words."
        ))
    }

    /// Forgets what was read: the results are no longer in the history.
    pub fn forget(&mut self) {
        self.seen.clear();
    }
}

pub(crate) fn ways_on() -> Vec<AnswerOption> {
    let option = |label: &str, description: &str| AnswerOption {
        label: label.into(),
        description: Some(description.into()),
    };
    vec![
        option(GO_ON, "The model is told to leave this approach"),
        option(STOP, "Ends the turn; what was changed so far stays"),
    ]
}

/// What the model is told of the user's answer. `None` ends the turn, as no answer does.
pub(crate) fn go_on(answer: Option<&str>) -> Option<String> {
    let answer = answer.map(str::trim).filter(|answer| !answer.is_empty())?;
    match answer {
        STOP => None,
        GO_ON => Some(
            "[You are going round in circles. The user asks you to leave this approach and try \
             another way, or to say what you need.]"
                .to_owned(),
        ),
        words => Some(format!(
            "[You were going round in circles, so the user was asked how to go on and answered: \
             {words}]"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use Effect::{Failed, Polled, Progress, Read, Waited};

    fn call(path: &str) -> ToolCall {
        ToolCall {
            id: "id".into(),
            name: "edit_file".into(),
            arguments: json!({ "path": path }),
            argument_error: None,
        }
    }

    #[test]
    fn the_same_outcome_is_pointed_out_once_and_then_asked_about() {
        for effect in [Failed, Read] {
            let mut attempts = Attempts::default();
            let mut rounds = Vec::new();
            for _ in 0..4 {
                let hint = attempts.note(&call("a"), "same", effect).is_some();
                rounds.push((hint, attempts.round_ended().is_some()));
            }
            // After the question everything counts from the start.
            let expected = [(false, false), (true, false), (true, true), (false, false)];
            assert_eq!(rounds, expected, "{effect:?}");
        }
    }

    #[test]
    fn other_arguments_other_answers_and_progress_are_no_loop() {
        let mut attempts = Attempts::default();
        for step in 0..12 {
            let (path, answer) = (format!("{}", step % 6), format!("{}", step / 6));
            assert_eq!(attempts.note(&call(&path), &answer, Read), None);
            assert_eq!(attempts.round_ended(), None);
        }
        for _ in 0..12 {
            assert_eq!(attempts.note(&call("a"), "tests fail", Failed), None);
            assert_eq!(attempts.note(&call("b"), "wrote", Progress), None);
            assert_eq!(attempts.round_ended(), None);
        }
    }

    #[test]
    fn looking_for_news_is_a_loop_later_than_the_rest_and_waiting_is_none() {
        let mut attempts = Attempts::default();
        for look in 1..=IDLE_LOOKS_TO_ASK {
            assert_eq!(attempts.note(&call("a"), "c1 runs", Polled), Some(WAIT));
            let asks = attempts.round_ended().is_some();
            assert_eq!(asks, look == IDLE_LOOKS_TO_ASK);
        }
        for _ in 0..3 * IDLE_LOOKS_TO_ASK {
            assert_eq!(attempts.note(&call("a"), "c1 runs", Polled), Some(WAIT));
            assert_eq!(attempts.note(&call("a"), "c1 runs", Waited), None);
            assert_eq!(attempts.round_ended(), None);
        }
    }

    #[test]
    fn rounds_that_all_fail_are_asked_about_however_different() {
        let mut attempts = Attempts::default();
        for step in 1..=FAILED_ROUNDS_TO_ASK {
            attempts.note(&call(&step.to_string()), "no", Failed);
            let asks = attempts.round_ended().is_some();
            assert_eq!(asks, step == FAILED_ROUNDS_TO_ASK);
        }
    }

    #[test]
    fn a_silent_model_is_reminded_soon_at_the_start_and_later_less_often() {
        let reminded = |words: &[&str]| {
            let mut attempts = Attempts::default();
            let due = words.iter().map(|words| attempts.heard(words).is_some());
            due.collect::<Vec<_>>()
        };
        let expected = [false, true, false, false, false, true];
        assert_eq!(reminded(&["", " \n", "", "", "", ""]), expected);
        let expected = [false, false, false, false, true];
        assert_eq!(reminded(&["I look.", "", "", "", ""]), expected);
    }

    #[test]
    fn stopping_or_not_answering_ends_the_turn() {
        for answer in [None, Some(""), Some(" "), Some(STOP)] {
            assert_eq!(go_on(answer), None, "{answer:?}");
        }
        assert!(go_on(Some(GO_ON)).is_some_and(|told| told.contains("another way")));
        assert!(go_on(Some("use sed")).is_some_and(|told| told.contains("use sed")));
    }
}
