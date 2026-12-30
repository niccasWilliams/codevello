//! The built-in tools as the model sees them (specs) and as the agent runs them (typed calls).

use crate::arguments;
use crate::files::{
    grep_search, list_files, prepare_edit, prepare_write, read_file, read_unsaved, FileExcerpt,
    MAX_READ_LINES,
};
use crate::{PendingFileWrite, ToolError, ToolOutput, MAX_LIFETIME};
use codevello_core::{PolicyEngine, ToolRisk};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_LISTED_FILES: usize = 200;
const DEFAULT_MATCHES: usize = 60;
const DEFAULT_SHELL_TIMEOUT_SECS: u64 = 120;
const MAX_SHELL_TIMEOUT_SECS: u64 = 600;
const DEFAULT_WAIT_SECS: u64 = 300;
/// Shorter ones would be asking again and again by another name.
const MIN_WAIT_SECS: u64 = 10;
const MAX_WAIT_SECS: u64 = 1_800;
const MAX_SUMMARY_CHARS: usize = 60;
/// Fewer than two options is not a choice; more than four no longer fit one glance.
const ANSWER_OPTIONS: std::ops::RangeInclusive<usize> = 2..=4;

/// Name, description and JSON schema advertised to the model.
#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// A built-in tool call with validated arguments.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "name", content = "arguments", rename_all = "snake_case")]
pub enum BuiltinTool {
    ListFiles {
        subpath: Option<String>,
        max_results: Option<usize>,
    },
    ReadFile {
        path: String,
        start_line: Option<usize>,
        max_lines: Option<usize>,
    },
    GrepSearch {
        pattern: String,
        subpath: Option<String>,
        case_insensitive: Option<bool>,
        max_matches: Option<usize>,
    },
    EditFile {
        path: String,
        old_text: String,
        new_text: String,
    },
    WriteFile {
        path: String,
        content: String,
    },
    RunShell {
        command: String,
        timeout_secs: Option<u64>,
        background: Option<bool>,
    },
    Background {
        ids: Option<Vec<String>>,
        wait_secs: Option<u64>,
        stop: Option<bool>,
    },
    AskUser {
        question: String,
        options: Vec<AnswerOption>,
    },
}

/// One answer the model offers with a question.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AnswerOption {
    pub label: String,
    /// One line on what choosing it means.
    pub description: Option<String>,
}

/// A call after its side-effect-free part has run.
#[derive(Debug)]
pub enum Staged {
    Done(ToolOutput),
    /// Computed, but nothing is on disk until the pending write is committed.
    Write(PendingFileWrite),
    Shell {
        command: String,
        timeout: Duration,
        background: bool,
    },
    /// About commands that run in the background; `wait` is zero for a look.
    Background {
        ids: Vec<String>,
        wait: Duration,
        stop: bool,
    },
    /// Waits for the user; nothing else happens.
    Ask {
        question: String,
        options: Vec<AnswerOption>,
    },
}

impl BuiltinTool {
    pub fn parse(name: &str, arguments: &Value) -> Result<Self, ToolError> {
        let specs = Self::specs();
        let Some(spec) = specs.iter().find(|spec| spec.name == name) else {
            let known: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
            return Err(ToolError::UnknownTool {
                name: name.to_owned(),
                known: known.join(", "),
            });
        };
        let invalid = |problem: String| ToolError::InvalidArguments {
            tool: name.to_owned(),
            problem,
            usage: arguments::usage(&spec.parameters),
        };
        let arguments = arguments::tidied(&spec.parameters, arguments).map_err(invalid)?;
        serde_json::from_value(json!({ "name": name, "arguments": arguments }))
            .map_err(|error| invalid(error.to_string()))
    }

    pub fn risk(&self) -> ToolRisk {
        match self {
            // A question changes nothing, and a command that may be stopped was started by the
            // agent itself, so both are allowed in every mode without approval.
            Self::ListFiles { .. }
            | Self::ReadFile { .. }
            | Self::GrepSearch { .. }
            | Self::Background { .. }
            | Self::AskUser { .. } => ToolRisk::Read,
            Self::EditFile { .. } | Self::WriteFile { .. } => ToolRisk::Write,
            Self::RunShell { .. } => ToolRisk::Shell,
        }
    }

    /// Whether the call only reads files, so that it may run beside others of its kind.
    pub fn only_reads(&self) -> bool {
        matches!(
            self,
            Self::ListFiles { .. } | Self::ReadFile { .. } | Self::GrepSearch { .. }
        )
    }

