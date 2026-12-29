//! The commands that run in the background, for the editor to show and to stop.

use crate::protocol::{params, SessionRef};
use crate::rpc::RpcError;
use crate::server::Server;
use crate::session::Session;
use crate::turn::Channel;
use crate::EXTENSION_PREFIX;
use codevello_tools::{BackgroundCommand, BackgroundCommands, BackgroundState};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Weak;
use std::time::Duration;

/// How often the last line of output is looked at while something runs.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OneCommand {
    session_id: String,
    id: String,
}

impl Server {
    pub(crate) async fn commands(&self, action: &str, request: Value) -> Result<Value, RpcError> {
        if action == "list" {
            let at: SessionRef = params(request)?;
            let commands = &self.session(&at.session_id)?.commands;
            return Ok(json!({ "commands": listed(commands) }));
        }
        let wanted: OneCommand = params(request)?;
        let session = self.session(&wanted.session_id)?;
        let unknown = || RpcError::refused("unknown_command", "This command is no longer known.");
        let output = session.commands.output(&wanted.id).ok_or_else(unknown)?;
        match action {
            "output" => Ok(json!({ "id": wanted.id, "output": output })),
            "stop" => {
                let by = BackgroundState::StoppedByUser;
                let stopped = session.commands.stop(&wanted.id, by);
                if stopped {
                    session.commands.ended(&[wanted.id]).await;
                }
                let commands = listed(&session.commands);
                Ok(json!({ "stopped": stopped, "commands": commands }))
            }
            _ => Err(RpcError::method_not_found(action)),
        }
    }
}

fn listed(commands: &BackgroundCommands) -> Value {
    commands.list().iter().map(shown).collect()
}

fn shown(command: &BackgroundCommand) -> Value {
    let (state, exit_code) = match command.state {
        BackgroundState::Running => ("running", None),
        BackgroundState::Exited(code) => ("exited", code),
        BackgroundState::TimedOut => ("timedOut", None),
        BackgroundState::StoppedByUser => ("stoppedByUser", None),
        BackgroundState::StoppedByModel => ("stoppedByModel", None),
    };
    json!({
        "id": command.id,
        "command": command.command,
        "state": state,
        "exitCode": exit_code,
        "startedAt": command.started_at.to_string(),
        "endedAt": command.ended_at.as_ref().map(ToString::to_string),
        "lastLine": command.last_line,
    })
}

/// Tells the editor of every change to the commands of `session` for as long as it is open.
pub(crate) async fn report(channel: Channel, session: Weak<Session>) {
    let Some(mut changes) = session.upgrade().map(|session| session.commands.changes()) else {
        return;
    };
    let mut known = json!([]);
    loop {
        changes.mark_unchanged();
        let Some((id, current, runs)) = session.upgrade().map(|session| {
            let commands = &session.commands;
            let runs = commands.running() > 0;
            (session.id.clone(), listed(commands), runs)
        }) else {
            return;
        };
        if current != known {
            let params = json!({ "sessionId": id, "commands": current });
            let method = format!("{EXTENSION_PREFIX}commands/changed");
            channel.out.notify(&method, params).await;
            known = current;
        }
        tokio::select! {
            told = changes.changed() => if told.is_err() { return },
            () = tokio::time::sleep(LOOK_AGAIN), if runs => {}
        }
    }
}
