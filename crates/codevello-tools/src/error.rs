//! Failures a tool call can report back to the model.

use std::io;

/// The messages are written for the model: each one says what to do differently.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("unknown tool `{0}`")]
    UnknownTool(String),
    #[error("invalid arguments for `{tool}`: {source}")]
    InvalidArguments {
        tool: String,
        #[source]
        source: serde_json::Error,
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
    #[error("cannot write `{path}`: {source}")]
    Write {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("`{0}` changed after the diff was shown; read it again and repeat the change")]
    Stale(String),
    #[error(
        "`old_text` was not found in `{0}`; it must match the file exactly, including whitespace"
    )]
    NoMatch(String),
    #[error("`old_text` matches {count} places in `{path}`; include more surrounding lines to make it unique")]
    AmbiguousMatch { path: String, count: usize },
    #[error("`ask_user` needs a question and two to four options, but got {0} options")]
    Question(usize),
    #[error("invalid search pattern: {0}")]
    Pattern(#[from] regex::Error),
}
