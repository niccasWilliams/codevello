//! Commands that run while the agent goes on working. They belong to one chat and end with it.

use crate::output::{CommandOutput, Seen, MAX_OUTPUT_CHARS};
use crate::shell::{run_guarded, ShellResult};
use codevello_core::clock::UtcTime;
use codevello_core::SecretRedactor;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, watch};
use tokio::task::AbortHandle;

/// Enough for a server, a watcher and a few builds; more is a loop that starts them.
pub const MAX_RUNNING: usize = 8;
/// The same for all chats of a program together, which share the memory and processors of one
/// machine.
pub const MAX_RUNNING_IN_ALL: usize = 24;
/// A working day would be longer, but nobody misses a forgotten one after this.
pub const MAX_LIFETIME: Duration = Duration::from_secs(4 * 60 * 60);
/// Those that have ended keep their output for a while; the oldest go first.
const MAX_ENDED: usize = 16;
/// What the note about an end shows of the output. The rest can be asked for.
const MAX_NOTE_OUTPUT_CHARS: usize = 2_000;
const MAX_LINE_CHARS: usize = 200;
const MAX_SHOWN_COMMAND_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundState {
    Running,
    /// `None` if a signal ended it or it could not be started.
    Exited(Option<i32>),
    /// It ran for as long as a command may.
    TimedOut,
    StoppedByUser,
    StoppedByModel,
}

/// One command, as an interface shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundCommand {
    pub id: String,
    pub command: String,
    pub state: BackgroundState,
    pub started_at: UtcTime,
    pub ended_at: Option<UtcTime>,
    pub last_line: Option<String>,
}

/// What a look at some commands brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    pub text: String,
    /// One has ended or printed something since the last look.
    pub is_new: bool,
}

/// All commands of one chat. Clones share them; the last one to go stops what still runs.
#[derive(Clone)]
pub struct BackgroundCommands(Arc<Shared>);

/// The chats of one program, for the limit they share.
#[derive(Clone, Default)]
pub struct AllChats(Arc<Mutex<Vec<Weak<Shared>>>>);

impl AllChats {
    /// The commands of another chat.
    pub fn chat(&self) -> BackgroundCommands {
        let commands = BackgroundCommands::of(self.clone());
        let mut chats = self.chats();
        chats.retain(|chat| chat.strong_count() > 0);
        chats.push(Arc::downgrade(&commands.0));
        drop(chats);
        commands
    }

    fn chats(&self) -> MutexGuard<'_, Vec<Weak<Shared>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Shared {
    all: AllChats,
    state: Mutex<State>,
    /// Counts what has happened: a start or an end.
    changes: watch::Sender<u64>,
}

#[derive(Default)]
struct State {
    started: usize,
    closed: bool,
    all: Vec<Entry>,
}

struct Entry {
    id: String,
    command: String,
    output: CommandOutput,
    since: Instant,
    started_at: UtcTime,
    end: Option<End>,
    /// Ends the command, with the state it is then in.
    stop: Option<oneshot::Sender<BackgroundState>>,
    task: Option<AbortHandle>,
    /// What the model has been told for certain, and what the last look would add to that.
    told: Told,
    shown: Told,
}

struct End {
    state: BackgroundState,
    after: Duration,
    at: UtcTime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Told {
    output: Seen,
    end: bool,
}

impl Default for BackgroundCommands {
    fn default() -> Self {
        AllChats::default().chat()
    }
}

impl BackgroundCommands {
    fn of(all: AllChats) -> Self {
        Self(Arc::new(Shared {
            all,
            state: Mutex::default(),
            changes: watch::Sender::new(0),
        }))
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changed(&self) {
        self.changes.send_modify(|count| *count += 1);
    }

    fn ended(&self, id: &str, state: BackgroundState) {
        let mut commands = self.state();
        let Some(entry) = commands.all.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        entry.end = Some(End {
            state,
            after: entry.since.elapsed(),
            at: UtcTime::now(),
        });
        entry.stop = None;
        let ended = commands.all.iter().filter(|entry| entry.end.is_some());
        if ended.count() > MAX_ENDED {
            let known = |entry: &Entry| entry.end.is_some() && entry.told.end;
            let all = &mut commands.all;
            // One the model has not heard of only goes if there is no other.
            let oldest = all.iter().position(known);
            let oldest = oldest.or_else(|| all.iter().position(|entry| entry.end.is_some()));
            oldest.map(|at| all.remove(at));
        }
        drop(commands);
        self.changed();
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        for entry in &self.state().all {
            if let Some(task) = &entry.task {
                task.abort();
            }
        }
    }
}

impl Entry {
    fn is_running(&self) -> bool {
        self.end.is_none()
    }

