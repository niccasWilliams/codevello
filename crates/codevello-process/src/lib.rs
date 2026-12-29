//! A command together with every process it starts: those the agent runs, and local MCP servers.
//!
//! Dropping a [`ProcessTree`] kills all of it, which happens when the command runs into its
//! timeout and when the user interrupts it. One that was [released](ProcessTree::release)
//! leaves what still runs alone. A [guarded](ProcessTree::spawn_guarded) one is ended even when
//! this program dies without getting to it.

#[cfg(unix)]
pub use unix::ProcessTree;
#[cfg(windows)]
pub use windows::ProcessTree;

/// A process group of its own. A process that moved to another session escapes it.
#[cfg(unix)]
mod unix {
    use rustix::process::{kill_process_group, Pid, Signal};
    use std::io::Result;
    use std::process::{ExitStatus, Stdio};
    use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

    /// Reads from a pipe nobody ever writes to. That it closes means this program is gone.
    const GUARD: &str = "read -r _ || kill -KILL \"-$1\"";

    pub struct ProcessTree {
        child: Child,
        group: Option<Pid>,
        /// Killed with the tree, and so before it could take anything for a crash.
        guard: Option<Child>,
    }

    impl ProcessTree {
        pub fn spawn(mut command: Command) -> Result<Self> {
            let child = command.process_group(0).kill_on_drop(true).spawn()?;
            let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
            Ok(Self {
                child,
                group: pid.and_then(Pid::from_raw),
                guard: None,
            })
        }

        /// [`Self::spawn`] with a second process that ends the group should this one be killed.
        pub fn spawn_guarded(command: Command) -> Result<Self> {
            let mut tree = Self::spawn(command)?;
            tree.guard = tree.group.and_then(|group| {
                let mut guard = Command::new("/bin/sh");
                guard
                    .args(["-c", GUARD, "guard", &group.as_raw_pid().to_string()])
                    .env_clear()
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                // A group of its own: whatever hits the program's own group must spare it.
                let guard = guard.process_group(0).kill_on_drop(true).spawn();
                guard.ok()
            });
            Ok(tree)
        }

        #[cfg(test)]
        pub fn guard(&mut self) -> &mut Child {
            self.guard.as_mut().expect("it was spawned with a guard")
        }

        pub fn take_input(&mut self) -> Option<ChildStdin> {
            self.child.stdin.take()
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
            // Before its pipe closes, which it would take for a crash.
            drop(self.guard.take());
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::ProcessTree;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;
    use std::time::Duration;
    use tokio::process::Command;

    /// Whoever holds the other end of the guard's pipe is gone, which is all a killed program
    /// can still say.
    #[tokio::test]
    async fn a_guarded_command_is_ended_when_the_program_dies() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 60"]).stdin(Stdio::null());
        let mut tree = ProcessTree::spawn_guarded(command).unwrap();
        drop(tree.guard().stdin.take());

        let ended = tokio::time::timeout(Duration::from_secs(30), tree.wait()).await;
        assert_eq!(ended.unwrap().unwrap().signal(), Some(9));
    }
}

/// A job object: every process started inside belongs to it. The command is assigned before
/// its first instruction runs, so nothing it starts can be missed.
#[cfg(windows)]
mod windows {
    use process_wrap::tokio::{ChildWrapper, CommandWrap, JobObject, KillOnDrop};
    use std::io::Result;
    use std::process::ExitStatus;
    use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};

    pub struct ProcessTree {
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

        /// [`Self::spawn`] in a job the system ends together with this program, however it dies.
        pub fn spawn_guarded(command: Command) -> Result<Self> {
            let mut command = CommandWrap::from(command);
            let child = command.wrap(KillOnDrop).wrap(JobObject).spawn()?;
            Ok(Self {
                child,
                released: false,
            })
        }

        pub fn take_input(&mut self) -> Option<ChildStdin> {
            self.child.stdin().take()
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
