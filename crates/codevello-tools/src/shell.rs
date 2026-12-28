//! Shell execution with a scrubbed environment, a hard timeout and bounded output.

use codevello_core::environment::SHELL;
use codevello_core::SecretRedactor;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

const MAX_OUTPUT_CHARS: usize = 16_000;
/// Bytes kept from the start and from the end of each output stream while the command runs.
/// A character takes at most four bytes, so either end alone can fill the final output.
const CAPTURED_END_BYTES: usize = MAX_OUTPUT_CHARS * 4;

/// Environment variables whose name contains one of these are not passed to the command, so
/// provider keys and cloud credentials in the parent environment stay out of reach.
const SECRET_NAME_MARKERS: [&str; 6] =
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL"];

#[derive(Debug, Clone)]
pub struct ShellResult {
    /// `None` if the command could not start, timed out or was killed by a signal.
    pub exit_code: Option<i32>,
    pub output: String,
    pub timed_out: bool,
}

impl ShellResult {
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0)
    }
}

/// Runs `command` through the platform shell in `cwd`.
pub async fn run_shell_command(
    cwd: &Path,
    command: &str,
    timeout: Duration,
    redactor: &SecretRedactor,
) -> ShellResult {
    let mut process = Command::new(SHELL.program);
    process
        .args(SHELL.args)
        .arg(command)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Without this a timed-out command would keep running after we stop waiting for it.
        .kill_on_drop(true);
    // A group of its own, so that whatever the command starts can be stopped along with it.
    #[cfg(unix)]
    process.process_group(0);
    for (name, _) in std::env::vars_os() {
        if is_secret_name(&name.to_string_lossy()) {
            process.env_remove(name);
        }
    }

    match tokio::time::timeout(timeout, finish(process)).await {
        Ok(Ok((status, mut output, stderr))) => {
            if !stderr.is_empty() {
                if !output.is_empty() && !output.ends_with('\n') {
                    output.push('\n');
                }
                output.push_str("[stderr]\n");
                output.push_str(&stderr);
            }
            ShellResult {
                exit_code: status.code(),
                output: truncate_middle(&redactor.redact(&output), MAX_OUTPUT_CHARS).into_owned(),
                timed_out: false,
            }
        }
        Ok(Err(error)) => ShellResult {
            exit_code: None,
            output: format!("The command could not be started: {error}"),
            timed_out: false,
        },
        Err(_) => ShellResult {
            exit_code: None,
            output: format!(
                "The command was stopped after the {}s timeout.",
                timeout.as_secs()
            ),
            timed_out: true,
        },
    }
}

/// Waits for the command while draining both streams, so a full pipe never stalls it.
async fn finish(mut process: Command) -> std::io::Result<(ExitStatus, String, String)> {
    let mut child = process.spawn()?;
    #[cfg(unix)]
    let mut group = ProcessGroup::led_by(&child);
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (stdout, stderr, status) = tokio::join!(capture(stdout), capture(stderr), child.wait());
    // A command that ended by itself may leave a server behind on purpose.
    #[cfg(unix)]
    group.release();
    Ok((status?, stdout, stderr))
}

/// Kills every process in the group when dropped, which happens when the command runs into
/// its timeout and when the user interrupts it.
#[cfg(unix)]
struct ProcessGroup(Option<rustix::process::Pid>);

#[cfg(unix)]
impl ProcessGroup {
    fn led_by(child: &tokio::process::Child) -> Self {
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
        Self(pid.and_then(rustix::process::Pid::from_raw))
    }

    fn release(&mut self) {
        self.0 = None;
    }
}

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(leader) = self.0 {
            // Fails only when nothing is left to kill.
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
    }
}

/// Reads a stream to its end but keeps only its two ends: a command that prints without
/// limit must not take the memory of the machine with it.
async fn capture(stream: Option<impl AsyncRead + Unpin>) -> String {
    let mut kept = Captured::default();
    // On the heap: two of these inside the command's future would make it a large one to move.
    let mut chunk = vec![0u8; 8 * 1024];
    if let Some(mut stream) = stream {
        while let Ok(read @ 1..) = stream.read(&mut chunk).await {
            kept.push(&chunk[..read]);
        }
    }
    kept.into_text()
}

#[derive(Default)]
struct Captured {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    dropped: usize,
}

impl Captured {
    fn push(&mut self, chunk: &[u8]) {
        let room = CAPTURED_END_BYTES - self.head.len();
        let (start, rest) = chunk.split_at(room.min(chunk.len()));
        self.head.extend_from_slice(start);
        self.tail.extend(rest);
        let excess = self.tail.len().saturating_sub(CAPTURED_END_BYTES);
        self.tail.drain(..excess);
        self.dropped += excess;
    }

