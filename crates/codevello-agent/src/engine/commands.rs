//! Commands that run while the model goes on working.

use super::{AgentEngine, ToolOutcome};
use crate::loops::Effect;
use codevello_llm::ChatMessage;
use codevello_tools::{BackgroundCommands, BackgroundState, BuiltinTool};
use std::time::Duration;

impl AgentEngine {
    /// The commands of this conversation, for a front end to show and to stop.
    pub fn background(&self) -> BackgroundCommands {
        self.background.clone()
    }

    /// Goes on with commands that belong to the same conversation, opened again.
    pub fn set_background(&mut self, commands: BackgroundCommands) {
        self.background = commands;
    }

    pub(super) async fn start_in_background(
        &self,
        command: &str,
        lifetime: Duration,
    ) -> ToolOutcome {
        let cwd = self.policy.read().await.workspace_root().to_path_buf();
        let redactor = self.redactor.clone();
        match self.background.start(&cwd, command, lifetime, redactor) {
            Ok(id) => {
                let content = format!(
                    "Started in the background as {id}. How it goes is not known yet: do what \
                     does not depend on it, then wait with `background`."
                );
                ToolOutcome::ok(content, format!("Running in the background as {id}")).progress()
            }
            Err(why) => ToolOutcome::failed(why, "Not started"),
        }
    }

    /// Waits for commands, looks at them or stops them. A message of the user ends a wait.
    pub(super) async fn ask_background(
        &self,
        ids: &[String],
        wait: Duration,
        stop: bool,
    ) -> ToolOutcome {
        if stop && ids.is_empty() {
            let content = "Say with `ids` which commands to stop.".to_owned();
            return ToolOutcome::failed(content, "Nothing to stop");
        }
        // An unknown id is said at once and not after the wait.
        if let Err(why) = self.background.news(ids) {
            return ToolOutcome::failed(why, "Unknown command");
        }
        self.background.take_back();
        let mut cut_short = false;
        if stop {
            for id in ids {
                self.background.stop(id, BackgroundState::StoppedByModel);
            }
            // The processes are killed, which takes no time worth a limit.
            self.background.ended(ids).await;
        } else if !wait.is_zero() {
            tokio::select! {
                biased;
                () = self.background.ended(ids) => {}
                () = self.message_arrived() => cut_short = true,
                () = tokio::time::sleep(wait) => {}
            }
        }
        let news = match self.background.news(ids) {
            Ok(news) => news,
            Err(why) => return ToolOutcome::failed(why, "Unknown command"),
        };
        let mut content = news.text;
        if cut_short {
            content.push_str("\n\n[The wait ended early because the user has written something.]");
        }
        let effect = match (stop, news.is_new, wait.is_zero()) {
            (true, ..) => Effect::Progress,
            (false, false, true) => Effect::Polled,
            _ => Effect::Waited,
        };
        let running = self.background.running();
        let summary = match running {
            0 => "None is running".to_owned(),
            1 => "1 is running".to_owned(),
            _ => format!("{running} are running"),
        };
        ToolOutcome {
            effect: Some(effect),
            ..ToolOutcome::ok(content, summary)
        }
    }

    async fn message_arrived(&self) {
        match &self.inbox {
            Some(inbox) => inbox.arrived().await,
            None => std::future::pending().await,
        }
    }

    /// Tells the model along with the last result which commands have ended meanwhile.
    pub(super) fn tell_endings(&mut self) {
        if let Some(note) = self.background.endings(true) {
            self.add_to_last(&note);
            self.background.confirm();
        }
    }

    /// The same in front of what the user writes next.
    pub(super) fn with_endings(&self, mut prompt: ChatMessage) -> ChatMessage {
        if let Some(note) = self.background.endings(false) {
            prompt.content = format!("{note}\n\n{}", prompt.content);
        }
        prompt
    }

    /// Has the commands to come numbered behind those `history` knows, which are gone.
    pub(super) fn number_commands(&self) {
        let calls = self.history.iter().flat_map(|message| &message.tool_calls);
        let started = calls.filter(|call| {
            matches!(
                BuiltinTool::parse(&call.name, &call.arguments),
                Ok(BuiltinTool::RunShell {
                    background: Some(true),
                    ..
                })
            )
        });
        self.background.number_from(started.count());
    }
}
