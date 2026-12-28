//! Assembles one model turn from streamed fragments.

use crate::types::{ChatResponse, LlmError, StreamEvent, TokenUsage, ToolCall};
use serde_json::{Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

/// A JSON string, or `""` for anything else: absent, null or of another type.
pub(crate) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// A JSON number as a count, or 0 for anything that is not a non-negative integer.
pub(crate) fn count(value: &Value) -> usize {
    usize::try_from(value.as_u64().unwrap_or(0)).unwrap_or(usize::MAX)
}

/// Collects the text, reasoning, tool calls and usage of a turn while forwarding each
/// delta to the caller's channel.
pub(crate) struct Turn<'a> {
    events: &'a mpsc::Sender<StreamEvent>,
    /// Everything received so far, except the tool calls: those are added by `finish`.
    pub(crate) response: ChatResponse,
    calls: Vec<PartialCall>,
    /// Set when the provider stopped at the output token limit.
    pub(crate) truncated: bool,
    /// Set when the provider said that the response is complete.
    pub(crate) finished: bool,
    /// Finds reasoning a model writes into its answer, where that is possible.
    inline: Option<InlineThinking>,
}

#[derive(Default)]
struct PartialCall {
    index: u64,
    id: String,
    name: String,
    arguments: String,
}

impl<'a> Turn<'a> {
    pub(crate) fn new(events: &'a mpsc::Sender<StreamEvent>) -> Self {
        Self {
            events,
            response: ChatResponse::default(),
            calls: Vec::new(),
            truncated: false,
            finished: false,
            inline: None,
        }
    }

    /// Takes a leading `<think>` block out of the answer and reports it as thinking.
    pub(crate) fn with_inline_thinking(self) -> Self {
        let inline = Some(InlineThinking::default());
        Self { inline, ..self }
    }

    /// Whether anything has arrived that the caller may already have shown.
    pub(crate) fn has_started(&self) -> bool {
        let response = &self.response;
        !response.content.is_empty() || response.thinking.is_some() || !self.calls.is_empty()
    }

    pub(crate) async fn text(&mut self, delta: &str) {
        let Some(inline) = &mut self.inline else {
            return self.answer(delta).await;
        };
        let (thinking, answer) = inline.feed(delta);
        self.thinking(&thinking).await;
        self.answer(&answer).await;
    }

    /// Hands out what was held back because it could have been the start of a marker.
    pub(crate) async fn flush(&mut self) {
        let Some(inline) = self.inline.take() else {
            return;
        };
        let (thinking, answer) = inline.finish();
        self.thinking(&thinking).await;
        self.answer(&answer).await;
    }

    async fn answer(&mut self, delta: &str) {
        if !delta.is_empty() {
            self.response.content.push_str(delta);
            self.emit(StreamEvent::TextDelta(delta.into())).await;
        }
    }

    pub(crate) async fn thinking(&mut self, delta: &str) {
        if !delta.is_empty() {
            let thinking = self.response.thinking.get_or_insert_default();
            thinking.push_str(delta);
            self.emit(StreamEvent::ThinkingDelta(delta.into())).await;
        }
    }

    /// [`Self::usage`] without details.
    pub(crate) async fn report_usage(&mut self, prompt_tokens: usize, completion_tokens: usize) {
        self.usage(TokenUsage {
            prompt_tokens,
            completion_tokens,
            ..TokenUsage::default()
        })
        .await;
    }

    /// Records the token counts and forwards them, unless the provider sent none. The total
    /// is worked out here.
    pub(crate) async fn usage(&mut self, usage: TokenUsage) {
        let total_tokens = usage.prompt_tokens.saturating_add(usage.completion_tokens);
        if total_tokens > 0 {
            self.response.usage = TokenUsage {
                total_tokens,
                ..usage
            };
            self.emit(StreamEvent::Usage(self.response.usage.clone()))
                .await;
        }
    }

