//! Everything the agent loop reports to, or asks of, its front end.

use crate::saved::SavedHistory;
use codevello_core::{Image, ImageError, PermissionMode, Place};
use codevello_llm::{ContextWindow, TokenUsage};
use codevello_tools::{AnswerOption, FileChange, UnifiedDiff};
use tokio::sync::oneshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalDecision {
    AllowOnce,
    /// Also every later call of this tool; of commands only this one, word for word; of another
    /// repository every file in it.
    AllowForSession,
    /// Also every everyday command that starts like this one, see
    /// [`ApprovalKind::ShellCommand::beginning`].
    AllowAlike,
    /// From now on in every chat. Only for [`ApprovalKind::ReadElsewhere`], and only once the
    /// front end has written the folder into the user's settings, where it can be taken back.
    AllowAlways,
    Deny,
}

#[derive(Debug, Clone)]
pub enum ApprovalKind {
    FileWrite {
        diff: UnifiedDiff,
    },
    ShellCommand {
        command: String,
        /// What [`ApprovalDecision::AllowAlike`] would cover, such as `npm test`. `None` where
        /// that answer is not to be offered.
        beginning: Option<String>,
        /// Where it runs, if that is not the root of the workspace.
        directory: Option<String>,
    },
    McpWrite {
        server: String,
        tool: String,
        args_preview: String,
    },
    /// Files of another repository, or of a folder outside the project, are to be read. The
    /// answer is about the place and not only about the file that is wanted now.
    ReadElsewhere {
        place: Place,
    },
}

impl ApprovalKind {
    /// Whether "for the session" is an answer worth offering in `mode`: only where the policy
    /// would then stop asking. A file change that is asked about is to be seen every time,
    /// read-only asks for every command again, and what the auto mode stops for it stops for
    /// each time.
    pub fn can_allow_for_session(&self, mode: PermissionMode) -> bool {
        match self {
            Self::FileWrite { .. } => false,
            Self::ShellCommand { .. } => mode == PermissionMode::AskOnWrite,
            Self::McpWrite { .. } => mode != PermissionMode::ReadOnly,
            // Reading is the same in every mode.
            Self::ReadElsewhere { .. } => true,
        }
    }

    /// Whether [`ApprovalDecision::AllowAlways`] is an answer.
    pub fn can_allow_always(&self) -> bool {
        matches!(self, Self::ReadElsewhere { .. })
    }

    /// The beginning of a command that can be allowed for the session in `mode`, if any.
    pub fn beginning_to_allow(&self, mode: PermissionMode) -> Option<&str> {
        match self {
            Self::ShellCommand { beginning, .. } if mode == PermissionMode::AskOnWrite => {
                beginning.as_deref()
            }
            _ => None,
        }
    }
}

pub struct ApprovalRequest {
    /// The call that waits for the answer.
    pub call_id: String,
    pub tool_name: String,
    pub reason: String,
    pub kind: ApprovalKind,
    /// The file before and after, for a file write: a front end with a diff view of its own
    /// compares these instead of drawing the prepared lines of the diff.
    pub change: Option<FileChange>,
    pub responder: oneshot::Sender<ApprovalDecision>,
}

/// A question the model asks through `ask_user`. The answer is an option's label or the
/// user's own words; `None`, like a dropped responder, means they declined to answer.
pub struct Question {
    /// The call that waits for the answer. `None` if the program asks on its own.
    pub call_id: Option<String>,
    pub question: String,
    pub options: Vec<AnswerOption>,
    pub responder: oneshot::Sender<Option<String>>,
}

/// A file the agent is about to change that has unsaved changes in the editor. `true` once the
/// user has saved or discarded them; a dropped responder means the change is not wanted.
pub struct UnsavedFile {
    /// The call that wants to change it.
    pub call_id: String,
    pub path: String,
    pub responder: oneshot::Sender<bool>,
}

/// What compacting did to the history, counted in messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compaction {
    pub before: usize,
    pub after: usize,
    /// The model wrote the summary; otherwise one-line previews stand in for it, which only
    /// happens when the user asked for compaction.
    pub summarised: bool,
    /// The context window was nearly full, as opposed to the user asking for it.
    pub automatic: bool,
}

#[derive(Debug, Clone)]
pub struct AttachedFileInfo {
    pub path: String,
    pub lines: usize,
    pub bytes: usize,
    /// For an image, or why it cannot be attached.
    pub image: Option<Result<Image, ImageError>>,
}

impl AttachedFileInfo {
    pub(crate) fn image(&self) -> Option<&Image> {
        self.image.as_ref()?.as_ref().ok()
    }
}

/// Calls that only read may run at the same time, so their events may alternate. Each names the
/// call it belongs to.
pub enum AgentEvent {
    ThinkingDelta(String),
    TextDelta(String),
    ToolStarted {
        call_id: String,
        tool_name: String,
        summary: String,
    },
    /// What the running command has printed so far, without secrets and cut in the middle if
    /// long. Each one replaces the one before; several may be left out between two.
    ToolOutput {
        call_id: String,
        output: String,
    },
    ToolFinished {
        call_id: String,
        tool_name: String,
        summary: String,
        is_error: bool,
        duration_ms: u128,
        /// All a command printed, in the form of [`Self::ToolOutput`].
        output: Option<String>,
        diff: Option<UnifiedDiff>,
        /// The file before and after, when the call changed or tried to change one.
        change: Option<FileChange>,
    },
    ApprovalRequested(ApprovalRequest),
    QuestionAsked(Question),
    /// Only from an engine that was given [`crate::OpenFiles`].
    UnsavedChanges(UnsavedFile),
    /// The model stopped at the output limit of `max_tokens`; its answer is incomplete.
    OutputTruncated {
        max_tokens: u32,
    },
    Compacted(Compaction),
    /// The context window is nearly full and no summary could be written. The history is
    /// unchanged and the turn goes on.
    CompactionFailed(String),
    /// The model proposes something the user can put into effect with the front end's own means.
    /// Only from an engine that was given [`crate::HostTools`].
    Proposed {
        call_id: String,
        proposal: serde_json::Value,
    },
    McpAuthRequired {
        server: String,
        detail: String,
    },
    /// How full the context is, and how much there is as far as anyone knows.
    UsageUpdated {
        usage: TokenUsage,
        window: ContextWindow,
    },
    /// The history after a step of the turn, for a front end that stores conversations. The
    /// answer that ends a turn is not reported: by then the engine can be asked itself.
    HistoryChanged(SavedHistory),
    /// The endpoint refused a request because of its images; the error follows. They are left
    /// out when the turn goes on.
    ImagesRefused {
        /// The model sees none at all, as opposed to not taking one of these.
        by_model: bool,
    },
    /// What the [`crate::Inbox`] last handed over is part of the conversation from here on.
    MessagesTaken,
    TurnCompleted,
    Error(String),
}
