//! Built-in workspace tools: typed calls, policy-confined file access and shell execution.

mod diff;
mod error;
mod files;
mod shell;
mod tool;

pub use diff::{DiffLine, DiffLineKind, UnifiedDiff};
pub use error::ToolError;
pub use files::{read_file, FileChange, FileExcerpt, PendingFileWrite, ToolOutput};
pub use shell::{run_shell_command, truncate_middle, ShellResult};
pub use tool::{AnswerOption, BuiltinTool, Staged, ToolSpec};
