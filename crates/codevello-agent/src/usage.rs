//! What goes out with every request, and about how much room each part takes.
//!
//! Nobody but the provider knows the exact number, and it reports only the sum. So this is an
//! estimate, good enough to see what is large.

use crate::images::Sight;
use codevello_core::ContextSourceKind;
use codevello_llm::{ChatMessage, MessageRole, ToolDefinition};
use std::path::PathBuf;

/// English text and code come to about four characters a token.
const CHARS_PER_TOKEN: usize = 4;
const ATTACHED_START: &str = "<attached_file path=\"";
const ATTACHED_END: &str = "</attached_file>";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextPartKind {
    /// The fixed text of the agent with the permission mode.
    SystemPrompt,
    /// A source of the [`codevello_core::ContextBundle`].
    Source(ContextSourceKind),
    /// The list of MCP servers in the system prompt.
    McpServers,
    BuiltinTools,
    /// The tools of one MCP server, or the search that stands in for all of them.
    McpTools,
    UserMessages,
    /// What the model wrote, calls of tools included.
    Answers,
    ToolResults,
    AttachedFiles,
    /// Images that go along with the next request.
    Images,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPart {
    pub kind: ContextPartKind,
    pub label: String,
    pub path: Option<PathBuf>,
    pub chars: usize,
    /// Messages, tools, files or images in it.
    pub count: usize,
    /// Set for what is not measured by its text.
    pub counted: Option<usize>,
}

impl ContextPart {
    pub(crate) fn new(kind: ContextPartKind, label: impl Into<String>, text: &str) -> Self {
        Self {
            kind,
            label: label.into(),
            path: None,
            chars: text.chars().count(),
            count: 1,
            counted: None,
        }
    }

    pub fn tokens(&self) -> usize {
        self.counted
            .unwrap_or_else(|| self.chars.div_ceil(CHARS_PER_TOKEN))
    }

    pub fn is_conversation(&self) -> bool {
        use ContextPartKind as Kind;
        matches!(
            self.kind,
            Kind::UserMessages
                | Kind::Answers
                | Kind::ToolResults
                | Kind::AttachedFiles
                | Kind::Images
        )
    }
}

fn definition_chars(tool: &ToolDefinition) -> usize {
    let schema = tool.parameters.to_string();
    [&tool.name, &tool.description, &schema]
        .iter()
        .map(|text| text.chars().count())
        .sum()
}

pub(crate) fn definition_tokens(tool: &ToolDefinition) -> usize {
    definition_chars(tool).div_ceil(CHARS_PER_TOKEN)
}

pub(crate) fn tools_part(
    kind: ContextPartKind,
    label: impl Into<String>,
    tools: &[ToolDefinition],
) -> ContextPart {
    ContextPart {
        chars: tools.iter().map(definition_chars).sum(),
        count: tools.len(),
        ..ContextPart::new(kind, label, "")
    }
}

/// The parts of a conversation, those that are empty left out. Attached files are counted
/// apart from the messages that carry them, images with what `sight` takes them for.
pub fn conversation_parts(messages: &[ChatMessage], sight: &Sight) -> Vec<ContextPart> {
    use ContextPartKind as Kind;
    let empty = |kind, label: &str| ContextPart {
        count: 0,
        ..ContextPart::new(kind, label, "")
    };
    let mut user = empty(Kind::UserMessages, "Your messages");
    let mut answers = empty(Kind::Answers, "Answers");
    let mut results = empty(Kind::ToolResults, "Tool results");
    let mut files = empty(Kind::AttachedFiles, "Attached files");
    for message in messages {
        let chars = message.content.chars().count();
        match message.role {
            MessageRole::User => {
                let (attached, count) = attached(&message.content);
                files.chars += attached;
                files.count += count;
                user.chars += chars - attached;
                user.count += 1;
            }
            MessageRole::Tool => {
                results.chars += chars;
                results.count += 1;
            }
            MessageRole::Assistant | MessageRole::System => {
                let calls = message.tool_calls.iter();
                let calls = calls.map(|call| {
                    call.name.chars().count() + call.arguments.to_string().chars().count()
                });
                answers.chars += chars + calls.sum::<usize>();
                answers.count += 1;
            }
        }
    }
    let sent = messages.iter().flat_map(|message| &message.images);
    let costs = sent.map(|image| sight.cost(image)).filter(|cost| *cost > 0);
    let images = ContextPart {
        count: costs.clone().count(),
        counted: Some(costs.sum()),
        ..empty(Kind::Images, "Images")
    };
    let parts = [user, files, images, answers, results];
    parts.into_iter().filter(|part| part.count > 0).collect()
}

/// Characters in blocks of attached files, and the number of these blocks.
fn attached(text: &str) -> (usize, usize) {
    let (mut chars, mut count, mut rest) = (0, 0, text);
    while let Some(start) = rest.find(ATTACHED_START) {
        let block = &rest[start..];
        let Some(end) = block.find(ATTACHED_END) else {
            break;
        };
        let end = end + ATTACHED_END.len();
        chars += block[..end].chars().count();
        count += 1;
        rest = &block[end..];
    }
    (chars, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::tests::image;
    use codevello_llm::ToolCall;
    use serde_json::json;

    #[test]
    fn images_count_as_the_model_does_and_not_where_it_sees_none() {
        let message = ChatMessage {
            images: vec![image("a.gif"), image("b.gif")],
            ..ChatMessage::user("look")
        };
        let messages = [message];
        let sight = |sees| Sight {
            model: "gpt-4o".into(),
            sees,
        };
        let parts = conversation_parts(&messages, &sight(true));
        assert_eq!(parts[1].kind, ContextPartKind::Images);
        assert_eq!((parts[1].count, parts[1].tokens()), (2, 2 * 765));
        assert_eq!(conversation_parts(&messages, &sight(false)).len(), 1);
    }

    #[test]
    fn a_conversation_is_split_by_who_added_what() {
        let block = "<attached_file path=\"a.md\">\nüber\n</attached_file>";
        let call = ToolCall {
            id: "1".into(),
            name: "read_file".into(),
            arguments: json!({}),
            argument_error: None,
        };
        let messages = [
            ChatMessage::user(format!("look\n\n{block}\n\n{block}")),
            ChatMessage {
                tool_calls: vec![call],
                ..ChatMessage::assistant("ok")
            },
            ChatMessage::tool_result("1", "read_file", "12345"),
        ];

        let parts = conversation_parts(&messages, &Sight::default());

        let counted: Vec<_> = parts
            .iter()
            .map(|part| (part.kind, part.chars, part.count))
            .collect();
        let block = block.chars().count();
        assert_eq!(
            counted,
            [
                (ContextPartKind::UserMessages, 8, 1),
                (ContextPartKind::AttachedFiles, 2 * block, 2),
                (ContextPartKind::Answers, 13, 1),
                (ContextPartKind::ToolResults, 5, 1),
            ]
        );
        assert_eq!(parts[3].tokens(), 2);
        assert_eq!(conversation_parts(&[], &Sight::default()), []);
    }
}