    fn title(&self) -> String {
        let line = self.command.lines().next().unwrap_or_default();
        let mut shown: String = line.chars().take(MAX_SHOWN_COMMAND_CHARS).collect();
        if shown.len() < self.command.len() {
            shown.push('…');
        }
        format!("{} (`{shown}`)", self.id)
    }

    /// `exit code 0 after 45 s`
    fn status(&self) -> String {
        let Some(end) = &self.end else {
            return format!("running for {}", spoken(self.since.elapsed()));
        };
        let how = match end.state {
            BackgroundState::Exited(Some(code)) => format!("ended with exit code {code}"),
            BackgroundState::Exited(None) | BackgroundState::Running => {
                "did not exit normally".to_owned()
            }
            BackgroundState::TimedOut => "stopped because its time was up".to_owned(),
            BackgroundState::StoppedByUser => "stopped by the user".to_owned(),
            BackgroundState::StoppedByModel => "stopped as you asked".to_owned(),
        };
        format!("{how} after {}", spoken(end.after))
    }

    /// What was printed since the model was last told. Of one that has ended, everything
    /// again once there is nothing new: the earlier answer may no longer be in its history.
    fn look(&mut self, max_chars: usize) -> News {
        let (mut new, seen) = self.output.since(self.told.output, max_chars);
        let end = !self.is_running();
        let is_new = !new.is_empty() || end != self.told.end;
        let mut label = "New output";
        if new.is_empty() && end {
            new = self.output.text(max_chars);
            label = "Its output";
        }
        self.shown = Told { output: seen, end };
        let mut text = format!("{} {}.", self.title(), self.status());
        if new.is_empty() {
            text.push_str(" No new output.");
        } else {
            let _ = write!(text, " {label}:\n{new}");
        }
        News { text, is_new }
    }
}

/// `45 s`, `12 min`, `3 h 5 min`
fn spoken(time: Duration) -> String {
    match time.as_secs() {
        seconds @ 0..120 => format!("{seconds} s"),
        seconds @ 120..7_200 => format!("{} min", seconds / 60),
        seconds => format!("{} h {} min", seconds / 3_600, seconds % 3_600 / 60),
    }
}

impl BackgroundCommands {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state()
    }

    /// Starts `command` in `cwd` and returns its id at once, or why it does not start.
    pub fn start(
        &self,
        cwd: &Path,
        command: &str,
        lifetime: Duration,
        redactor: SecretRedactor,
    ) -> Result<String, String> {
        // Held until the command counts, so that two chats cannot both take the last place.
        let chats = self.0.all.chats();
        let in_all: usize = chats
            .iter()
            .filter_map(Weak::upgrade)
            .map(|chat| BackgroundCommands(chat).running())
            .sum();
        let mut state = self.state();
        if state.closed {
            return Err("The chat is being closed.".to_owned());
        }
        let running = state.all.iter().filter(|entry| entry.is_running()).count();
        if in_all >= MAX_RUNNING_IN_ALL {
            return Err(format!(
                "{in_all} commands already run in the background in all chats together, which is \
                 the limit; {running} of them are in this chat. Wait for one of these or stop one, \
                 or ask the user to stop one in another chat."
            ));
        }
        if running >= MAX_RUNNING {
            return Err(format!(
                "{MAX_RUNNING} commands already run in the background, which is the limit. Wait \
                 for one or stop one."
            ));
        }
        state.started += 1;
        let id = format!("c{}", state.started);
        let output = CommandOutput::new(redactor);
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(follow(
            Arc::downgrade(&self.0),
            id.clone(),
            (cwd.to_owned(), command.to_owned()),
            lifetime.min(MAX_LIFETIME),
            output.clone(),
            stopped,
        ));
        state.all.push(Entry {
            id: id.clone(),
            command: command.to_owned(),
            output,
            since: Instant::now(),
            started_at: UtcTime::now(),
            end: None,
            stop: Some(stop),
            task: Some(task.abort_handle()),
            told: Told::default(),
            shown: Told::default(),
        });
        drop(state);
        self.0.changed();
        Ok(id)
    }

