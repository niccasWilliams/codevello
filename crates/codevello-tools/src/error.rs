//! Failures a tool call can report back to the model.

use std::io;

/// The messages are written for the model: each one says what to do differently.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("there is no tool `{name}`; the built-in ones are {known}")]
    UnknownTool { name: String, known: String },
    #[error("invalid arguments for `{tool}`: {problem}. It takes {usage}")]
    InvalidArguments {
        tool: String,
        problem: String,
        /// Every argument with its type.
        usage: String,
    },
    /// The policy engine refused the path; the message is its reason.
    #[error("{0}")]
    Blocked(String),
    #[error("`{0}` is a protected file and cannot be accessed")]
    Protected(String),
    #[error("cannot read `{path}`: {source}")]
    Read {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("there is no `{path}`{similar}")]
    NotFound { path: String, similar: String },
    #[error("cannot write `{path}`: {source}")]
    Write {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("`{0}` changed after the diff was shown; read it again and repeat the change")]
    Stale(String),
    #[error("`old_text` was not found in `{path}`. {hint}")]
    NoMatch { path: String, hint: String },
    #[error("`old_text` is in `{path}` {count} times, in lines {lines}; include more surrounding lines to name one place")]
    AmbiguousMatch {
        path: String,
        count: usize,
        lines: String,
    },
    #[error("nothing to change in `{0}`: the new text is the same as the old one")]
    Unchanged(String),
    #[error("`ask_user` needs a question and two to four options, but got {0} options")]
    Question(usize),
    #[error(
        "the question is too long to be read at a glance, so the user has not seen it. Ask again in \
         one short sentence (at most {question} characters, {option} for each option). If background \
         is needed, write two or three sentences of it in your reply before the call"
    )]
    WordyQuestion { question: usize, option: usize },
    #[error(
        "the command only prints a message, and the user does not read command output. Nothing was \
         run. Write the message in your reply instead"
    )]
    MessageAsCommand,
    #[error("invalid search pattern: {0}. Escape characters meant literally, such as \\( or \\[")]
    Pattern(#[from] regex::Error),
}