    /// The workspace path the call is confined to, if it names one.
    pub fn target_path(&self) -> Option<&str> {
        match self {
            Self::ListFiles { subpath, .. } | Self::GrepSearch { subpath, .. } => {
                subpath.as_deref()
            }
            Self::ReadFile { path, .. }
            | Self::EditFile { path, .. }
            | Self::WriteFile { path, .. } => Some(path),
            Self::RunShell { .. } | Self::Background { .. } | Self::AskUser { .. } => None,
        }
    }

    /// The same call for a file or folder by another name for it.
    #[must_use]
    pub fn at(mut self, name: String) -> Self {
        match &mut self {
            Self::ListFiles { subpath, .. } | Self::GrepSearch { subpath, .. } => {
                *subpath = Some(name);
            }
            Self::ReadFile { path, .. }
            | Self::EditFile { path, .. }
            | Self::WriteFile { path, .. } => *path = name,
            Self::RunShell { .. } | Self::Background { .. } | Self::AskUser { .. } => {}
        }
        self
    }

    /// The command line the call would run, if it is one.
    pub fn command(&self) -> Option<&str> {
        match self {
            Self::RunShell { command, .. } => Some(command),
            _ => None,
        }
    }

    /// One line for the UI describing what the call is about to do.
    pub fn summary(&self) -> String {
        match self {
            Self::ListFiles { subpath, .. } => {
                format!("List {}", subpath.as_deref().unwrap_or("files"))
            }
            Self::ReadFile { path, .. } => format!("Read {path}"),
            Self::GrepSearch { pattern, .. } => format!("Search '{pattern}'"),
            Self::EditFile { path, .. } => format!("Edit {path}"),
            Self::WriteFile { path, .. } => format!("Write {path}"),
            Self::RunShell {
                command,
                background: Some(true),
                ..
            } => format!("$ {} (in the background)", shortened(command)),
            Self::RunShell { command, .. } => format!("$ {}", shortened(command)),
            Self::Background {
                ids,
                wait_secs,
                stop,
            } => {
                let what = match (stop, wait_secs) {
                    (Some(true), _) => "Stop",
                    (_, Some(0)) => "Look at",
                    _ => "Wait for",
                };
                let ids = ids.as_deref().unwrap_or_default().join(", ");
                let whom = if ids.is_empty() { "commands" } else { &ids };
                format!("{what} {} in the background", shortened(whom))
            }
            Self::AskUser { question, .. } => format!("Ask: {}", shortened(question)),
        }
    }

    /// The page of `text` the call asks for, where `text` is what an editor shows of the file and
    /// has not saved. `None` for anything but a call that reads a file.
    pub fn read_unsaved(&self, policy: &PolicyEngine, text: &str) -> Option<FileExcerpt> {
        let Self::ReadFile {
            path,
            start_line,
            max_lines,
        } = self
        else {
            return None;
        };
        let (start, lines) = (start_line.unwrap_or(1), max_lines.unwrap_or(MAX_READ_LINES));
        Some(read_unsaved(policy, path, text, start, lines))
    }

    /// Runs everything that has no side effect and returns what is left to approve and apply.
    pub fn stage(self, policy: &PolicyEngine) -> Result<Staged, ToolError> {
        Ok(match self {
            Self::ListFiles {
                subpath,
                max_results,
            } => Staged::Done(list_files(
                policy,
                subpath.as_deref(),
                max_results.unwrap_or(DEFAULT_LISTED_FILES),
            )?),
            Self::ReadFile {
                path,
                start_line,
                max_lines,
            } => Staged::Done(
                read_file(
                    policy,
                    &path,
                    start_line.unwrap_or(1),
                    max_lines.unwrap_or(MAX_READ_LINES),
                )?
                .output,
            ),
            Self::GrepSearch {
                pattern,
                subpath,
                case_insensitive,
                max_matches,
            } => Staged::Done(grep_search(
                policy,
                &pattern,
                subpath.as_deref(),
                case_insensitive.unwrap_or(false),
                max_matches.unwrap_or(DEFAULT_MATCHES),
            )?),
            Self::EditFile {
                path,
                old_text,
                new_text,
            } => Staged::Write(prepare_edit(policy, &path, &old_text, &new_text)?),
            Self::WriteFile { path, content } => {
                Staged::Write(prepare_write(policy, &path, &content)?)
            }
            Self::RunShell {
                command,
                timeout_secs,
                background,
            } => {
                if only_says_something(&command) {
                    return Err(ToolError::MessageAsCommand);
                }
                let background = background.unwrap_or(false);
                let (default, most) = if background {
                    (MAX_LIFETIME.as_secs(), MAX_LIFETIME.as_secs())
                } else {
                    (DEFAULT_SHELL_TIMEOUT_SECS, MAX_SHELL_TIMEOUT_SECS)
                };
                let timeout = timeout_secs.unwrap_or(default).clamp(1, most);
                Staged::Shell {
                    command,
                    timeout: Duration::from_secs(timeout),
                    background,
                }
            }
            Self::Background {
                ids,
                wait_secs,
                stop,
            } => Staged::Background {
                ids: ids.unwrap_or_default(),
                wait: Duration::from_secs(match wait_secs {
                    Some(0) => 0,
                    seconds => seconds
                        .unwrap_or(DEFAULT_WAIT_SECS)
                        .clamp(MIN_WAIT_SECS, MAX_WAIT_SECS),
                }),
                stop: stop.unwrap_or(false),
            },
            Self::AskUser { question, options } => ask(question, options)?,
        })
    }

