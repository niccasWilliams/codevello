//! One run of the `git` program with everything it starts, under a time limit.

use crate::error::GitError;
use std::io;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// More than this is no answer anybody can use. Reading stops and the run counts as failed.
const MAX_OUTPUT: u64 = 48 * 1024 * 1024;
/// Of what a program complains about, the end says why.
const MAX_COMPLAINT: usize = 64 * 1024;
/// How long output is still read after the program itself has ended: something a hook left
/// running in the background can hold the pipe open for ever.
const LEFTOVER: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub(crate) struct Finished {
    /// `None` if a signal ended it.
    pub code: Option<i32>,
    pub out: Vec<u8>,
    pub err: String,
}

impl Finished {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }
}

/// Runs `command` to its end. When the time is up, or the caller loses interest and drops this,
/// Git and what it started are asked to stop, and made to after a moment.
pub(crate) async fn run(
    mut command: Command,
    input: Option<Vec<u8>>,
    limit: Duration,
) -> Result<Finished, GitError> {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree = tree::Tree::spawn(command).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => GitError::NotInstalled,
        _ => GitError::Failed(format!("Git could not be started: {error}")),
    })?;
    let (stdin, out, err) = tree.pipes();
    let feed = tokio::spawn(async move {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            // Git may have seen enough before the end.
            let _ = stdin.write_all(&input).await;
        }
    });
    let mut out = tokio::spawn(read(out, MAX_OUTPUT));
    let mut err = tokio::spawn(read(err, MAX_OUTPUT));
    let failed = |error: io::Error| GitError::Failed(format!("Git could not be run: {error}"));

    let work = async {
        // Read first: a program whose output nobody takes never ends.
        let (mut said, mut complained) = (None, None);
        let status = loop {
            tokio::select! {
                status = tree.wait() => break status.map_err(failed)?,
                read = &mut out, if said.is_none() => said = Some(read),
                read = &mut err, if complained.is_none() => complained = Some(read),
            }
        };
        let rest = async {
            if said.is_none() {
                said = Some((&mut out).await);
            }
            if complained.is_none() {
                complained = Some((&mut err).await);
            }
        };
        let _ = tokio::time::timeout(LEFTOVER, rest).await;
        Ok::<_, GitError>((status, said, complained))
    };
    let finished = tokio::time::timeout(limit, work).await;
    feed.abort();
    out.abort();
    err.abort();
    let (status, said, complained) = finished.map_err(|_| GitError::TooSlow(limit.as_secs()))??;
    tree.release();
    let bytes = |read: Option<Result<io::Result<Vec<u8>>, _>>| match read {
        Some(Ok(Ok(bytes))) => Ok(bytes),
        _ => Err(GitError::Failed(
            "The answer of Git was cut off or is too large.".into(),
        )),
    };
    let out = bytes(said)?;
    let complaint = bytes(complained).unwrap_or_default();
    let start = complaint.len().saturating_sub(MAX_COMPLAINT);
    Ok(Finished {
        code: status.code(),
        out,
        err: String::from_utf8_lossy(&complaint[start..]).into_owned(),
    })
}

async fn read(pipe: Option<impl AsyncRead + Unpin>, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(pipe) = pipe {
        pipe.take(most + 1).read_to_end(&mut bytes).await?;
    }
    if bytes.len() as u64 > most {
        return Err(io::Error::other("too much output"));
    }
    Ok(bytes)
}

#[cfg(unix)]
mod tree {
    use rustix::process::{kill_process_group, Pid, Signal};
    use std::io::Result;
    use std::process::ExitStatus;
    use std::time::Duration;
    use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

    /// How long Git may take to remove its lock files after it was asked to stop.
    const GRACE: Duration = Duration::from_secs(3);

    /// A process group of its own, so that a hook or `ssh` ends together with Git.
    pub(super) struct Tree {
        child: Option<Child>,
        group: Option<Pid>,
    }

    impl Tree {
        pub fn spawn(mut command: Command) -> Result<Self> {
            let child = command.process_group(0).spawn()?;
            let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
            Ok(Self {
                child: Some(child),
                group: pid.and_then(Pid::from_raw),
            })
        }

        pub fn pipes(&mut self) -> (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>) {
            self.child.as_mut().map_or((None, None, None), |child| {
                (child.stdin.take(), child.stdout.take(), child.stderr.take())
            })
        }

        pub async fn wait(&mut self) -> Result<ExitStatus> {
            match self.child.as_mut() {
                Some(child) => child.wait().await,
                None => Err(std::io::Error::other("already ended")),
            }
        }

        /// Leaves alone what still runs, such as Git tidying up in the background.
        pub fn release(mut self) {
            self.group = None;
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let (Some(group), Some(mut child)) = (self.group, self.child.take()) else {
                return;
            };
            // Git removes its lock files when it is asked to stop, and cannot when it is killed.
            let _ = kill_process_group(group, Signal::TERM);
            let end = move || {
                let _ = kill_process_group(group, Signal::KILL);
            };
            match tokio::runtime::Handle::try_current() {
                Ok(runtime) => drop(runtime.spawn(async move {
                    let _ = tokio::time::timeout(GRACE, child.wait()).await;
                    end();
                })),
                Err(_) => end(),
            }
        }
    }
}

#[cfg(windows)]
mod tree {
    use process_wrap::tokio::{ChildWrapper, CommandWrap, CreationFlags, JobObject};
    use std::io::Result;
    use std::process::ExitStatus;
    use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};

    /// Keeps a console window from flashing up.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// A job object: every process started inside belongs to it. Windows has no gentle way to
    /// end a program without a window, so a lock file may stay behind.
    pub(super) struct Tree {
        child: Box<dyn ChildWrapper>,
        released: bool,
    }

    impl Tree {
        pub fn spawn(command: Command) -> Result<Self> {
            let child = CommandWrap::from(command)
                // Set on the command itself it would be lost: the job sets flags of its own.
                .wrap(CreationFlags(CREATE_NO_WINDOW))
                .wrap(JobObject)
                .spawn()?;
            Ok(Self {
                child,
                released: false,
            })
        }

        pub fn pipes(&mut self) -> (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>) {
            (
                self.child.stdin().take(),
                self.child.stdout().take(),
                self.child.stderr().take(),
            )
        }

        pub async fn wait(&mut self) -> Result<ExitStatus> {
            self.child.inner_mut().wait().await
        }

        pub fn release(mut self) {
            self.released = true;
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if !self.released {
                let _ = self.child.start_kill();
            }
        }
    }
}