    fn into_text(self) -> String {
        let mut bytes = self.head;
        if self.dropped > 0 {
            bytes.extend_from_slice(format!("\n… {} bytes omitted …\n", self.dropped).as_bytes());
        }
        bytes.extend(self.tail);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    SECRET_NAME_MARKERS
        .iter()
        .any(|marker| name.contains(marker))
}

/// Keeps the start and the end of `text` when it exceeds `max_chars`. A quarter comes from
/// the start: failures usually show at the end.
pub fn truncate_middle(text: &str, max_chars: usize) -> Cow<'_, str> {
    let total = text.chars().count();
    if total <= max_chars {
        return Cow::Borrowed(text);
    }
    let head = max_chars / 4;
    let byte_at = |chars: usize| {
        text.char_indices()
            .nth(chars)
            .map_or(text.len(), |(i, _)| i)
    };
    let (head_end, tail_start) = (byte_at(head), byte_at(total - (max_chars - head)));
    Cow::Owned(format!(
        "{}\n… {} characters omitted …\n{}",
        &text[..head_end],
        total - max_chars,
        &text[tail_start..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use tempfile::tempdir;

    #[cfg(unix)]
    async fn run(command: &str, timeout: Duration) -> ShellResult {
        let dir = tempdir().unwrap();
        run_shell_command(dir.path(), command, timeout, &SecretRedactor::new()).await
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

    #[test]
    fn long_output_keeps_its_start_and_end() {
        let text = format!("start{}end", "ä".repeat(MAX_OUTPUT_CHARS));
        let truncated = truncate_middle(&text, MAX_OUTPUT_CHARS);

        assert!(truncated.starts_with("startä"));
        assert!(truncated.ends_with("äend"));
        assert!(truncated.contains("… 8 characters omitted …"));
        assert_eq!(truncate_middle("short", MAX_OUTPUT_CHARS), "short");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reports_exit_code_and_labels_stderr() {
        let result = run("echo out; echo err >&2; exit 3", Duration::from_secs(10)).await;

        assert_eq!(result.exit_code, Some(3));
        assert!(!result.succeeded());
        assert_eq!(result.output, "out\n[stderr]\nerr\n");
    }

    #[test]
    fn a_stream_without_end_is_kept_by_its_two_ends() {
        let mut kept = Captured::default();
        kept.push(b"start ");
        for _ in 0..CAPTURED_END_BYTES {
            kept.push(b"filler ");
        }
        kept.push(b" end");

        assert!(kept.head.len() + kept.tail.len() <= 2 * CAPTURED_END_BYTES);
        let text = kept.into_text();
        assert!(text.starts_with("start filler") && text.ends_with("filler  end"));
        assert!(text.contains(" bytes omitted …"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_beyond_the_limit_does_not_stall_the_command() {
        let result = run(
            "head -c 3000000 /dev/zero | tr '\\0' x; echo done",
            Duration::from_secs(30),
        )
        .await;

        assert_eq!(result.exit_code, Some(0));
        assert!(result.output.ends_with("xdone\n"));
        assert!(result.output.chars().count() < MAX_OUTPUT_CHARS + 100);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_exceeding_the_timeout_is_stopped() {
        let result = run("sleep 30", Duration::from_millis(100)).await;

        assert!(result.timed_out);
        assert_eq!(result.exit_code, None);
    }

    /// A command whose background process writes to `beat` until it is killed.
    #[cfg(unix)]
    const HEARTBEAT: &str = "(while :; do echo x >> beat; sleep 0.02; done) & wait";

    #[cfg(unix)]
    async fn assert_silent(dir: &Path) {
        let beats = || std::fs::metadata(dir.join("beat")).unwrap().len();
        // A write that was under way when the signal arrived may still land.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let last = beats();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(beats(), last, "the background process is still running");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_also_stops_what_the_command_started() {
        let dir = tempdir().unwrap();
        let limit = Duration::from_millis(500);
        let redactor = SecretRedactor::new();

        let result = run_shell_command(dir.path(), HEARTBEAT, limit, &redactor).await;

        assert!(result.timed_out);
        assert_silent(dir.path()).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_interrupted_command_also_takes_its_children_with_it() {
        let dir = tempdir().unwrap();
        let (limit, redactor) = (Duration::from_secs(60), SecretRedactor::new());
        let command = run_shell_command(dir.path(), HEARTBEAT, limit, &redactor);

        let interrupted = tokio::time::timeout(Duration::from_millis(500), command).await;

        assert!(interrupted.is_err());
        assert_silent(dir.path()).await;
    }
}
