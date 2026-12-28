//! A local MCP server: a child process that speaks over its standard input and output.

use crate::lines::LineBuffer;
use crate::protocol::{response_to, JsonRpcError, JsonRpcRequest};
use crate::transport::{Headers, McpError, McpTransport, RESPONSE_TIMEOUT};
use async_trait::async_trait;
use codevello_core::SecretRedactor;
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as SyncMutex, PoisonError};
use std::time::Duration;
use std::{env, fs};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

const READ_CHUNK_BYTES: usize = 4 * 1024;
/// How much of a server's error output is kept: its end, where the reason stands.
const MAX_LAST_WORDS_BYTES: usize = 2 * 1024;
/// A server that has just ended may still have error output on its way.
const LAST_WORDS_GRACE: Duration = Duration::from_millis(150);
/// Stands for the workspace path in the arguments and variables of a local server.
const WORKSPACE_PLACEHOLDER: &str = "${workspace}";

/// The only variables a server process inherits: enough to find programs, a
/// home and a temp directory, and to get through a corporate proxy. Everything
/// else, API keys exported in the user's shell in particular, stays behind.
#[rustfmt::skip]
const INHERITED_ENV: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LC_ALL", "TERM", "TMPDIR",
    "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR",
    // Windows
    "USERPROFILE", "USERNAME", "HOMEDRIVE", "HOMEPATH", "APPDATA", "LOCALAPPDATA",
    "PROGRAMDATA", "PROGRAMFILES", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC",
    "PATHEXT", "TEMP", "TMP",
    // Proxies and private certificate authorities
    "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy",
    "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS",
];

/// The directories a local server gets to know.
#[derive(Debug, Clone)]
pub struct StdioDirs {
    /// Where the process starts. It must be out of the repository's reach:
    /// launchers such as `npx` and `python -m` prefer code they find in their
    /// working directory, so a cloned repository could replace the server.
    pub start: PathBuf,
    /// Handed to a server only where its configuration says `${workspace}`.
    pub workspace: PathBuf,
}

impl StdioDirs {
    /// Creates the start directory if needed. A relative one is refused, as it
    /// would lie inside whatever repository the client was started in.
    fn prepared_start(&self) -> Result<&Path, McpError> {
        if !self.start.is_absolute() {
            let dir = self.start.display();
            return Err(McpError::Transport(format!(
                "local servers need an absolute configuration directory, not '{dir}'"
            )));
        }
        fs::create_dir_all(&self.start)?;
        Ok(&self.start)
    }

    fn expand(&self, value: &str) -> String {
        value.replace(WORKSPACE_PLACEHOLDER, &self.workspace.to_string_lossy())
    }
}

/// The end of what a server process wrote to its standard error.
#[derive(Clone, Default)]
struct ErrorOutput(Arc<SyncMutex<Vec<u8>>>);

impl ErrorOutput {
    /// Starts anew with the output of a new process. Reading it also keeps a server that
    /// writes a lot there from blocking.
    fn follow(&self, mut stderr: ChildStderr) {
        self.lock().clear();
        let kept = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            let mut chunk = [0; READ_CHUNK_BYTES];
            while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
                // The client is gone, and the process with it.
                let Some(kept) = kept.upgrade() else { return };
                let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                kept.extend_from_slice(&chunk[..read]);
                let excess = kept.len().saturating_sub(MAX_LAST_WORDS_BYTES);
                kept.drain(..excess);
            }
        });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<u8>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How to start the server process, and to start it again.
struct Launch {
    name: String,
    program: PathBuf,
    args: Vec<String>,
    env: Vec<(OsString, OsString)>,
    dir: PathBuf,
    errors: ErrorOutput,
}

impl Launch {
    fn start(&self) -> Result<StdioPipes, McpError> {
        let mut child = Command::new(&self.program)
            .args(&self.args)
            .current_dir(&self.dir)
            .env_clear()
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| McpError::Start {
                program: self.name.clone(),
                error,
            })?;
        if let Some(stderr) = child.stderr.take() {
            self.errors.follow(stderr);
        }
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(McpError::Transport("cannot open the server's stdio".into()));
        };
        Ok(StdioPipes {
            stdin,
            stdout,
            received: LineBuffer::default(),
            in_step: true,
            closed: false,
            _child: child,
        })
    }
}

struct StdioPipes {
    stdin: ChildStdin,
    stdout: ChildStdout,
    received: LineBuffer,
    /// False once a message was cut off part-way in either direction. What
    /// follows on the pipe would be read as the rest of that message.
    in_step: bool,
    /// Set when the server was found to be gone.
    closed: bool,
    /// Held so that dropping the client terminates the server process.
    _child: Child,
}

impl StdioPipes {
    async fn send(&mut self, message: &JsonRpcRequest<'_>) -> Result<(), McpError> {
        if !self.in_step {
            return Err(McpError::Transport(
                "the connection broke off in the middle of a message; restart to reconnect".into(),
            ));
        }
        let mut line =
            serde_json::to_vec(message).map_err(|err| McpError::invalid("request", &err))?;
        line.push(b'\n');
        // Restored only after a complete write: this future may be dropped half-way.
        self.in_step = false;
        let written = async {
            self.stdin.write_all(&line).await?;
            self.stdin.flush().await
        };
        if let Err(err) = written.await {
            self.closed = err.kind() == ErrorKind::BrokenPipe;
            return Err(if self.closed {
                McpError::Closed
            } else {
                err.into()
            });
        }
        self.in_step = true;
        Ok(())
    }

