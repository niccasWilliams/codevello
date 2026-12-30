//! Keeps the history from carrying the same or outdated text along: every request pays for all
//! of it again.

use crate::loops::SPEAK_UP;
use codevello_llm::{ChatMessage, MessageRole, ToolCall};
use codevello_tools::BuiltinTool;

/// The latest tool results stay as they are: the model is most likely still working with them.
const RECENT_RESULTS: usize = 10;
/// Shorter results are not worth a note in their place.
const LONG_RESULT_CHARS: usize = 2_000;
/// What stays of the beginning and of the end of a shortened result.
const KEPT_CHARS: usize = 300;
/// Shortening changes the part of the request that providers have cached, so it happens rarely
/// and then for much text at once.
const WORTHWHILE_CHARS: usize = 60_000;
/// Few, so that what was freed is not overrated.
const TOKENS_PER_FREED_CHARS: usize = 4;
const SUPERSEDED: &str =
    "[This older result was left out: you read the same lines again later, and the newer result \
    is below.]";

/// Shortens older tool results once there is enough to gain, and returns the number of tokens
/// that saves, roughly. The model can repeat a call whose result it needs again. Pages of files
/// that were read again since go along with them, even recent ones: what is behind the first
/// change is no longer cached anyway.
///
/// Not while a model that thinks is at work: its recorded thoughts are only valid behind an
/// unchanged history, and it would lose those of the running turn. The turn answers the last
/// `prompts` messages of the user, of which all but one came while it ran.
pub(crate) fn shorten_old_results(
    history: &mut [ChatMessage],
    context_window: usize,
    prompts: usize,
) -> usize {
    let start = last_prompts(history, prompts).first().copied();
    let turn = history.get(start.unwrap_or(0)..).unwrap_or_default();
    let has_worked = turn.iter().any(|m| m.role == MessageRole::Tool);
    let is_over = turn.last().is_none_or(|m| m.role == MessageRole::Assistant);
    let is_running = has_worked && !is_over;
    if is_running && turn.iter().any(|message| message.replay.is_some()) {
        return 0;
    }
    let results: Vec<usize> = (0..history.len())
        .filter(|at| history[*at].role == MessageRole::Tool)
        .collect();
    let old = &results[..results.len().saturating_sub(RECENT_RESULTS)];
    let short = |at: &usize| Some((*at, shortened(&history[*at].content)?));
    let mut changes: Vec<(usize, String)> = old.iter().filter_map(short).collect();
    let saves = |history: &[ChatMessage], (at, short): &(usize, String)| {
        history[*at].content.len().saturating_sub(short.len())
    };
    let mut freed: usize = changes.iter().map(|change| saves(history, change)).sum();
    let worthwhile = match context_window {
        0 => WORTHWHILE_CHARS,
        // A quarter of the window, at about three characters a token.
        window => WORTHWHILE_CHARS.min(window / 4 * 3),
    };
    if freed < worthwhile {
        return 0;
    }
    let recent = superseded(history)
        .into_iter()
        .filter(|at| !old.contains(at));
    let recent: Vec<(usize, String)> = recent.map(|at| (at, SUPERSEDED.to_owned())).collect();
    freed += recent
        .iter()
        .map(|change| saves(history, change))
        .sum::<usize>();
    changes.extend(recent);
    for (at, short) in changes {
        history[at].content = short;
    }
    freed / TOKENS_PER_FREED_CHARS
}

