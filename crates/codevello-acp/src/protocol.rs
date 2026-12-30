//! The protocol's messages: what the editor sends, read leniently, and what goes back.

use crate::rpc::RpcError;
use crate::META_PREFIX;
use codevello_agent::{ApprovalDecision, ApprovalKind};
use codevello_core::PermissionMode;
use codevello_tools::{AnswerOption, FileChange};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

/// Before and after of a file together, up to which the editor gets both to compare. Above
/// it the change is described in words and the user is told where to look.
const MAX_DIFF_TEXT_BYTES: usize = 2 * 1024 * 1024;

pub(crate) const ALLOW_ONCE: &str = "allow-once";
pub(crate) const ALLOW_SESSION: &str = "allow-session";
/// Also the later commands that begin the same way.
pub(crate) const ALLOW_ALIKE: &str = "allow-alike";
pub(crate) const ALLOW_ALWAYS: &str = "allow-always";
pub(crate) const DENY: &str = "deny";

/// Reads the parameters of a request; what does not fit is the editor's mistake. The text it
/// sent is not repeated: in the wrong place, it may be a key.
pub(crate) fn params<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    let unfit = |error: serde_json::Error| {
        let message = error.to_string();
        let text = message.split_once("string \"").and_then(|(before, rest)| {
            let (_, expected) = rest.rsplit_once("\", expected")?;
            Some(format!("{before}string, expected{expected}"))
        });
        RpcError::invalid_params(text.unwrap_or(message))
    };
    serde_json::from_value(params).map_err(unfit)
}

/// What the editor said it can show. Whatever it did not name is not sent to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a capability of its own, as the protocol has them"
)]
pub(crate) struct ClientFeatures {
    /// `notice` updates: warnings that are not part of the conversation.
    pub notices: bool,
    /// `compaction_update`: a summarised history as an entry of its own.
    pub compaction: bool,
    /// `elicitation/create` with a form, which carries the model's questions.
    pub forms: bool,
    /// `_codevello/mcp/changed`, for an editor that shows the MCP servers of a chat.
    pub mcp: bool,
    /// `fs/read_text_file`: files as they are open in the editor, saved or not.
    pub open_files: bool,
    /// `_codevello/commands/changed`, for an editor that shows what runs in the background.
    pub commands: bool,
}

impl ClientFeatures {
    /// A capability counts when it is an object, as the protocol defines it: left out or
    /// `null`, the editor does not have it.
    pub(crate) fn of(initialize: &Value) -> Self {
        let has = |path: &str| {
            let capability = initialize.pointer(&format!("/clientCapabilities{path}"));
            capability.is_some_and(Value::is_object)
        };
        let extension = |name: &str| {
            let path = format!("/clientCapabilities/_meta/codevello~1extensions/{name}");
            initialize.pointer(&path).is_some_and(Value::is_number)
        };
        Self {
            notices: has("/session/notices"),
            compaction: has("/session/compaction"),
            forms: has("/elicitation/form"),
            mcp: extension("mcp"),
            commands: extension("commands"),
            open_files: initialize
                .pointer("/clientCapabilities/fs/readTextFile")
                .is_some_and(|reads| *reads == true),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewSession {
    pub cwd: String,
    #[serde(default)]
    pub mcp_servers: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionRef {
    pub session_id: String,
}

/// `session/load` and `session/resume`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedSession {
    pub session_id: String,
    #[serde(flatten)]
    pub setup: NewSession,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ListSessions {
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Prompt {
    pub session_id: String,
    #[serde(rename = "prompt")]
    pub blocks: Vec<ContentBlock>,
    #[serde(rename = "_meta", default)]
    meta: Option<Value>,
}

impl Prompt {
    /// Whether the editor asks for the failed request once more instead of sending a message.
    pub(crate) fn is_retry(&self) -> bool {
        let meta = self.meta.as_ref();
        meta.is_some_and(|meta| meta[format!("{META_PREFIX}retry")] == true)
    }

    /// Whether images are to be left out, now and in what follows: the model does not take them.
    pub(crate) fn without_images(&self) -> bool {
        let meta = self.meta.as_ref();
        meta.is_some_and(|meta| meta[format!("{META_PREFIX}withoutImages")] == true)
    }

    /// The name the editor gives a message that may wait while a turn runs, and then be read by
    /// that turn. Without one a second prompt is refused, as the protocol has it.
    pub(crate) fn queue_name(&self) -> Result<Option<String>, RpcError> {
        let meta = self.meta.as_ref();
        let name = meta.and_then(|meta| meta.get(format!("{META_PREFIX}queue")));
        match name {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(name)) if !name.is_empty() => Ok(Some(name.clone())),
            Some(_) => Err(RpcError::invalid_params(
                "`codevello/queue` is the id of the message, as a text",
            )),
        }
    }

    /// The command the prompt consists of, without its slash. What the editor attached on its
    /// own, such as the open file, does not count.
    pub(crate) fn command(&self) -> Option<&str> {
        let mut texts = self.blocks.iter().filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.trim()).filter(|text| !text.is_empty()),
            _ => None,
        });
        let text = texts.next().filter(|_| texts.next().is_none())?;
        text.strip_prefix('/')
    }
}

/// The parts of a prompt this agent reads. Audio is not advertised, so an editor that follows
/// the protocol never sends it.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ContentBlock {
    Text {
        text: String,
    },
    ResourceLink {
        uri: String,
        #[serde(rename = "_meta", default)]
        meta: BlockMeta,
    },
    Resource {
        resource: EmbeddedResource,
        #[serde(rename = "_meta", default)]
        meta: BlockMeta,
    },
    /// The claimed type is not read: the content tells.
    Image {
        data: String,
        /// Names the image, by a file or any other address.
        #[serde(default)]
        uri: Option<String>,
    },
    #[serde(other)]
    Unsupported,
}

