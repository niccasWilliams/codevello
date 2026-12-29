//! Shell execution with a scrubbed environment, a hard timeout and bounded output.

use crate::output::{CommandOutput, Stream, MAX_OUTPUT_CHARS};
use codevello_core::environment::SHELL;
use codevello_process::ProcessTree;
use std::borrow::Cow;
use std::future::Future;
use std::path::Path;
use std::pin::pin;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::Instant;

/// How long a command that has ended may go without printing before its output counts as
/// complete, and how long it is read at most. Only something it left running in the
/// background can still hold the pipe by then.
const QUIET_AFTER_EXIT: Duration = Duration::from_millis(200);
const MAX_AFTER_EXIT: Duration = Duration::from_secs(1);

/// Environment variables whose name contains one of these are not passed to the command, so
/// provider keys and cloud credentials in the parent environment stay out of reach.
const SECRET_NAME_MARKERS: [&str; 6] =
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL"];

#[derive(Debug, Clone)]
pub struct ShellResult {
    /// `None` if the command could not start, timed out or was killed by a signal.
    pub exit_code: Option<i32>,
    /// What the command printed, up to the timeout if it ran into it.
    pub output: String,
    pub timed_out: bool,
    /// The command ended, but something it started still runs and holds its output.
    pub left_running: bool,
}

impl ShellResult {
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }

    fn failed(error: &std::io::Error) -> Self {
        Self {
            exit_code: None,
            output: format!("The command could not be started: {error}"),
            timed_out: false,
            left_running: false,
        }
    }
}

/// Runs `command` through the platform shell in `cwd`. What it prints can be followed in
/// `output` meanwhile, and is still there after this future was dropped to interrupt it.
///
/// A command that times out or is interrupted is stopped with everything it started. One that
/// ends by itself may leave a server behind on purpose: that keeps running, but nothing it
/// prints afterwards is kept.
pub async fn run_shell_command(
    cwd: &Path,
    command: &str,
    timeout: Duration,
    output: &CommandOutput,
) -> ShellResult {
    match ProcessTree::spawn(shell(cwd, command)) {
        Ok(tree) => run(tree, timeout, output, AtTheEnd::Release).await,
        Err(error) => ShellResult::failed(&error),
    }
}

/// [`run_shell_command`] for a command nobody waits for. Nothing it starts outlives it, nor
/// this program, not even one that is killed.
pub(crate) async fn run_guarded(
    cwd: &Path,
    command: &str,
    lifetime: Duration,
    output: &CommandOutput,
) -> ShellResult {
    match ProcessTree::spawn_guarded(shell(cwd, command)) {
        Ok(tree) => run(tree, lifetime, output, AtTheEnd::Kill).await,
        Err(error) => ShellResult::failed(&error),
    }
}

/// What becomes of the processes a command leaves behind when it ends by itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AtTheEnd {
    Release,
    Kill,
}

async fn run(
    mut tree: ProcessTree,
    timeout: Duration,
    output: &CommandOutput,
    at_the_end: AtTheEnd,
) -> ShellResult {
    // Tasks of their own, which outlive this future for as long as somebody holds the pipe.
    let (stdout, stderr) = tree.take_output();
    let stdout = tokio::spawn(output.clone().read(Stream::Stdout, stdout));
    let stderr = tokio::spawn(output.clone().read(Stream::Stderr, stderr));

    let Ok(status) = tokio::time::timeout(timeout, tree.wait()).await else {
        drop(tree);
        return ShellResult {
            exit_code: None,
            output: output.text(MAX_OUTPUT_CHARS),
            timed_out: true,
            left_running: false,
        };
    };
    let mut tree = Some(tree);
    if at_the_end == AtTheEnd::Kill {
        tree = None;
    }
    let complete = settled(output, async { tokio::join!(stdout, stderr) }).await;
    if let Some(tree) = tree {
        tree.release();
    }
    output.stop();
    match status {
        Ok(status) => ShellResult {
            exit_code: status.code(),
            output: output.text(MAX_OUTPUT_CHARS),
            timed_out: false,
            left_running: !complete,
        },
        Err(error) => ShellResult::failed(&error),
    }
}