    /// Merges a tool-call fragment. `id` and `name` may arrive in any fragment or not at
    /// all; `arguments` is the next piece of the call's JSON text.
    pub(crate) fn tool_call(&mut self, index: u64, id: &str, name: &str, arguments: &str) {
        // Some gateways number every parallel call 0 and tell them apart only by id, so
        // a fragment with a different id starts a new call even at a known index.
        let same_id = |call: &PartialCall| id.is_empty() || call.id.is_empty() || call.id == id;
        let mut calls = self.calls.iter();
        let known = calls.rposition(|call| call.index == index && same_id(call));
        let slot = known.unwrap_or_else(|| {
            self.calls.push(PartialCall::default());
            self.calls.len() - 1
        });
        let call = &mut self.calls[slot];
        call.index = index;
        if !id.is_empty() {
            id.clone_into(&mut call.id);
        }
        if !name.is_empty() {
            name.clone_into(&mut call.name);
        }
        call.arguments.push_str(arguments);
    }

    /// Checks the end of a stream, which can break off without a transport error. What
    /// arrived until then is no answer, and a tool call in it was never meant to run alone.
    pub(crate) fn ended(&self) -> Result<(), LlmError> {
        if !self.finished {
            let message = "the response stream ended before the model had finished; try again";
            return Err(LlmError::Network(message.to_owned()));
        }
        Ok(())
    }

    /// A tool call with unusable arguments is kept and carries the reason: the model can only
    /// correct a call it gets an answer to.
    pub(crate) fn finish(mut self) -> ChatResponse {
        self.response.truncated = self.truncated;
        let named = self.calls.into_iter().filter(|call| !call.name.is_empty());
        self.response.tool_calls = named.map(PartialCall::complete).collect();
        self.response
    }

    async fn emit(&self, event: StreamEvent) {
        // A closed channel only means nobody is watching the stream any more; the turn
        // is still assembled for the return value.
        let _ = self.events.send(event).await;
    }
}

const THINK_TAGS: [(&str, &str); 2] = [("<think>", "</think>"), ("<thinking>", "</thinking>")];