    async fn response(&mut self, id: u64) -> Result<Result<Value, JsonRpcError>, McpError> {
        loop {
            while let Some(line) = self.next_line()? {
                if let Some(outcome) = response_to(&line, id) {
                    return Ok(outcome);
                }
            }
            let mut chunk = [0; READ_CHUNK_BYTES];
            let read = self.stdout.read(&mut chunk).await?;
            if read == 0 {
                self.closed = true;
                return Err(McpError::Closed);
            }
            self.received.extend(&chunk[..read]);
        }
    }

    fn next_line(&mut self) -> Result<Option<Vec<u8>>, McpError> {
        let line = self.received.next_line();
        self.in_step &= line.is_ok();
        line
    }
}

/// A local MCP server speaking newline-delimited JSON-RPC over its stdio.
pub(crate) struct StdioMcpClient {
    launch: Launch,
    pipes: Mutex<StdioPipes>,
    next_id: AtomicU64,
    timeout: Duration,
    redactor: SecretRedactor,
}

impl StdioMcpClient {
    pub fn spawn(
        command: &str,
        args: &[String],
        extra_env: &BTreeMap<String, String>,
        dirs: &StdioDirs,
        redactor: SecretRedactor,
    ) -> Result<Self, McpError> {
        let inherited = INHERITED_ENV
            .iter()
            .filter_map(|name| Some((OsString::from(name), env::var_os(name)?)));
        let configured = extra_env
            .iter()
            .map(|(name, value)| (name.into(), dirs.expand(value).into()));
        let launch = Launch {
            name: command.to_owned(),
            program: resolve_program(command),
            args: args.iter().map(|arg| dirs.expand(arg)).collect(),
            env: inherited.chain(configured).collect(),
            dir: dirs.prepared_start()?.to_owned(),
            errors: ErrorOutput::default(),
        };
        Ok(Self {
            pipes: Mutex::new(launch.start()?),
            launch,
            next_id: AtomicU64::new(1),
            timeout: RESPONSE_TIMEOUT,
            redactor,
        })
    }

    /// One deadline for all of `exchange`, however often the server shows signs of life.
    async fn in_time<T>(
        &self,
        exchange: impl Future<Output = Result<T, McpError>> + Send,
    ) -> Result<T, McpError> {
        tokio::time::timeout(self.timeout, exchange)
            .await
            .map_err(|_| McpError::Timeout)?
    }
}

#[async_trait]
impl McpTransport for StdioMcpClient {
    async fn request(
        &self,
        method: &str,
        params: Value,
        _headers: &Headers,
    ) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        // Held for the whole exchange: one request at a time keeps the pipe in step.
        let mut pipes = self.pipes.lock().await;
        let exchange = async {
            pipes
                .send(&JsonRpcRequest::request(id, method, params))
                .await?;
            pipes.response(id).await
        };
        let outcome = self.in_time(exchange).await?;
        outcome.map_err(|error| McpError::rpc(error, &self.redactor))
    }

    async fn notify(&self, method: &str, _headers: &Headers) -> Result<(), McpError> {
        let mut pipes = self.pipes.lock().await;
        self.in_time(pipes.send(&JsonRpcRequest::notification(method)))
            .await
    }

    /// Some servers exit when their first message is not the handshake they know.
    async fn reset(&self) -> Result<(), McpError> {
        let mut pipes = self.pipes.lock().await;
        if pipes.closed {
            *pipes = self.launch.start()?;
        }
        Ok(())
    }

    async fn last_words(&self) -> Option<String> {
        tokio::time::sleep(LAST_WORDS_GRACE).await;
        let written = String::from_utf8_lossy(&self.launch.errors.lock()).into_owned();
        // The first line may have lost its beginning, and half a secret is not recognised.
        let whole = match written.split_once('\n') {
            Some((_, rest)) if written.len() >= MAX_LAST_WORDS_BYTES => rest,
            _ => &written,
        };
        let words = self.redactor.redact(whole.trim());
        (!words.is_empty()).then_some(words)
    }
}

/// `CreateProcess` only tries `.exe`, so on Windows a bare `npx` would not find
/// `npx.cmd`. Elsewhere the command is used as given.
fn resolve_program(command: &str) -> PathBuf {
    let bare = Path::new(command);
    if !cfg!(windows) || bare.extension().is_some() || bare.components().count() != 1 {
        return bare.into();
    }
    let search_path = env::var_os("PATH").unwrap_or_default();
    windows_launcher(command, env::split_paths(&search_path)).unwrap_or_else(|| bare.into())
}

fn windows_launcher(command: &str, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    // A relative entry would find a launcher in the repository the client was started in.
    dirs.filter(|dir| dir.is_absolute())
        .flat_map(|dir| ["exe", "cmd", "bat"].map(|ext| dir.join(format!("{command}.{ext}"))))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests;
