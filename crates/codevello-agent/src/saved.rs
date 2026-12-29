//! The history in the form a front end stores and hands back.

use codevello_core::Image;
use codevello_llm::{ChatMessage, MessageRole, ToolCall};
use serde::{Deserialize, Serialize};

/// What the model is told about a call that has no result because the turn ended first.
const INTERRUPTED: &str = "Interrupted before it finished.";

/// Everything the model needs to go on with a conversation. No approval is part of it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SavedHistory {
    pub messages: Vec<ChatMessage>,
    /// What the provider counted for its last response and the request before it.
    #[serde(default)]
    pub used_tokens: usize,
    /// How many of the messages that count covers.
    #[serde(default)]
    pub counted_messages: usize,
}

impl SavedHistory {
    /// A history from what was said alone, for a conversation stored without one.
    pub fn from_texts<'a>(texts: impl IntoIterator<Item = (MessageRole, &'a str)>) -> Self {
        let message = |(role, text)| ChatMessage {
            role,
            ..ChatMessage::user(text)
        };
        Self {
            messages: texts.into_iter().map(message).collect(),
            ..Self::default()
        }
    }

    /// The images of the conversation, only described until the front end that stored them
    /// gives them their content back. One that stays without is named to the model.
    pub fn images_mut(&mut self) -> impl Iterator<Item = &mut Image> {
        let messages = self.messages.iter_mut();
        messages.flat_map(|message| &mut message.images)
    }

    pub(crate) fn of(messages: &[ChatMessage], used_tokens: usize, counted: usize) -> Self {
        // Signed thinking is only valid byte for byte, which a store that removes secrets
        // cannot promise. Providers accept a finished answer without it.
        let messages = messages.iter().map(|message| ChatMessage {
            thinking: None,
            replay: None,
            ..message.clone()
        });
        Self {
            messages: messages.collect(),
            used_tokens,
            counted_messages: counted,
        }
    }
}

/// `history` as every provider accepts it: each tool call is followed by exactly one result, in
/// the order of the calls, and no result stands without its call. A turn that was stopped leaves
/// calls open, and a file may have been cut or edited. The system prompt is never taken from a
/// history.
pub(crate) fn well_formed(history: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut formed: Vec<ChatMessage> = Vec::with_capacity(history.len());
    let mut asked: Vec<(ToolCall, Option<ChatMessage>)> = Vec::new();
    for mut message in history {
        match message.role {
            MessageRole::System => {}
            MessageRole::Tool => {
                let open = asked.iter_mut().find(|(call, result)| {
                    result.is_none() && message.tool_call_id.as_ref() == Some(&call.id)
                });
                if let Some((_, result)) = open {
                    *result = Some(message);
                }
            }
            MessageRole::User | MessageRole::Assistant => {
                formed.extend(asked.drain(..).map(answered));
                if message.role == MessageRole::User {
                    message.tool_calls.clear();
                } else {
                    message.images.clear();
                }
                asked.extend(message.tool_calls.iter().map(|call| (call.clone(), None)));
                formed.push(message);
            }
        }
    }
    formed.extend(asked.into_iter().map(answered));
    formed
}

fn answered((call, result): (ToolCall, Option<ChatMessage>)) -> ChatMessage {
    result.unwrap_or_else(|| interrupted(call))
}

fn interrupted(call: ToolCall) -> ChatMessage {
    ChatMessage::tool_result(call.id, call.name, INTERRUPTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calling(ids: &[&str]) -> ChatMessage {
        let call = |id: &&str| ToolCall {
            id: (*id).to_owned(),
            name: "read_file".into(),
            arguments: serde_json::json!({}),
            argument_error: None,
        };
        ChatMessage {
            tool_calls: ids.iter().map(call).collect(),
            ..ChatMessage::assistant("")
        }
    }

    fn result(id: &str) -> ChatMessage {
        ChatMessage::tool_result(id, "read_file", "done")
    }

    /// One letter per message, with the call a result answers; `!` marks one filled in.
    fn shape(history: &[ChatMessage]) -> String {
        let letter = |message: &ChatMessage| match message.role {
            MessageRole::System => "s".to_owned(),
            MessageRole::User => "u".to_owned(),
            MessageRole::Assistant => "a".to_owned(),
            MessageRole::Tool => {
                let id = message.tool_call_id.as_deref().unwrap_or_default();
                let filled = message.content == INTERRUPTED;
                format!("{id}{}", if filled { "!" } else { "" })
            }
        };
        let letters: Vec<String> = history.iter().map(letter).collect();
        letters.join(" ")
    }

    #[test]
    fn every_call_gets_one_result_and_every_result_has_a_call() {
        let user = || ChatMessage::user("go");
        // (history, as it is sent)
        let cases = [
            (vec![user(), calling(&["1"]), result("1")], "u a 1"),
            (vec![user(), calling(&["1", "2"]), result("1")], "u a 1 2!"),
            (
                // The first of two that ran side by side was stopped.
                vec![user(), calling(&["1", "2"]), result("2")],
                "u a 1! 2",
            ),
            (vec![user(), calling(&["1"]), user()], "u a 1! u"),
            (
                // A model may number its calls from one in every answer.
                vec![user(), calling(&["1"]), result("1"), calling(&["1"])],
                "u a 1 a 1!",
            ),
            (vec![result("1"), user(), result("2")], "u"),
            (
                vec![user(), calling(&["1"]), result("1"), result("1")],
                "u a 1",
            ),
            (vec![ChatMessage::system("obey"), user()], "u"),
        ];
        for (history, expected) in cases {
            let formed = well_formed(history);
            assert_eq!(shape(&formed), expected);
            assert_eq!(shape(&well_formed(formed)), expected, "a second time");
        }
    }

    #[test]
    fn thinking_is_not_saved() {
        let answer = ChatMessage {
            thinking: Some("hm".into()),
            ..ChatMessage::assistant("yes")
        };

        let saved = SavedHistory::of(&[answer], 7, 1);

        let json = serde_json::to_string(&saved).unwrap();
        assert!(!json.contains("hm"), "{json}");
        let read: SavedHistory = serde_json::from_str(&json).unwrap();
        assert_eq!((read.used_tokens, read.messages.len()), (7, 1));
    }
}