/// Separates the reasoning some open models write in front of their answer. Only a block that
/// opens the answer counts: further down, the tag is something the model writes about.
#[derive(Default)]
struct InlineThinking {
    state: Inline,
    /// Text that may turn out to be part of a tag.
    held: String,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Inline {
    #[default]
    Start,
    /// Inside the block this tag closes.
    Thinking(&'static str),
    /// Behind the block, where blank lines belong to neither.
    Gap,
    Answer,
}

impl InlineThinking {
    /// The thinking and the answer that `delta` adds.
    fn feed(&mut self, delta: &str) -> (String, String) {
        self.held.push_str(delta);
        let mut thinking = String::new();
        if self.state == Inline::Start {
            let text = self.held.trim_start();
            let opened = THINK_TAGS.iter().find(|(open, _)| text.starts_with(open));
            if let Some((open, close)) = opened {
                self.held = text[open.len()..].to_owned();
                self.state = Inline::Thinking(close);
            } else if THINK_TAGS.iter().any(|(open, _)| open.starts_with(text)) {
                return (thinking, String::new());
            } else {
                self.state = Inline::Answer;
            }
        }
        if let Inline::Thinking(close) = self.state {
            if let Some((thought, rest)) = self.held.split_once(close) {
                thinking.push_str(thought);
                self.held = rest.to_owned();
                self.state = Inline::Gap;
            } else {
                let held = partial_suffix(&self.held, close);
                let rest = self.held.split_off(self.held.len() - held);
                return (std::mem::replace(&mut self.held, rest), String::new());
            }
        }
        if self.state == Inline::Gap {
            self.held = self.held.trim_start().to_owned();
            if !self.held.is_empty() {
                self.state = Inline::Answer;
            }
        }
        (thinking, std::mem::take(&mut self.held))
    }

    fn finish(self) -> (String, String) {
        match self.state {
            Inline::Thinking(_) => (self.held, String::new()),
            _ => (String::new(), self.held),
        }
    }
}

/// How many bytes at the end of `text` could be the beginning of `tag`.
fn partial_suffix(text: &str, tag: &str) -> usize {
    let mut lengths = (1..tag.len()).rev();
    lengths.find(|&n| text.ends_with(&tag[..n])).unwrap_or(0)
}

impl PartialCall {
    fn complete(self) -> ToolCall {
        let (arguments, argument_error) = match parse_arguments(&self.arguments) {
            Ok(arguments) => (arguments, None),
            Err(error) => (Map::new(), Some(error)),
        };
        let id = Some(self.id).filter(|id| !id.is_empty());
        ToolCall {
            id: id.unwrap_or_else(generated_id),
            name: self.name,
            arguments: Value::Object(arguments),
            argument_error,
        }
    }
}

/// An id for a call the provider sent without one. Never repeated, because the whole
/// conversation is sent back and results are matched to their calls by id.
fn generated_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("local_call_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn parse_arguments(arguments: &str) -> Result<Map<String, Value>, String> {
    // Models call parameterless tools with an empty argument string or `null`.
    if arguments.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(arguments) {
        Ok(Value::Object(arguments)) => Ok(arguments),
        Ok(Value::Null) => Ok(Map::new()),
        // Some models encode the object twice.
        Ok(Value::String(inner)) if inner.trim_start().starts_with('{') => parse_arguments(&inner),
        Ok(_) => Err("the arguments are not a JSON object".to_owned()),
        Err(error) => Err(format!("the arguments are not valid JSON: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// One tool-call fragment: `(index, id, name, arguments)`.
    type Fragment = (u64, &'static str, &'static str, &'static str);

    fn assemble(fragments: &[Fragment]) -> Vec<ToolCall> {
        let (events, _receiver) = mpsc::channel(1);
        let mut turn = Turn::new(&events);
        for &(index, id, name, arguments) in fragments {
            turn.tool_call(index, id, name, arguments);
        }
        turn.finish().tool_calls
    }

    fn summary(calls: &[ToolCall]) -> Vec<(&str, &str, String)> {
        calls
            .iter()
            .map(|c| (c.id.as_str(), c.name.as_str(), c.arguments.to_string()))
            .collect()
    }

    #[test]
    fn assembles_tool_calls_from_fragments() {
        type Expected<'a> = &'a [(&'a str, &'a str, &'a str)];
        let cases: &[(&str, &[Fragment], Expected)] = &[
            (
                "arguments split across deltas",
                &[
                    (0, "a", "read", ""),
                    (0, "", "", "{\"pa"),
                    (0, "", "", "th\":\"x\"}"),
                ],
                &[("a", "read", r#"{"path":"x"}"#)],
            ),
            (
                "id and name arrive after the first argument bytes",
                &[
                    (0, "", "", "{\"n\""),
                    (0, "a", "", ":"),
                    (0, "", "count", "1}"),
                ],
                &[("a", "count", r#"{"n":1}"#)],
            ),
            (
                "interleaved parallel calls keep their order of first appearance",
                &[
                    (1, "b", "two", "{"),
                    (0, "a", "one", "{"),
                    (1, "", "", "}"),
                    (0, "", "", "}"),
                ],
                &[("b", "two", "{}"), ("a", "one", "{}")],
            ),
            (
                "parallel calls that all claim index 0 are separated by id",
                &[(0, "a", "one", "{\"k\":1}"), (0, "b", "two", "{\"k\":2}")],
                &[("a", "one", r#"{"k":1}"#), ("b", "two", r#"{"k":2}"#)],
            ),
            (
                "an id repeated on every delta stays one call",
                &[(0, "a", "one", "{"), (0, "a", "one", "}")],
                &[("a", "one", "{}")],
            ),
            (
                "empty and null arguments mean no arguments",
                &[
                    (0, "a", "one", ""),
                    (1, "b", "two", "  "),
                    (2, "c", "three", "null"),
                ],
                &[("a", "one", "{}"), ("b", "two", "{}"), ("c", "three", "{}")],
            ),
            (
                "arguments encoded twice are read as the object they hold",
                &[(0, "a", "one", r#""{\"k\":1}""#)],
                &[("a", "one", r#"{"k":1}"#)],
            ),
            (
                "fragments that never get a name are dropped",
                &[(0, "a", "", "")],
                &[],
            ),
        ];
        for (case, fragments, expected) in cases {
            let calls = assemble(fragments);
            let expected: Vec<_> = expected
                .iter()
                .map(|&(i, n, a)| (i, n, a.to_owned()))
                .collect();
            assert_eq!(summary(&calls), expected, "{case}");
            assert!(calls.iter().all(|c| c.argument_error.is_none()), "{case}");
        }
    }

    #[test]
    fn unusable_arguments_are_reported_on_the_call_and_replaced_by_an_empty_object() {
        let cases = [
            ("{\"path\":", "not valid JSON"),
            ("[1]", "not a JSON object"),
            ("\"path\"", "not a JSON object"),
        ];
        for (arguments, reason) in cases {
            let calls = assemble(&[(0, "a", "edit", arguments)]);
            assert_eq!(summary(&calls), [("a", "edit", "{}".to_owned())]);
            let error = calls[0].argument_error.as_deref().unwrap();
            assert!(error.contains(reason), "{arguments}: {error}");
        }
    }

    #[test]
    fn generated_call_ids_are_never_repeated() {
        let turn = || assemble(&[(0, "", "one", ""), (1, "", "two", "")]);
        let calls = [turn(), turn()].concat();
        let ids: HashSet<&str> = calls.iter().map(|call| call.id.as_str()).collect();
        assert_eq!(ids.len(), 4, "{ids:?}");
    }

    /// Streams `pieces` through a turn; returns the thinking and the answer.
    async fn separated(pieces: &[&str]) -> (String, String) {
        let (events, receiver) = mpsc::channel(1);
        drop(receiver);
        let mut turn = Turn::new(&events).with_inline_thinking();
        for piece in pieces {
            turn.text(piece).await;
        }
        turn.flush().await;
        let response = turn.finish();
        (response.thinking.unwrap_or_default(), response.content)
    }

    #[tokio::test]
    async fn thinking_written_into_the_answer_is_separated_at_every_split() {
        let text = "\n<think>\nIs a < b? </thin\u{fc}\n</think>\n\nYes, <think> is a tag.";
        let expected = ("\nIs a < b? </thin\u{fc}\n", "Yes, <think> is a tag.");
        for (at, _) in text.char_indices() {
            let (head, tail) = text.split_at(at);
            let (thinking, answer) = separated(&[head, tail]).await;
            assert_eq!(
                (thinking.as_str(), answer.as_str()),
                expected,
                "split at {at}"
            );
        }
        let letters: Vec<String> = text.chars().map(String::from).collect();
        let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
        let (thinking, answer) = separated(&letters).await;
        assert_eq!((thinking.as_str(), answer.as_str()), expected);
    }

    #[tokio::test]
    async fn an_answer_without_a_leading_block_stays_as_it_is() {
        // (pieces, thinking, answer)
        let cases: [(&[&str], &str, &str); 6] = [
            (
                &["Use `<think>`", " here</think>"],
                "",
                "Use `<think>` here</think>",
            ),
            (&["<th", "ree"], "", "<three"),
            (&["<thi"], "", "<thi"),
            (&["  indented"], "", "  indented"),
            (&["<think>cut off </th"], "cut off </th", ""),
            (&["<thinking>a</think>b</thinking>c"], "a</think>b", "c"),
        ];
        for (pieces, thinking, answer) in cases {
            let expected = (thinking.to_owned(), answer.to_owned());
            assert_eq!(separated(pieces).await, expected, "{pieces:?}");
        }
    }

    #[tokio::test]
    async fn absurd_token_counts_do_not_overflow() {
        let (events, _receiver) = mpsc::channel(1);
        let mut turn = Turn::new(&events);
        turn.report_usage(usize::MAX, 1).await;
        assert_eq!(turn.finish().usage.total_tokens, usize::MAX);
    }

    #[tokio::test]
    async fn forwards_deltas_and_accumulates_the_response() {
        let (events, mut receiver) = mpsc::channel(8);
        let mut turn = Turn::new(&events);
        turn.thinking("hm").await;
        turn.text("Hel").await;
        turn.text("").await;
        turn.text("lo").await;
        turn.report_usage(3, 2).await;
        turn.report_usage(0, 0).await;
        let response = turn.finish();
        drop(events);

        assert_eq!(response.content, "Hello");
        assert_eq!(response.thinking.as_deref(), Some("hm"));
        assert_eq!(response.usage.total_tokens, 5);
        let mut seen = Vec::new();
        while let Some(event) = receiver.recv().await {
            seen.push(format!("{event:?}"));
        }
        assert_eq!(
            seen.len(),
            4,
            "empty deltas and empty usage are not forwarded: {seen:?}"
        );
    }

    #[tokio::test]
    async fn keeps_assembling_after_the_listener_is_gone() {
        let (events, receiver) = mpsc::channel(1);
        drop(receiver);
        let mut turn = Turn::new(&events);
        turn.text("still here").await;
        assert_eq!(turn.finish().content, "still here");
    }
}