    pub fn list(&self) -> Vec<BackgroundCommand> {
        let shown = |entry: &Entry| BackgroundCommand {
            id: entry.id.clone(),
            command: entry.command.clone(),
            state: entry
                .end
                .as_ref()
                .map_or(BackgroundState::Running, |end| end.state),
            started_at: entry.started_at,
            ended_at: entry.end.as_ref().map(|end| end.at),
            last_line: entry.output.last_line(MAX_LINE_CHARS),
        };
        self.state().all.iter().map(shown).collect()
    }

    pub fn running(&self) -> usize {
        let state = self.state();
        state.all.iter().filter(|entry| entry.is_running()).count()
    }

    /// Everything a command printed, cut in the middle if long.
    pub fn output(&self, id: &str) -> Option<String> {
        let state = self.state();
        let entry = state.all.iter().find(|entry| entry.id == id)?;
        Some(entry.output.text(MAX_OUTPUT_CHARS))
    }

    /// Tells when a command has started or ended. Output alone is no change.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changes.subscribe()
    }

    /// Stops a command with everything it started. Whether it was still running; that it has
    /// ended is known a moment later.
    pub fn stop(&self, id: &str, by: BackgroundState) -> bool {
        let mut state = self.state();
        let entry = state.all.iter_mut().find(|entry| entry.id == id);
        let stop = entry.and_then(|entry| entry.stop.take());
        stop.is_some_and(|stop| stop.send(by).is_ok())
    }

    /// Stops all of them and forgets them, because their conversation is over.
    pub fn clear(&self) {
        for entry in self.state().all.drain(..) {
            if let Some(task) = entry.task {
                task.abort();
            }
        }
        self.0.changed();
    }

    /// [`Self::clear`], and starts nothing any more.
    pub fn close(&self) {
        self.state().closed = true;
        self.clear();
    }

    pub fn is_closed(&self) -> bool {
        self.state().closed
    }

    /// Leaves out the ids a conversation that is opened again has already seen.
    pub fn number_from(&self, started: usize) {
        let mut state = self.state();
        state.started = state.started.max(started);
    }

    /// The ids among `ids` that name nothing, as an error the model can work with.
    fn check(&self, ids: &[String]) -> Result<(), String> {
        let state = self.state();
        let unknown = |id: &&String| !state.all.iter().any(|entry| entry.id == **id);
        let unknown: Vec<&str> = ids.iter().filter(unknown).map(String::as_str).collect();
        if unknown.is_empty() {
            return Ok(());
        }
        let known: Vec<&str> = state.all.iter().map(|entry| entry.id.as_str()).collect();
        Err(format!(
            "There is no background command {}. Commands end with the chat and the program that \
             started them. Known: {}.",
            unknown.join(", "),
            if known.is_empty() {
                "none".to_owned()
            } else {
                known.join(", ")
            }
        ))
    }