#[derive(Debug, Deserialize)]
pub(crate) struct EmbeddedResource {
    pub uri: String,
    pub text: Option<String>,
    /// Base64, for what the editor did not read as text.
    pub blob: Option<String>,
}

/// What an editor adds to a block, whatever it looks like.
#[derive(Debug, Default, Deserialize)]
#[serde(transparent)]
pub(crate) struct BlockMeta(Option<Value>);

impl BlockMeta {
    /// The user attached exactly this, by dropping, pasting or choosing it. Files the editor
    /// adds on its own, such as the open one, come without the mark.
    pub(crate) fn by_hand(&self) -> bool {
        let meta = self.0.as_ref();
        meta.is_some_and(|meta| meta[format!("{META_PREFIX}byHand")] == true)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SetMode {
    pub session_id: String,
    pub mode_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SetConfigOption {
    pub session_id: String,
    pub config_id: String,
    pub value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CancelRequest {
    pub request_id: crate::rpc::Id,
}

/// A `session/update` notification's parameters.
pub(crate) fn update(session: &str, kind: &str, mut fields: Value) -> Value {
    if let Some(fields) = fields.as_object_mut() {
        fields.insert("sessionUpdate".to_owned(), kind.into());
    }
    json!({ "sessionId": session, "update": fields })
}

pub(crate) fn text(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

/// What a command printed, as tool call content. An editor renders text as Markdown, so it
/// goes into a fence that nothing in it can close.
pub(crate) fn output_content(output: &str) -> Value {
    let longest = output.split(|c| c != '`').map(str::len).max();
    let fence = "`".repeat(longest.unwrap_or(0).max(2) + 1);
    let end = if output.ends_with('\n') { "" } else { "\n" };
    let block = format!("{fence}\n{output}{end}{fence}");
    json!({ "type": "content", "content": text(&block) })
}

/// The protocol's category of a tool, which an editor picks an icon by.
pub(crate) fn tool_kind(tool_name: &str) -> &'static str {
    match tool_name {
        "read_file" | "repository" | "gitlab" => "read",
        "list_files" | "grep_search" | "mcp_search_tools" => "search",
        "edit_file" | "write_file" => "edit",
        "run_shell" | "background" => "execute",
        _ => "other",
    }
}

/// A file change as tool call content: both texts for the editor's own comparison, or a
/// sentence where they are too large to send.
pub(crate) fn diff_content(change: &FileChange, summary: &str) -> Value {
    let path = change.absolute_path.to_string_lossy();
    let bytes = change.before.as_deref().map_or(0, str::len) + change.after.len();
    if bytes > MAX_DIFF_TEXT_BYTES {
        let note = format!(
            "{summary}\nThe file is too large to compare here ({} KiB before and after).",
            bytes / 1024
        );
        return json!({ "type": "content", "content": text(&note) });
    }
    json!({
        "type": "diff",
        "path": path,
        "oldText": change.before,
        "newText": change.after,
    })
}

/// What the user is asked to approve, as the protocol's tool call update. Nothing in it is
/// shortened: what is approved must be what is shown.
pub(crate) fn approval_call(
    call_id: &str,
    kind: &ApprovalKind,
    change: Option<&FileChange>,
    reason: &str,
    same_file: Option<Value>,
) -> Value {
    let (title, content, raw_input) = match kind {
        ApprovalKind::FileWrite { diff } => {
            let title = format!("Change {}", diff.path);
            let summary = format!("{} (+{} -{})", diff.path, diff.additions, diff.deletions);
            let content = change.map_or_else(
                || json!({ "type": "content", "content": text(&summary) }),
                |change| diff_content(change, &summary),
            );
            let input = json!({
                "path": diff.path,
                "additions": diff.additions,
                "deletions": diff.deletions,
            });
            (title, content, input)
        }
        ApprovalKind::ShellCommand {
            command, directory, ..
        } => {
            let title = directory.as_ref().map_or_else(
                || "Run a shell command".to_owned(),
                |directory| format!("Run a shell command in {directory}"),
            );
            let mut input = json!({ "command": command });
            if let Some(directory) = directory {
                input["cwd"] = directory.as_str().into();
            }
            let content = json!({ "type": "content", "content": text(command) });
            (title, content, input)
        }
        ApprovalKind::McpWrite {
            server,
            tool,
            args_preview,
        } => (
            format!("Call {tool} on MCP server {server}"),
            json!({ "type": "content", "content": text(args_preview) }),
            json!({ "server": server, "tool": tool, "arguments": args_preview }),
        ),
        ApprovalKind::ReadElsewhere { place } => {
            let kind = if place.is_repository {
                "repository"
            } else {
                "folder"
            };
            let (name, folder) = (place.name(), place.root.to_string_lossy());
            (
                format!("Read in the {kind} {name}, which is at {folder}"),
                // The title says it all.
                Value::Null,
                json!({ "name": name, "folder": folder, "isRepository": place.is_repository }),
            )
        }
    };
    let mut call = json!({
        "toolCallId": call_id,
        "title": title,
        "status": "pending",
        "content": if content.is_null() { json!([]) } else { json!([content]) },
        "rawInput": raw_input,
        "_meta": { format!("{META_PREFIX}reason"): reason },
    });
    if let Some(same_file) = same_file {
        call["_meta"][format!("{META_PREFIX}sameFile")] = same_file;
    }
    if let (Some(change), Some(call)) = (change, call.as_object_mut()) {
        let path = change.absolute_path.to_string_lossy();
        call.insert("locations".to_owned(), json!([{ "path": path }]));
    }
    call
}

/// The answers on offer. Each says what it covers, because the agent, not the editor,
/// remembers an approval "for the session".
pub(crate) fn approval_options(kind: &ApprovalKind, mode: PermissionMode) -> Value {
    let mut options = vec![json!({
        "optionId": ALLOW_ONCE, "name": "Allow once", "kind": "allow_once",
    })];
    if kind.can_allow_for_session(mode) {
        let name = match kind {
            ApprovalKind::ShellCommand { .. } => "Allow this exact command for the session",
            ApprovalKind::ReadElsewhere { .. } => "Allow reading there for this chat",
            _ => "Allow this tool for the session",
        };
        options.push(json!({ "optionId": ALLOW_SESSION, "name": name, "kind": "allow_always" }));
    }
    if let Some(beginning) = kind.beginning_to_allow(mode) {
        options.push(json!({
            "optionId": ALLOW_ALIKE,
            "name": format!("Allow `{beginning} …` for the session"),
            "kind": "allow_always",
        }));
    }
    if kind.can_allow_always() {
        options.push(json!({
            "optionId": ALLOW_ALWAYS,
            "name": "Always allow reading there, saved in your settings",
            "kind": "allow_always",
        }));
    }
    options.push(json!({ "optionId": DENY, "name": "Deny", "kind": "reject_once" }));
    Value::Array(options)
}

/// The decision in the editor's answer. Only one of the `offered` options counts as an
/// approval: a cancelled request, an unknown option or a failure all deny.
pub(crate) fn approval_decision(
    answer: &Result<Value, RpcError>,
    offered: &Value,
) -> ApprovalDecision {
    let selected = answer.as_ref().ok().and_then(|answer| {
        let outcome = answer.get("outcome")?;
        (outcome.get("outcome")?.as_str()? == "selected").then_some(())?;
        outcome.get("optionId")?.as_str()
    });
    let was_offered = |id: &&str| {
        let mut options = offered.as_array().into_iter().flatten();
        options.any(|option| option["optionId"] == **id)
    };
    match selected.filter(was_offered) {
        Some(ALLOW_ONCE) => ApprovalDecision::AllowOnce,
        Some(ALLOW_SESSION) => ApprovalDecision::AllowForSession,
        Some(ALLOW_ALIKE) => ApprovalDecision::AllowAlike,
        Some(ALLOW_ALWAYS) => ApprovalDecision::AllowAlways,
        _ => ApprovalDecision::Deny,
    }
}

const CONTINUE: &str = "continue";

/// Asks the user to save or discard what was typed into a file the agent is about to change.
/// Not an approval of the change: that is asked for afterwards, as the mode has it.
pub(crate) fn unsaved_request(
    session: &str,
    call_id: &str,
    path: &str,
    same_file: Option<Value>,
) -> Value {
    let why = format!(
        "`{path}` has changes that are not saved. Save or discard them, so that the agent does \
         not pass over them."
    );
    let mut request = json!({
        "sessionId": session,
        "toolCall": {
            "toolCallId": call_id,
            "status": "pending",
            "title": format!("Change {path}, which is not saved"),
            "content": [{ "type": "content", "content": text(&why) }],
            "_meta": {
                format!("{META_PREFIX}reason"): why,
                format!("{META_PREFIX}unsaved"): { "path": path },
            },
        },
        "options": [
            { "optionId": CONTINUE, "name": "It is saved or discarded", "kind": "allow_once" },
            { "optionId": DENY, "name": "Leave the file alone", "kind": "reject_once" },
        ],
    });
    if let Some(same_file) = same_file {
        request["toolCall"]["_meta"][format!("{META_PREFIX}sameFile")] = same_file;
    }
    request
}

/// Whether the user answered [`unsaved_request`] with going on.
pub(crate) fn goes_on(answer: &Result<Value, RpcError>) -> bool {
    let outcome = answer.as_ref().ok().map(|answer| &answer["outcome"]);
    outcome.is_some_and(|it| it["outcome"] == "selected" && it["optionId"] == CONTINUE)
}

const CHOICE: &str = "choice";
const OWN_ANSWER: &str = "answer";

/// The model's question as a form: one of its options, or the user's own words. The same
/// question is in `_meta` in the agent's own terms, with the description of each option,
/// which a form has no place for.
pub(crate) fn question_form(
    session: &str,
    call_id: Option<&str>,
    question: &str,
    options: &[AnswerOption],
) -> Value {
    let choices: Vec<Value> = options
        .iter()
        .map(|option| json!({ "const": option.label, "title": option.label }))
        .collect();
    let described: Vec<Value> = options
        .iter()
        .map(|option| json!({ "label": option.label, "description": option.description }))
        .collect();
    json!({
        "sessionId": session,
        "toolCallId": call_id,
        "mode": "form",
        "message": question,
        "requestedSchema": {
            "type": "object",
            "properties": {
                CHOICE: { "type": "string", "title": "Answer", "oneOf": choices },
                OWN_ANSWER: {
                    "type": "string",
                    "title": "Your own answer",
                    "description": "Leave empty to use the answer chosen above.",
                },
            },
        },
        "_meta": {
            format!("{META_PREFIX}question"): { "question": question, "options": described },
        },
    })
}

/// The answer in the editor's reply: the user's own words before a chosen option. Anything
/// but an accepted form with an answer in it means the user declined.
pub(crate) fn question_answer(answer: &Result<Value, RpcError>) -> Option<String> {
    let answer = answer.as_ref().ok()?;
    (answer.get("action")?.as_str()? == "accept").then_some(())?;
    let content = answer.get("content")?;
    let field = |name: &str| {
        let text = content.get(name)?.as_str()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    field(OWN_ANSWER).or_else(|| field(CHOICE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_cannot_close_the_fence_around_it() {
        let shown = |output: &str| output_content(output)["content"]["text"].clone();
        assert_eq!(shown("a *b*\n"), "```\na *b*\n```");
        assert_eq!(shown("```\n[x](y)"), "````\n```\n[x](y)\n````");
    }
    use codevello_tools::UnifiedDiff;
    use std::path::PathBuf;

    #[test]
    fn only_capabilities_given_as_objects_count() {
        let all = json!({ "clientCapabilities": {
            "session": { "notices": {}, "compaction": {} },
            "elicitation": { "form": {}, "url": null },
            "fs": { "readTextFile": true, "writeTextFile": false },
            "_meta": { "codevello/extensions": { "commands": 1 } },
        }});
        let none = json!({ "clientCapabilities": {
            "session": { "notices": null, "compaction": true },
            "elicitation": {},
        }});

        assert_eq!(
            ClientFeatures::of(&all),
            ClientFeatures {
                notices: true,
                compaction: true,
                forms: true,
                mcp: false,
                open_files: true,
                commands: true,
            }
        );
        assert_eq!(ClientFeatures::of(&none), ClientFeatures::default());
        assert_eq!(ClientFeatures::of(&json!({})), ClientFeatures::default());
    }

    #[test]
    fn prompt_blocks_of_an_unknown_type_do_not_fail_the_prompt() {
        let prompt: Prompt = params(json!({
            "sessionId": "s",
            "prompt": [
                { "type": "text", "text": "hi" },
                { "type": "resource_link", "uri": "file:///a", "name": "a" },
                { "type": "resource", "resource": { "uri": "file:///b", "text": "b" } },
                { "type": "image", "data": "", "mimeType": "image/png", "uri": null },
                { "type": "from_the_future" },
            ],
        }))
        .unwrap();

        assert_eq!(prompt.blocks.len(), 5);
        assert!(matches!(prompt.blocks[3], ContentBlock::Image { .. }));
        assert!(matches!(prompt.blocks[4], ContentBlock::Unsupported));
        assert!(params::<Prompt>(json!({ "prompt": [] })).is_err());
    }

    fn selected(option: &str) -> Value {
        json!({ "outcome": { "outcome": "selected", "optionId": option } })
    }

    #[test]
    fn only_an_offered_option_approves() {
        let cancelled = Ok(json!({ "outcome": { "outcome": "cancelled" } }));
        // (answer, session offered, decision)
        let cases = [
            (Ok(selected(ALLOW_ONCE)), false, ApprovalDecision::AllowOnce),
            (
                Ok(selected(ALLOW_SESSION)),
                true,
                ApprovalDecision::AllowForSession,
            ),
            (Ok(selected(ALLOW_SESSION)), false, ApprovalDecision::Deny),
            (
                Ok(selected(ALLOW_ALIKE)),
                true,
                ApprovalDecision::AllowAlike,
            ),
            (Ok(selected(ALLOW_ALIKE)), false, ApprovalDecision::Deny),
            (Ok(selected(DENY)), true, ApprovalDecision::Deny),
            (Ok(selected("allow")), true, ApprovalDecision::Deny),
            (cancelled, true, ApprovalDecision::Deny),
            (Ok(json!({})), true, ApprovalDecision::Deny),
            (
                Ok(json!({ "outcome": { "optionId": ALLOW_ONCE } })),
                true,
                ApprovalDecision::Deny,
            ),
            (Err(RpcError::failed("gone")), true, ApprovalDecision::Deny),
        ];
        for (answer, offered, decision) in cases {
            let mut ids = vec![ALLOW_ONCE, DENY];
            if offered {
                ids.extend([ALLOW_SESSION, ALLOW_ALIKE]);
            }
            let ids = ids.iter().map(|id| json!({ "optionId": id })).collect();
            assert_eq!(approval_decision(&answer, &ids), decision, "{answer:?}");
        }
    }

    #[test]
    fn for_the_session_is_offered_only_where_the_policy_stops_asking() {
        let command = ApprovalKind::ShellCommand {
            command: "npm test -- --watch=false".into(),
            beginning: Some("npm test".into()),
            directory: None,
        };
        let push = ApprovalKind::ShellCommand {
            command: "git push".into(),
            beginning: None,
            directory: None,
        };
        let write = ApprovalKind::FileWrite {
            diff: UnifiedDiff::between("a", "", "b\n"),
        };
        let ids = |kind: &ApprovalKind, mode| -> Vec<String> {
            let options = approval_options(kind, mode);
            let options = options.as_array().unwrap().iter();
            options
                .map(|option| option["optionId"].as_str().unwrap().to_owned())
                .collect()
        };

        assert_eq!(
            ids(&command, PermissionMode::AskOnWrite),
            [ALLOW_ONCE, ALLOW_SESSION, ALLOW_ALIKE, DENY]
        );
        let options = approval_options(&command, PermissionMode::AskOnWrite);
        assert_eq!(
            options[1]["name"],
            "Allow this exact command for the session"
        );
        assert_eq!(options[2]["name"], "Allow `npm test …` for the session");
        assert_eq!(options[2]["kind"], "allow_always");
        assert_eq!(
            ids(&push, PermissionMode::AskOnWrite),
            [ALLOW_ONCE, ALLOW_SESSION, DENY]
        );
        let elsewhere = ApprovalKind::ReadElsewhere {
            place: codevello_core::Place {
                root: "/srv/sdk".into(),
                is_repository: true,
            },
        };
        for mode in [
            PermissionMode::ReadOnly,
            PermissionMode::AskOnWrite,
            PermissionMode::Auto,
        ] {
            let offered = [ALLOW_ONCE, ALLOW_SESSION, ALLOW_ALWAYS, DENY];
            assert_eq!(ids(&elsewhere, mode), offered);
        }
        for kind in [&push, &command] {
            assert_eq!(ids(kind, PermissionMode::Auto), [ALLOW_ONCE, DENY]);
        }
        assert_eq!(ids(&write, PermissionMode::Auto), [ALLOW_ONCE, DENY]);
        assert_eq!(ids(&command, PermissionMode::ReadOnly), [ALLOW_ONCE, DENY]);
        assert_eq!(ids(&write, PermissionMode::AskOnWrite), [ALLOW_ONCE, DENY]);
    }

    #[test]
    fn a_change_is_sent_in_full_until_it_is_too_large_to_send() {
        let change = |after: String| FileChange {
            absolute_path: PathBuf::from("/work/a.txt"),
            before: None,
            after,
        };

        let small = diff_content(&change("new\n".into()), "a.txt (+1 -0)");
        let large = diff_content(
            &change("x".repeat(MAX_DIFF_TEXT_BYTES + 1)),
            "a.txt (+1 -0)",
        );

        assert_eq!(
            small,
            json!({ "type": "diff", "path": "/work/a.txt", "oldText": null, "newText": "new\n" })
        );
        assert_eq!(large["type"], "content");
        assert!(large["content"]["text"]
            .as_str()
            .unwrap()
            .contains("too large"));
    }

    #[test]
    fn the_users_own_words_win_over_a_chosen_option() {
        let accept = |content: Value| Ok(json!({ "action": "accept", "content": content }));
        // (reply, answer)
        let cases = [
            (accept(json!({ "choice": "Postgres" })), Some("Postgres")),
            (
                accept(json!({ "choice": "Postgres", "answer": " SQLite " })),
                Some("SQLite"),
            ),
            (
                accept(json!({ "choice": "Postgres", "answer": "  " })),
                Some("Postgres"),
            ),
            (accept(json!({})), None),
            (Ok(json!({ "action": "accept" })), None),
            (
                Ok(json!({ "action": "decline", "content": { "choice": "x" } })),
                None,
            ),
            (Ok(json!({ "action": "cancel" })), None),
            (Err(RpcError::failed("gone")), None),
        ];
        for (reply, answer) in cases {
            assert_eq!(question_answer(&reply).as_deref(), answer, "{reply:?}");
        }
    }
}