/// Waits for the rest of the output of a command that has ended; whether that was all of it.
async fn settled(output: &CommandOutput, ended: impl Future) -> bool {
    let mut ended = pin!(ended);
    let started = Instant::now();
    loop {
        let before = output.bytes();
        if tokio::time::timeout(QUIET_AFTER_EXIT, &mut ended)
            .await
            .is_ok()
        {
            return true;
        }
        if output.bytes() == before || started.elapsed() >= MAX_AFTER_EXIT {
            return false;
        }
    }
}

fn shell(cwd: &Path, command: &str) -> Command {
    let mut process = Command::new(SHELL.program);
    process
        .args(SHELL.args)
        .arg(in_utf8(command).as_ref())
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, _) in std::env::vars_os() {
        if is_secret_name(&name.to_string_lossy()) {
            process.env_remove(name);
        }
    }
    process
}

/// Windows PowerShell writes to a pipe in the code page of old consoles, which turns every umlaut
/// into a mark that cannot be read. Where a policy forbids the change, the command runs as before.
const UTF8_OUTPUT: &str =
    "try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch {}; ";

/// `command` with [`UTF8_OUTPUT`] in front on Windows, unless it begins with something that has
/// to be the first of a script.
fn in_utf8(command: &str) -> Cow<'_, str> {
    let start = command.trim_start().to_ascii_lowercase();
    let first = [
        "using ",
        "param",
        "[cmdletbinding",
        "begin",
        "process",
        "end",
        "dynamicparam",
    ];
    if cfg!(windows) && !first.iter().any(|word| start.starts_with(word)) {
        Cow::Owned(format!("{UTF8_OUTPUT}{command}"))
    } else {
        Cow::Borrowed(command)
    }
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    SECRET_NAME_MARKERS
        .iter()
        .any(|marker| name.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_core::SecretRedactor;
    use tempfile::tempdir;

    const LONG: Duration = Duration::from_secs(60);

    fn output() -> CommandOutput {
        CommandOutput::new(SecretRedactor::new())
    }

    async fn run(command: &str, timeout: Duration) -> ShellResult {
        let dir = tempdir().unwrap();
        run_shell_command(dir.path(), command, timeout, &output()).await
    }

    #[tokio::test]
    async fn umlauts_in_the_output_arrive_and_the_exit_code_stays() {
        let command = if cfg!(windows) {
            "Write-Output 'Grüße, 5 €'; cmd /c exit 3; exit $LASTEXITCODE"
        } else {
            "echo 'Grüße, 5 €'; exit 3"
        };
        let result = run(command, LONG).await;
        assert_eq!(result.output.trim_end(), "Grüße, 5 €");
        assert_eq!(result.exit_code, Some(3));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_script_that_must_begin_with_its_parameters_still_runs() {
        let result = run("param($Name = 'x') Write-Output \"got $Name\"", LONG).await;
        assert_eq!(result.output.trim_end(), "got x");
    }

    #[test]
    fn secret_looking_variables_are_recognised_by_name() {
        for secret in [
            "OPENAI_API_KEY",
            "github_token",
            "DB_PASSWORD",
            "AWS_SECRET_ACCESS_KEY",
        ] {
            assert!(is_secret_name(secret), "{secret}");
        }
        for harmless in ["PATH", "HOME", "HTTPS_PROXY", "SSH_AUTH_SOCK", "JAVA_HOME"] {
            assert!(!is_secret_name(harmless), "{harmless}");
        }
    }

    #[tokio::test]
    async fn reports_exit_code_and_labels_stderr() {
        let command = if cfg!(windows) {
            "Write-Output out; [Console]::Error.WriteLine('err'); exit 3"
        } else {
            "echo out; echo err >&2; exit 3"
        };
        let result = run(command, LONG).await;

        assert_eq!(result.exit_code, Some(3));
        assert!(!result.succeeded() && !result.left_running);
        assert_eq!(result.output.replace('\r', ""), "out\n[stderr]\nerr\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_beyond_the_limit_does_not_stall_the_command() {
        let result = run("head -c 3000000 /dev/zero | tr '\\0' x; echo done", LONG).await;

        assert_eq!(result.exit_code, Some(0));
        assert!(result.output.ends_with("xdone\n"));
        assert!(result.output.chars().count() < MAX_OUTPUT_CHARS + 100);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_exceeding_the_timeout_is_stopped_and_keeps_its_output() {
        let command = "echo building; echo careful >&2; sleep 30";
        let result = run(command, Duration::from_millis(500)).await;

        assert!(result.timed_out);
        assert_eq!(result.exit_code, None);
        assert_eq!(result.output, "building\n[stderr]\ncareful\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_background_process_neither_holds_up_the_command_nor_dies_with_it() {
        let dir = tempdir().unwrap();
        // It prints again after the command has ended: with nobody reading, that would kill it.
        let command = "(sleep 0.6; echo late; echo later; echo x > survived) & echo started";
        let started = Instant::now();

        let result = run_shell_command(dir.path(), command, LONG, &output()).await;

        assert!(started.elapsed() < LONG / 4, "{:?}", started.elapsed());
        assert_eq!(result.exit_code, Some(0));
        assert_eq!(result.output, "started\n");
        assert!(result.left_running);
        appears(&dir.path().join("survived")).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_background_process_that_never_stops_printing_does_not_hold_up_the_command() {
        // Ends on its own should it not be stopped, so that a failed test leaves nothing behind.
        let command = "(for i in $(seq 200); do echo tick; sleep 0.02; done) & echo started";
        let started = Instant::now();

        let result = run(command, LONG).await;

        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(result.left_running && result.output.contains("tick"));
    }

    async fn appears(file: &Path) {
        let written = async {
            while !file.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let written = tokio::time::timeout(LONG, written).await;
        assert!(written.is_ok(), "{} was never written", file.display());
    }

    /// A command whose background process writes to `beat` until it is killed.
    const HEARTBEAT: &str = if cfg!(windows) {
        "Write-Output started; \
         Start-Process -NoNewWindow powershell.exe -ArgumentList '-NoProfile', '-Command', \
         '\"for ($i = 0; $i -lt 1200; $i++) { Add-Content beat x; Start-Sleep -Milliseconds 50 }\"'; \
         Start-Sleep 60"
    } else {
        "echo started; (while :; do echo x >> beat; sleep 0.02; done) & wait"
    };

    async fn assert_silent(dir: &Path) {
        let beats = || std::fs::metadata(dir.join("beat")).unwrap().len();
        // A write that was under way when the process was stopped may still land.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let last = beats();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(beats(), last, "the background process is still running");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_also_stops_what_the_command_started() {
        let dir = tempdir().unwrap();
        let limit = Duration::from_millis(500);

        let result = run_shell_command(dir.path(), HEARTBEAT, limit, &output()).await;

        assert!(result.timed_out);
        assert_silent(dir.path()).await;
    }

    #[tokio::test]
    async fn an_interrupted_command_takes_its_children_with_it_and_leaves_its_output() {
        let dir = tempdir().unwrap();
        let (beat, output) = (dir.path().join("beat"), output());

        tokio::select! {
            result = run_shell_command(dir.path(), HEARTBEAT, LONG, &output) => {
                panic!("ended by itself: {result:?}")
            }
            () = appears(&beat) => {}
        }

        assert_silent(dir.path()).await;
        assert_eq!(output.text(100).trim_end(), "started");
    }

    /// The job object must not take along what a finished command left running.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_background_process_outlives_the_command_that_started_it() {
        let dir = tempdir().unwrap();
        let command = "Start-Process -NoNewWindow powershell.exe -ArgumentList '-NoProfile', \
                       '-Command', '\"Start-Sleep 5; Set-Content survived x\"'";
        let survived = dir.path().join("survived");

        let result = run_shell_command(dir.path(), command, LONG, &output()).await;

        assert_eq!(result.exit_code, Some(0), "{}", result.output);
        assert!(!survived.exists(), "the command waited for it");
        appears(&survived).await;
    }
}