    pub fn specs() -> Vec<ToolSpec> {
        let mut specs = reading_specs();
        specs.extend(changing_specs());
        specs.push(ask_user_spec());
        specs
    }
}

/// Characters a question and what is said of an option may have. The model is asked for less; this
/// sends back what nobody would read.
const MAX_QUESTION_CHARS: usize = 300;
const MAX_OPTION_CHARS: usize = 160;

/// A question is only put to the user when it has text, offers a real choice and is short enough
/// to be read at a glance.
fn ask(question: String, options: Vec<AnswerOption>) -> Result<Staged, ToolError> {
    if question.trim().is_empty() || !ANSWER_OPTIONS.contains(&options.len()) {
        return Err(ToolError::Question(options.len()));
    }
    let is_long = |text: &str, most: usize| text.chars().count() > most;
    let wordy = |option: &AnswerOption| {
        let description = option.description.as_deref().unwrap_or_default();
        is_long(&option.label, MAX_OPTION_CHARS) || is_long(description, MAX_OPTION_CHARS)
    };
    if is_long(&question, MAX_QUESTION_CHARS) || options.iter().any(wordy) {
        return Err(ToolError::WordyQuestion {
            question: MAX_QUESTION_CHARS,
            option: MAX_OPTION_CHARS,
        });
    }
    Ok(Staged::Ask { question, options })
}

/// Whether a command does nothing but print a fixed sentence. Some models talk to the user that
/// way, who then has to approve a command to be told something. Anything that is worked out, sent
/// on or a single word may have a purpose.
fn only_says_something(command: &str) -> bool {
    let Some((program, text)) = command.trim().split_once(char::is_whitespace) else {
        return false;
    };
    let prints = ["echo", "write-output", "write-host"];
    if !prints.contains(&program.to_ascii_lowercase().as_str()) {
        return false;
    }
    let text = text.trim();
    let within = |quote: char| text.strip_prefix(quote)?.strip_suffix(quote);
    let is_sentence = |text: &str| text.split_whitespace().nth(2).is_some();
    let single = within('\'').is_some_and(|text| {
        // Two in a row are how PowerShell writes one inside.
        !text.replace("''", "").contains('\'') && is_sentence(text)
    });
    let double =
        within('"').is_some_and(|text| !text.contains(['"', '$', '`']) && is_sentence(text));
    single || double
}

fn shortened(text: &str) -> String {
    text.chars().take(MAX_SUMMARY_CHARS).collect()
}