/// Where long results of `read_file` are that a later call for the same lines answered anew.
fn superseded(history: &[ChatMessage]) -> Vec<usize> {
    let is_long = |message: &ChatMessage| message.content.chars().count() > LONG_RESULT_CHARS;
    // The latest of each page, and whether it has the text. One that does not may point to an
    // earlier one, which then has to stay.
    let mut latest: Vec<(BuiltinTool, bool)> = Vec::new();
    let mut superseded = Vec::new();
    for (at, message) in history.iter().enumerate().rev() {
        if message.role != MessageRole::Tool {
            continue;
        }
        let call = asked(history, message).filter(|call| call.name == "read_file");
        let Some(page) = call.and_then(|c| BuiltinTool::parse(&c.name, &c.arguments).ok()) else {
            continue;
        };
        match latest.iter().find(|(later, _)| *later == page) {
            None => latest.push((page, is_long(message))),
            Some((_, true)) if is_long(message) => superseded.push(at),
            Some(_) => {}
        }
    }
    superseded
}

/// The call a result answers.
fn asked<'a>(history: &'a [ChatMessage], result: &ChatMessage) -> Option<&'a ToolCall> {
    let mut calls = history.iter().flat_map(|message| &message.tool_calls);
    calls.find(|call| Some(&call.id) == result.tool_call_id.as_ref())
}

/// Where the last `count` messages of the user are, in order.
pub(crate) fn last_prompts(history: &[ChatMessage], count: usize) -> Vec<usize> {
    let users = history.iter().enumerate().rev();
    let users = users.filter(|(_, message)| message.role == MessageRole::User);
    let mut last: Vec<usize> = users.take(count.max(1)).map(|(at, _)| at).collect();
    last.reverse();
    last
}

fn shortened(text: &str) -> Option<String> {
    let length = text.chars().count();
    if length <= LONG_RESULT_CHARS {
        return None;
    }
    let (first, _) = text.char_indices().nth(KEPT_CHARS)?;
    let (last, _) = text.char_indices().nth(length - KEPT_CHARS)?;
    Some(format!(
        "{}\n[{} characters of this older result were left out to save room. Repeat the call if \
         you need them.]\n{}",
        &text[..first],
        length - 2 * KEPT_CHARS,
        &text[last..]
    ))
}

