//! Built-in workspace tools: typed calls, policy-confined file access and shell execution.

mod arguments;
mod background;
mod diff;
mod error;
mod files;
mod locate;
mod noise;
mod output;
mod shell;
mod tool;

pub use arguments::{tidied, usage};
pub use background::{
    AllChats, BackgroundCommand, BackgroundCommands, BackgroundState, News, MAX_LIFETIME,
    MAX_RUNNING, MAX_RUNNING_IN_ALL,
};
pub use diff::{DiffLine, DiffLineKind, UnifiedDiff};
pub use error::ToolError;
pub use files::{
    is_shown_whole, prepare_undo, read_bytes, read_file, read_unsaved, text_on_disk, FileChange,
    FileExcerpt, PendingFileWrite, PendingUndo, ToolOutput,
};
pub use output::{truncate_middle, CommandOutput};
pub use shell::{run_shell_command, ShellResult};
pub use tool::{AnswerOption, BuiltinTool, Staged, ToolSpec};