fn spec(
    name: &'static str,
    description: &'static str,
    required: &[&str],
    properties: Value,
) -> ToolSpec {
    let mut parameters = json!({ "type": "object", "required": required });
    parameters["properties"] = properties;
    ToolSpec {
        name,
        description,
        parameters,
    }
}

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn reading_specs() -> Vec<ToolSpec> {
    vec![
        spec(
            "list_files",
            "List the files in the workspace, or below `subpath`, honouring .gitignore.",
            &[],
            json!({
                "subpath": string("Directory relative to the workspace root, or the absolute path of one elsewhere."),
                "max_results": integer("Default 200, at most 500."),
            }),
        ),
        spec(
            "read_file",
            "Read a text file, each line with its number and a tab in front. Returns up to 600 \
             lines; leave `max_lines` out unless you need only a few, and go on with \
             `start_line` where a page ends.",
            &["path"],
            json!({
                "path": string("Path relative to the workspace root, or the absolute path of a file elsewhere."),
                "start_line": integer("First line, from 1 (default 1)."),
                "max_lines": integer("Default and maximum 600."),
            }),
        ),
        spec(
            "grep_search",
            "Search file contents with a regular expression (Rust `regex` syntax), honouring \
             .gitignore. Returns `path:line: text`.",
            &["pattern"],
            json!({
                "pattern": string("Regular expression; escape literal metacharacters."),
                "subpath": string("Directory or file to search, relative to the workspace root, or the absolute path of one elsewhere."),
                "case_insensitive": { "type": "boolean", "description": "Default false." },
                "max_matches": integer("Default 60, at most 200."),
            }),
        ),
    ]
}

fn changing_specs() -> Vec<ToolSpec> {
    vec![
        spec(
            "edit_file",
            "Replace `old_text` with `new_text` in an existing file. `old_text` must match the \
             file character for character and occur exactly once; include surrounding lines to \
             make it unique.",
            &["path", "old_text", "new_text"],
            json!({
                "path": string("Path relative to the workspace root."),
                "old_text": string("Exact text to replace."),
                "new_text": string("Replacement text."),
            }),
        ),
        spec(
            "write_file",
            "Create a file or replace its whole content, which you must have read in full. Use \
             `edit_file` to change an existing file.",
            &["path", "content"],
            json!({
                "path": string("Path relative to the workspace root."),
                "content": string("Complete new content of the file."),
            }),
        ),
        spec(
            "run_shell",
            "Run a non-interactive command in the workspace root (`sh -c` on Unix, PowerShell \
             on Windows) and return its exit code and output. With `background` it returns an \
             id at once and you go on working: for servers, and for builds or tests you need not \
             wait for. Such a command ends with the chat.",
            &["command"],
            json!({
                "command": string("Command line to run."),
                "timeout_secs": integer("Seconds until it is stopped (default 120, at most 600; in the background 4 hours)."),
                "background": { "type": "boolean", "description": "Default false." },
            }),
        ),
        spec(
            "background",
            "Wait for background commands and get their state and new output. Returns once all \
             of `ids` have ended or, without `ids`, the next one has; you are also told of an \
             end along with other results. Wait instead of looking again and again.",
            &[],
            json!({
                "ids": { "type": "array", "items": { "type": "string" } },
                "wait_secs": integer("Default 300, at most 1800; 0 only looks."),
                "stop": { "type": "boolean", "description": "Stop `ids` instead." },
            }),
        ),
    ]
}

