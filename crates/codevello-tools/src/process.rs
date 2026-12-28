//! A command together with every process it starts.
//!
//! Dropping a [`ProcessTree`] kills all of it, which happens when the command runs into its
//! timeout and when the user interrupts it. One that was [released](ProcessTree::release)
//! leaves what still runs alone.

#[cfg(unix)]
pub(crate) use unix::ProcessTree;
#[cfg(windows)]
pub(crate) use windows::ProcessTree;

/// A process group of its own. A process that moved to another session escapes it.
#[cfg(unix)]
mod unix {
    use rustix::process::{kill_process_group, Pid, Signal};
    use std::io::Result;
    use std::process::ExitStatus;
    use tokio::process::{Child, ChildStderr, ChildStdout, Command};

    pub(crate) struct ProcessTree {
        child: Child,
        group: Option<Pid>,
    }

    impl ProcessTree {
        pub fn spawn(mut command: Command) -> Result<Self> {
            let child = command.process_group(0).kill_on_drop(true).spawn()?;
            let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
            Ok(Self {
                child,
                group: pid.and_then(Pid::from_raw),
            })
        }

        pub fn take_output(&mut self) -> (Option<ChildStdout>, Option<ChildStderr>) {
            (self.child.stdout.take(), self.child.stderr.take())
        }

        /// Waits for the command itself, not for what it started.
        pub async fn wait(&mut self) -> Result<ExitStatus> {
            self.child.wait().await
        }

        pub fn release(mut self) {
            self.group = None;
        }
    }

    impl Drop for ProcessTree {
        fn drop(&mut self) {
            if let Some(group) = self.group {
                // Fails only when nothing is left to kill.
                let _ = kill_process_group(group, Signal::KILL);
            }
        }
    }
}

/// A job object: every process started inside belongs to it. The command is assigned before
/// its first instruction runs, so nothing it starts can be missed.
#[cfg(windows)]
mod windows {
    use process_wrap::tokio::{ChildWrapper, CommandWrap, JobObject};
    use std::io::Result;
    use std::process::ExitStatus;
    use tokio::process::{ChildStderr, ChildStdout, Command};

    pub(crate) struct ProcessTree {
        child: Box<dyn ChildWrapper>,
        released: bool,
    }

    impl ProcessTree {
        pub fn spawn(command: Command) -> Result<Self> {
            // The library's `KillOnDrop` is left out: it would also end what a command that
            // finished by itself left running.
            let child = CommandWrap::from(command).wrap(JobObject).spawn()?;
            Ok(Self {
                child,
                released: false,
            })
        }

        pub fn take_output(&mut self) -> (Option<ChildStdout>, Option<ChildStderr>) {
            (self.child.stdout().take(), self.child.stderr().take())
        }

        /// Waits for the command itself: the job's own `wait` would wait for what it started.
        pub async fn wait(&mut self) -> Result<ExitStatus> {
            self.child.inner_mut().wait().await
        }

        pub fn release(mut self) {
            self.released = true;
        }
    }

    impl Drop for ProcessTree {
        fn drop(&mut self) {
            if !self.released {
                // Ends the whole job. Fails only when nothing is left to kill.
                let _ = self.child.start_kill();
            }
        }
    }
}