/// Whether the history still holds this very answer to the same call.
pub(crate) fn already_answered(history: &[ChatMessage], call: &ToolCall, answer: &str) -> bool {
    let tool = BuiltinTool::parse(&call.name, &call.arguments).ok();
    // The reminder of the user may stand behind an answer and is no part of it.
    let is_same = |content: &str| {
        let rest = content.strip_prefix(answer);
        rest.is_some_and(|rest| rest.is_empty() || rest.trim_start() == SPEAK_UP)
    };
    let mut same = history
        .iter()
        .filter(|message| message.role == MessageRole::Tool && is_same(&message.content));
    same.any(|message| {
        asked(history, message).is_some_and(|earlier| {
            tool.is_some() && BuiltinTool::parse(&earlier.name, &earlier.arguments).ok() == tool
        })
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use codevello_llm::Replay;
    use serde_json::json;

    fn call(id: &str, path: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: "read_file".into(),
            arguments: json!({ "path": path }),
            argument_error: None,
        }
    }

    /// A turn of `rounds` calls, each for another file, whose results have `length` characters.
    fn turn(rounds: usize, length: usize) -> Vec<ChatMessage> {
        let mut history = vec![ChatMessage::user("go")];
        for round in 0..rounds {
            let id = format!("call-{round}");
            history.push(ChatMessage {
                tool_calls: vec![call(&id, &format!("{round}.rs"))],
                ..ChatMessage::assistant("")
            });
            history.push(ChatMessage::tool_result(
                id,
                "read_file",
                "ä".repeat(length),
            ));
        }
        history
    }

    fn lengths(history: &[ChatMessage]) -> Vec<usize> {
        let results = history.iter().filter(|m| m.role == MessageRole::Tool);
        results.map(|m| m.content.chars().count()).collect()
    }

    #[test]
    fn old_long_results_are_shortened_together_and_the_latest_stay() {
        let mut history = turn(15, 10_000);
        assert!(shorten_old_results(&mut history, 0, 1) > 10_000);
        let lengths = lengths(&history);
        assert!(
            lengths[..5].iter().all(|length| *length < 800),
            "{lengths:?}"
        );
        assert!(lengths[5..].iter().all(|length| *length == 10_000));

        let before = history.clone();
        assert_eq!(
            shorten_old_results(&mut history, 0, 1),
            0,
            "nothing is left to gain"
        );
        assert_eq!(lengths.len(), before.len() / 2);
        assert_eq!(history[2].content, before[2].content);
    }

    #[test]
    fn an_outdated_page_goes_along_and_the_current_one_stays() {
        let pages = |paths: &[&str], last: usize| {
            let mut history = turn(16 + paths.len(), 10_000);
            for (at, path) in paths.iter().enumerate() {
                history[2 * (at + 16) + 1].tool_calls[0] = call(&format!("call-{}", at + 16), path);
            }
            history.last_mut().unwrap().content = "ü".repeat(last);
            history
        };
        let contents = |history: &[ChatMessage]| -> Vec<String> {
            history.iter().map(|m| m.content.clone()).collect()
        };
        let mut history = pages(&["a.rs", "b.rs", "./a.rs", "a.rs"], 9_000);
        let before = contents(&history);
        assert!(shorten_old_results(&mut history, 0, 1) > 0);
        assert_eq!(history[34].content, SUPERSEDED);
        assert_eq!(contents(&history)[36..], before[36..]);

        // The last answer only points to an earlier one.
        let mut history = pages(&["a.rs", "b.rs", "a.rs"], 100);
        let before = contents(&history);
        assert!(shorten_old_results(&mut history, 0, 1) > 0);
        assert_eq!(contents(&history)[34..], before[34..]);

        // On its own it is not worth sending what follows once more.
        let mut history = turn(8, 90_000);
        history[1].tool_calls[0] = call("call-0", "7.rs");
        assert_eq!(shorten_old_results(&mut history, 0, 1), 0);
    }

    #[test]
    fn little_to_gain_leaves_the_cached_part_alone() {
        // (rounds, characters of each result, context window, whether it shortens)
        let cases = [
            (12, 10_000, 0, false),
            (12, 10_000, 200_000, false),
            (12, 10_000, 32_000, true),
            (10, 90_000, 0, false),
            (60, 2_000, 0, false),
        ];
        for (rounds, length, window, expected) in cases {
            let mut history = turn(rounds, length);
            let freed = shorten_old_results(&mut history, window, 1);
            assert_eq!(freed > 0, expected, "{rounds} × {length} in {window}");
        }
    }

    #[test]
    fn a_thinking_model_keeps_its_history_until_the_turn_is_over() {
        let mut history = turn(20, 10_000);
        history[1].replay = Some(Replay {
            model: "m".into(),
            prefix: 1,
            blocks: Vec::new(),
        });
        assert_eq!(shorten_old_results(&mut history, 0, 1), 0);
        // What the user writes in between does not end it.
        history.push(ChatMessage::user("and hurry"));
        assert_eq!(shorten_old_results(&mut history, 0, 2), 0);
        history.push(ChatMessage::assistant("Done."));
        assert!(shorten_old_results(&mut history, 0, 2) > 0);
    }

    #[test]
    fn only_the_same_answer_to_the_same_call_counts_as_known() {
        let history = turn(1, 10);
        let answer = "ä".repeat(10);
        assert!(already_answered(&history, &call("x", "0.rs"), &answer));
        assert!(!already_answered(&history, &call("x", "b.rs"), &answer));
        assert!(!already_answered(&history, &call("x", "0.rs"), "changed"));
        for (behind, known) in [(SPEAK_UP, true), ("[section]", false)] {
            let mut history = history.clone();
            for message in &mut history {
                if message.role == MessageRole::Tool {
                    message.content = format!("{}\n\n{behind}", message.content);
                }
            }
            let found = already_answered(&history, &call("x", "0.rs"), &answer);
            assert_eq!(found, known, "{behind}");
        }
    }
}