fn ask_user_spec() -> ToolSpec {
    let option = json!({
        "type": "object",
        "required": ["label"],
        "properties": {
            "label": string("The answer in one to five words."),
            "description": string("What choosing it means, in at most 15 words. Leave it out if the label says it."),
        },
    });
    spec(
        "ask_user",
        "Ask the user one question and wait for the answer. Use it when a request is \
         ambiguous or a decision is theirs to make, never for something your tools can \
         find out. The user picks an option or answers in their own words.",
        &["question", "options"],
        json!({
            "question": string("One plain sentence of at most 25 words, without background, lists or reasons."),
            "options": {
                "type": "array",
                "minItems": ANSWER_OPTIONS.start(),
                "maxItems": ANSWER_OPTIONS.end(),
                "description": "The answers you consider reasonable, the one you recommend first.",
                "items": option,
            },
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_advertised_tool_parses_with_only_its_required_arguments() {
        for spec in BuiltinTool::specs() {
            let required = spec.parameters["required"].as_array().unwrap();
            let sample = |name: &str| match spec.parameters["properties"][name]["type"].as_str() {
                Some("array") => json!([]),
                _ => json!("x"),
            };
            let arguments: Value = required
                .iter()
                .map(|name| name.as_str().unwrap())
                .map(|name| (name.to_string(), sample(name)))
                .collect::<serde_json::Map<_, _>>()
                .into();

            let tool = BuiltinTool::parse(spec.name, &arguments);
            assert!(tool.is_ok(), "{}: {tool:?}", spec.name);
        }
    }

    #[test]
    fn a_command_that_only_talks_to_the_user_is_sent_back() {
        for command in [
            "Write-Output 'Commit 1a2b3c is on the branch.'",
            "echo \"All tests pass now.\"",
            "write-host 'That''s all there is.'\n",
        ] {
            assert!(only_says_something(command), "{command}");
        }
        for command in [
            "echo ok",
            "echo 'done'",
            "echo \"The path is $PATH\"",
            "echo 'one two three' > notes.txt",
            "echo 'one two three' | wc -w",
            "echo 'one two three'; git push; echo 'four five six'",
            "git commit -m 'one two three'",
        ] {
            assert!(!only_says_something(command), "{command}");
        }
    }

    #[test]
    fn null_arguments_are_treated_as_empty() {
        assert_eq!(
            BuiltinTool::parse("list_files", &Value::Null).unwrap(),
            BuiltinTool::ListFiles {
                subpath: None,
                max_results: None
            }
        );
    }

    #[test]
    fn parse_errors_tell_unknown_tools_from_bad_arguments() {
        assert!(matches!(
            BuiltinTool::parse("launch_rocket", &json!({})),
            Err(ToolError::UnknownTool { name, known })
                if name == "launch_rocket" && known.contains("read_file")
        ));
        let missing_path = BuiltinTool::parse("read_file", &json!({ "start_line": 3 }));
        assert!(matches!(
            missing_path,
            Err(ToolError::InvalidArguments { ref tool, .. }) if tool == "read_file"
        ));
        assert!(missing_path.unwrap_err().to_string().contains("path"));
    }

    #[test]
    fn a_question_needs_text_and_two_to_four_options() {
        let policy = PolicyEngine::new(
            std::env::temp_dir(),
            codevello_core::PermissionMode::ReadOnly,
            false,
            true,
        );
        let ask = |question: &str, options: usize| {
            let options: Vec<Value> = (0..options)
                .map(|n| json!({ "label": format!("option {n}") }))
                .collect();
            let arguments = json!({ "question": question, "options": options });
            BuiltinTool::parse("ask_user", &arguments).unwrap()
        };
        assert_eq!(ask("Which one?", 2).risk(), ToolRisk::Read);
        assert_eq!(ask("Which one?", 2).summary(), "Ask: Which one?");

        // (question, options, accepted)
        let cases = [
            ("Which one?", 2, true),
            ("Which one?", 4, true),
            ("Which one?", 1, false),
            ("Which one?", 5, false),
            ("  ", 3, false),
        ];
        for (question, options, accepted) in cases {
            let staged = ask(question, options).stage(&policy);
            assert_eq!(
                matches!(staged, Ok(Staged::Ask { .. })),
                accepted,
                "{question:?} with {options} options: {staged:?}"
            );
        }
        let wordy = |question: usize, description: usize| {
            let option = json!({ "label": "a", "description": "ä".repeat(description) });
            let arguments =
                json!({ "question": "ä".repeat(question), "options": [option, option] });
            let staged = BuiltinTool::parse("ask_user", &arguments)
                .unwrap()
                .stage(&policy);
            matches!(staged, Err(ToolError::WordyQuestion { .. }))
        };
        assert!(!wordy(MAX_QUESTION_CHARS, MAX_OPTION_CHARS));
        assert!(wordy(MAX_QUESTION_CHARS + 1, 1));
        assert!(wordy(1, MAX_OPTION_CHARS + 1));

        let described =
            json!({ "question": "?", "options": [{ "label": "a", "description": "b" }] });
        let Ok(BuiltinTool::AskUser { options, .. }) = BuiltinTool::parse("ask_user", &described)
        else {
            panic!("expected a question");
        };
        assert_eq!(options[0].description.as_deref(), Some("b"));
    }

    #[test]
    fn risk_and_target_path_follow_the_kind_of_call() {
        let edit = BuiltinTool::parse(
            "edit_file",
            &json!({ "path": "src/lib.rs", "old_text": "a", "new_text": "b" }),
        )
        .unwrap();
        assert_eq!(edit.risk(), ToolRisk::Write);
        assert_eq!(edit.target_path(), Some("src/lib.rs"));
        assert_eq!(edit.summary(), "Edit src/lib.rs");

        let shell = BuiltinTool::parse("run_shell", &json!({ "command": "cargo test" })).unwrap();
        assert_eq!(shell.risk(), ToolRisk::Shell);
        assert_eq!(shell.target_path(), None);
        assert_eq!(shell.summary(), "$ cargo test");
    }
}