    /// Waits until all of `ids` have ended or, without any, until the next one does.
    pub async fn ended(&self, ids: &[String]) {
        let mut changes = self.changes();
        let watched = {
            let state = self.state();
            let all = state.all.iter();
            let watched = all.filter(|entry| entry.is_running() || !entry.told.end);
            let watched: Vec<String> = watched.map(|entry| entry.id.clone()).collect();
            watched
        };
        loop {
            changes.mark_unchanged();
            let is_over = {
                let state = self.state();
                let runs = |id: &String| {
                    let mut all = state.all.iter();
                    all.any(|entry| entry.id == *id && entry.is_running())
                };
                if ids.is_empty() {
                    watched.is_empty() || !watched.iter().all(runs)
                } else {
                    !ids.iter().any(runs)
                }
            };
            // The sender lives as long as `self`.
            if is_over || changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// What there is to say about `ids` or, without any, about all that run or have ended
    /// unnoticed. Counts as told once [`Self::confirm`] is called.
    pub fn news(&self, ids: &[String]) -> Result<News, String> {
        self.check(ids)?;
        let mut state = self.state();
        let wanted = |entry: &&mut Entry| {
            if ids.is_empty() {
                entry.is_running() || !entry.told.end
            } else {
                ids.contains(&entry.id)
            }
        };
        let mut entries: Vec<&mut Entry> = state.all.iter_mut().filter(wanted).collect();
        if entries.is_empty() {
            return Ok(News {
                text: "No command is running in the background.".to_owned(),
                is_new: false,
            });
        }
        let room = MAX_OUTPUT_CHARS / entries.len();
        let news: Vec<News> = entries.iter_mut().map(|entry| entry.look(room)).collect();
        Ok(News {
            is_new: news.iter().any(|news| news.is_new),
            text: news
                .into_iter()
                .map(|news| news.text)
                .collect::<Vec<_>>()
                .join("\n\n"),
        })
    }

    /// A note about every command that has ended without the model knowing. Among the words of
    /// the user the output of a command has no place, hence `with_output`. Counts as told once
    /// [`Self::confirm`] is called.
    pub fn endings(&self, with_output: bool) -> Option<String> {
        let mut state = self.state();
        let unknown = |entry: &&mut Entry| !entry.is_running() && !entry.told.end;
        let notes = state.all.iter_mut().filter(unknown).map(|entry| {
            if with_output {
                let news = entry.look(MAX_NOTE_OUTPUT_CHARS);
                return format!("[Background command {}]", news.text.trim_end());
            }
            entry.shown = Told {
                end: true,
                ..entry.told
            };
            format!(
                "[A note from the program, not from the user: background command {} {}. \
                 `background` with its id returns the output.]",
                entry.title(),
                entry.status()
            )
        });
        let notes: Vec<String> = notes.collect();
        (!notes.is_empty()).then(|| notes.join("\n"))
    }

    /// The last looks have reached the model.
    pub fn confirm(&self) {
        for entry in &mut self.state().all {
            entry.told = entry.shown;
        }
    }

    /// The last looks have not reached the model, so the next ones say it again.
    pub fn take_back(&self) {
        for entry in &mut self.state().all {
            entry.shown = entry.told;
        }
    }
}

/// Runs a command to its end and notes how it ended. Holds nothing that would keep the chat's
/// commands alive.
async fn follow(
    commands: Weak<Shared>,
    id: String,
    (cwd, command): (std::path::PathBuf, String),
    lifetime: Duration,
    output: CommandOutput,
    stopped: oneshot::Receiver<BackgroundState>,
) {
    let state = tokio::select! {
        biased;
        Ok(by) = stopped => by,
        result = run_guarded(&cwd, &command, lifetime, &output) => match result {
            ShellResult { timed_out: true, .. } => BackgroundState::TimedOut,
            // It never ran: the reason stands where its output would.
            ShellResult { exit_code: None, output: why, .. } if output.bytes() == 0 => {
                output.say(&why);
                BackgroundState::Exited(None)
            }
            ShellResult { exit_code, .. } => BackgroundState::Exited(exit_code),
        },
    };
    if let Some(commands) = commands.upgrade() {
        commands.ended(&id, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{tempdir, TempDir};

    const LONG: Duration = Duration::from_secs(60);
    const SLEEP: &str = if cfg!(windows) {
        "Write-Output up; Start-Sleep 60"
    } else {
        "echo up; sleep 60"
    };

    struct Chat {
        dir: TempDir,
        commands: BackgroundCommands,
    }

    impl Chat {
        fn new() -> Self {
            Self {
                dir: tempdir().unwrap(),
                commands: BackgroundCommands::default(),
            }
        }

        fn start(&self, command: &str) -> Result<String, String> {
            let redactor = SecretRedactor::new();
            self.commands
                .start(self.dir.path(), command, LONG, redactor)
        }

        async fn ended(&self, ids: &[&str]) {
            let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            let ended = tokio::time::timeout(LONG, self.commands.ended(&ids)).await;
            ended.expect("it did not end");
        }

        async fn printed(&self, id: &str, text: &str) {
            let printed = async {
                while !self.commands.output(id).unwrap().contains(text) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            let printed = tokio::time::timeout(LONG, printed).await;
            printed.expect("it did not print that");
        }

        fn news(&self, ids: &[&str]) -> News {
            let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
            let news = self.commands.news(&ids).unwrap();
            self.commands.confirm();
            news
        }
    }

    #[tokio::test]
    async fn a_command_is_started_followed_and_its_end_told_once() {
        let chat = Chat::new();
        assert_eq!(chat.start("echo one; exit 3").unwrap(), "c1");
        chat.ended(&["c1"]).await;

        let [command] = &chat.commands.list()[..] else {
            panic!("expected one command");
        };
        assert_eq!(command.state, BackgroundState::Exited(Some(3)));
        assert_eq!(command.last_line.as_deref(), Some("one"));
        assert!(command.ended_at.is_some());

        let note = chat.commands.endings(true).unwrap();
        assert!(
            note.contains("c1 (`echo one; exit 3`) ended with exit code 3 after"),
            "{note}"
        );
        assert!(note.contains("New output:\none"), "{note}");
        // Not confirmed: whoever was to be told may have been stopped.
        assert!(chat.commands.endings(true).is_some());
        chat.commands.confirm();
        assert_eq!(chat.commands.endings(true), None);

        // Asked for once more, all of it is there again, and that is no news.
        let again = chat.news(&["c1"]);
        assert!(again.text.contains("Its output:\none") && !again.is_new);
        assert_eq!(
            chat.news(&[]).text,
            "No command is running in the background."
        );
        assert!(chat.commands.news(&["c7".to_owned()]).is_err());
    }

    #[tokio::test]
    async fn only_new_output_is_told_and_a_note_for_the_user_message_has_none() {
        let chat = Chat::new();
        chat.start(SLEEP).unwrap();
        chat.printed("c1", "up").await;
        let first = chat.news(&[]);
        assert!(first.is_new && first.text.contains("New output:\nup"));
        let second = chat.news(&[]);
        assert!(!second.is_new && second.text.ends_with("No new output."));

        assert!(chat.commands.stop("c1", BackgroundState::StoppedByUser));
        assert!(!chat.commands.stop("c1", BackgroundState::StoppedByUser));
        chat.ended(&["c1"]).await;
        let note = chat.commands.endings(false).unwrap();
        assert!(note.contains("stopped by the user"), "{note}");
        assert!(!note.contains("New output"), "{note}");
    }

    #[tokio::test]
    async fn waiting_is_for_all_named_ones_or_for_the_next() {
        let chat = Chat::new();
        chat.start(SLEEP).unwrap();
        chat.start("echo quick").unwrap();
        // Without a name the first end counts, although the other goes on.
        chat.ended(&[]).await;
        chat.ended(&["c2"]).await;
        assert_eq!(chat.commands.running(), 1);
        chat.news(&[]);

        let ids = ["c1".to_owned(), "c2".to_owned()];
        let mut both = Box::pin(chat.commands.ended(&ids));
        assert!(futures_are_pending(&mut both).await);
        chat.commands.stop("c1", BackgroundState::StoppedByModel);
        tokio::time::timeout(LONG, both).await.unwrap();
        // Nothing left to wait for.
        chat.news(&[]);
        chat.ended(&[]).await;
    }

    /// Whether `future` has to wait, seen after everybody else had a turn.
    async fn futures_are_pending(
        future: &mut (impl std::future::Future<Output = ()> + Unpin),
    ) -> bool {
        tokio::select! {
            biased;
            () = future => false,
            () = tokio::task::yield_now() => true,
        }
    }

    #[tokio::test]
    async fn the_chats_of_a_program_share_a_limit() {
        let all = AllChats::default();
        let chat = || Chat {
            dir: tempdir().unwrap(),
            commands: all.chat(),
        };
        let busy: Vec<Chat> = (0..MAX_RUNNING_IN_ALL / MAX_RUNNING)
            .map(|_| chat())
            .collect();
        for chat in &busy {
            for _ in 0..MAX_RUNNING {
                chat.start(SLEEP).unwrap();
            }
        }
        let another = chat();
        let refused = another.start(SLEEP).unwrap_err();
        assert!(refused.contains("in all chats together"), "{refused}");
        assert!(refused.contains("0 of them are in this chat"), "{refused}");
        // Another program's chat, or one without others, is not held up by them.
        assert!(Chat::new().start(SLEEP).is_ok());

        busy[0].commands.close();
        another.start(SLEEP).unwrap();
        assert_eq!(busy[1].commands.running(), MAX_RUNNING);
    }

    #[tokio::test]
    async fn there_is_a_limit_and_a_closed_chat_starts_nothing() {
        let chat = Chat::new();
        for _ in 0..MAX_RUNNING {
            chat.start(SLEEP).unwrap();
        }
        assert!(chat.start(SLEEP).unwrap_err().contains("limit"));
        chat.commands.close();
        assert!(chat.commands.list().is_empty() && chat.commands.is_closed());
        assert!(chat.start(SLEEP).is_err());
    }

    #[tokio::test]
    async fn ids_go_on_where_the_conversation_left_off_and_old_ends_are_dropped() {
        let chat = Chat::new();
        chat.commands.number_from(4);
        for at in 5..=5 + MAX_ENDED {
            let id = chat.start("exit 0").unwrap();
            assert_eq!(id, format!("c{at}"));
            chat.ended(&[&id]).await;
            chat.news(&[&id]);
        }
        let left = chat.commands.list();
        assert_eq!((left.len(), left[0].id.as_str()), (MAX_ENDED, "c6"));
    }

    #[cfg(unix)]
    async fn pid(chat: &Chat, file: &str) -> i32 {
        let file = chat.dir.path().join(file);
        let written = async {
            loop {
                let text = std::fs::read_to_string(&file).unwrap_or_default();
                if text.ends_with('\n') {
                    break text.trim().parse().unwrap();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(LONG, written).await.unwrap()
    }

    #[cfg(unix)]
    async fn gone(pid: i32) {
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        let gone = async {
            while rustix::process::test_kill_process(pid).is_ok() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(LONG, gone)
            .await
            .expect("it still runs");
    }

    /// Every way to an end takes along what the command started.
    #[cfg(unix)]
    #[tokio::test]
    async fn nothing_a_command_started_outlives_it() {
        let nested = "sleep 60 & echo $! > child; wait";
        let ways: [fn(Chat); 4] = [
            |chat| {
                chat.commands.stop("c1", BackgroundState::StoppedByUser);
                std::mem::forget(chat.commands);
            },
            |chat| chat.commands.clear(),
            |chat| chat.commands.close(),
            drop,
        ];
        for end in ways {
            let chat = Chat::new();
            chat.start(nested).unwrap();
            let child = pid(&chat, "child").await;
            end(chat);
            gone(child).await;
        }
        // Also when it ends by itself, unlike a command somebody waits for.
        let chat = Chat::new();
        chat.start("sleep 60 & echo $! > child").unwrap();
        let child = pid(&chat, "child").await;
        chat.ended(&["c1"]).await;
        gone(child).await;
    }
}
