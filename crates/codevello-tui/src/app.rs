//! The application shell: wiring to the agent, the event loop, and the background work
//! whose results it waits for.

use crate::composer::Composer;
use crate::modal::Modal;
use crate::state::{new_session, AppState, NoticeLevel, Scroll, TimelineItem, TICK};
use crate::text::has_unprintable;
use crate::view;
use codevello_agent::{
    too_many_images, AgentEngine, AgentEvent, AttachedFileInfo, Connection, Prompt,
};
use codevello_auth::SecretStore;
use codevello_core::clock::local_today;
use codevello_core::policy::DOCS_ALIAS;
use codevello_core::{
    knowledge, AppConfig, AuthType, BrandIdentity, ConfigPaths, ContextBundle, Image,
    KnowledgeIndex, ModelProfile, PermissionMode, PolicyEngine, SecretRedactor, SecurityFloor,
    SessionStore, ThemeRegistry, RETIRED_MODE_NOTICE,
};
use codevello_llm::{LlmError, ModelMemory, TokenUsage};
use codevello_mcp::McpManager;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    EventStream,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use futures_util::{FutureExt, StreamExt};
use ignore::WalkBuilder;
use ratatui::backend::CrosstermBackend;
use ratatui::{DefaultTerminal, Terminal};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::pending;
use std::io;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, RwLock};
use tokio::task::JoinHandle;

const AGENT_EVENT_BUFFER: usize = 256;
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_WORKSPACE_FILES: usize = 400;
const MAX_WORKSPACE_DEPTH: usize = 6;
const EVERYTHING_PINNED: SecurityFloor = SecurityFloor {
    shell_commands_off: true,
    diff_confirmation_on: true,
    mcp_audit_on: true,
    auto_mode_off: true,
    model_discovery_off: true,
    gitlab_reads_off: true,
};

/// Everything the terminal UI needs from the process that starts it.
pub struct TuiBootstrap {
    pub brand: BrandIdentity,
    pub paths: ConfigPaths,
    pub config: AppConfig,
    pub theme_registry: ThemeRegistry,
    pub workspace_root: PathBuf,
    pub workspace_name: String,
    pub context: ContextBundle,
    pub policy: Arc<RwLock<PolicyEngine>>,
    pub mcp: Arc<RwLock<McpManager>>,
    pub secret_store: Arc<dyn SecretStore>,
    pub redactor: SecretRedactor,
    pub session_store: SessionStore,
}

/// UI state plus the handles through which it drives the agent.
pub(crate) struct App {
    pub state: AppState,
    pub engine: Arc<Mutex<AgentEngine>>,
    pub policy: Arc<RwLock<PolicyEngine>>,
    pub mcp: Arc<RwLock<McpManager>>,
    pub secrets: Arc<dyn SecretStore>,
    redactor: SecretRedactor,
    session_store: SessionStore,
    turn: Option<Turn>,
    models: Option<ModelQuery>,
    /// The connection last used, with the profile and key it was opened from.
    connection: Option<(ModelProfile, Option<String>, Connection)>,
    /// What connections learned about their endpoints, kept when their settings change.
    memory: ModelMemory,
}

/// What a turn asks of the agent.
pub(crate) enum Work {
    Prompt(Prompt),
    Compact,
}

/// A spawned task that is cancelled once nobody holds on to it.
struct Task<T>(JoinHandle<T>);

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A running turn. Its events arrive on a channel of their own, so stopping the turn
/// also discards whatever it had still queued.
struct Turn {
    events: mpsc::Receiver<AgentEvent>,
    task: Task<()>,
}

/// A connection being asked which models it serves, for `/model` or a connection test.
struct ModelQuery {
    connection: String,
    task: Task<ModelList>,
}

type ModelList = Result<Vec<String>, String>;

type PanicHook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync>;

// A panic reaches `Screen::drop` by unwinding. Built to abort instead, the program would end
// in a raw terminal without a word.
#[cfg(panic = "abort")]
compile_error!("the terminal is handed back while a panic unwinds: build with panic = \"unwind\"");

/// The terminal while the UI owns it. Dropping this hands back whatever was taken, on every
/// way out of [`run_tui`]: a quit, an error half-way through the start, a panic.
struct Screen {
    raw: bool,
    alternate: bool,
    /// Panics of any thread while the screen is taken. Printed at once, a message would land
    /// on the alternate screen and be lost with it, or be drawn across a UI that carries on
    /// because only a background task died. They are printed once the terminal is back.
    panics: Arc<std::sync::Mutex<Vec<String>>>,
    previous_hook: Option<PanicHook>,
}

impl Screen {
    /// Starts collecting panics. The terminal is left alone until [`Self::terminal`].
    fn take() -> Self {
        let panics = Arc::new(std::sync::Mutex::new(Vec::new()));
        let previous_hook = Some(std::panic::take_hook());
        let heard = Arc::clone(&panics);
        std::panic::set_hook(Box::new(move |panic| {
            if let Ok(mut heard) = heard.lock() {
                heard.push(panic.to_string());
            }
        }));
        Self {
            raw: false,
            alternate: false,
            panics,
            previous_hook,
        }
    }

    /// Switches the terminal over to what the UI draws on.
    fn terminal(&mut self) -> io::Result<DefaultTerminal> {
        enable_raw_mode()?;
        self.raw = true;
        execute!(io::stdout(), EnterAlternateScreen)?;
        self.alternate = true;
        // Comforts the UI works without; the legacy Windows console has no bracketed paste.
        let _ = execute!(io::stdout(), EnableMouseCapture);
        let _ = execute!(io::stdout(), EnableBracketedPaste);
        Terminal::new(CrosstermBackend::new(io::stdout()))
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // Each step on its own, so that one that fails does not keep the others from running.
        if self.alternate {
            let _ = execute!(io::stdout(), DisableBracketedPaste);
            let _ = execute!(io::stdout(), DisableMouseCapture);
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
        }
        if self.raw {
            let _ = disable_raw_mode();
        }
        // A thread that is panicking may not change the hook, and is on its way out anyway.
        if let (false, Some(hook)) = (std::thread::panicking(), self.previous_hook.take()) {
            std::panic::set_hook(hook);
        }
        if let Ok(panics) = self.panics.lock() {
            panics.iter().for_each(|panic| eprintln!("{panic}"));
        }
    }
}

/// Runs the terminal UI until the user quits, then saves the session.
pub async fn run_tui(bootstrap: TuiBootstrap) -> io::Result<()> {
    let mut app = App::new(bootstrap).await;
    let result = {
        let mut screen = Screen::take();
        match screen.terminal() {
            Ok(mut terminal) => app.run(&mut terminal).await,
            Err(error) => Err(error),
        }
    };

    // The terminal is back, so this can be read.
    if !app.state.session.messages.is_empty() {
        if let Err(error) = app.session_store.save(&app.state.session) {
            eprintln!("The conversation could not be saved: {error}");
        }
    }
    result
}

impl App {
    pub(crate) async fn new(boot: TuiBootstrap) -> Self {
        let engine = AgentEngine::new(
            boot.config.effective_brand(&boot.brand),
            boot.workspace_name,
            boot.context.clone(),
            boot.policy.clone(),
            boot.mcp.clone(),
            boot.redactor.clone(),
        );
        let docs = boot.config.preferences.docs_dir.as_deref();
        let docs = knowledge::locate(docs, &boot.workspace_root);
        let (workspace_files, mode) = {
            let policy = boot.policy.read().await;
            let files = mentionable_files(&boot.workspace_root, docs.as_deref(), &policy);
            (files, policy.mode())
        };
        let mut state = AppState {
            session: new_session(&boot.workspace_root, &boot.config),
            theme: boot.theme_registry.get(&boot.config.theme),
            workspace_files,
            mode,
            mcp_statuses: boot.mcp.read().await.statuses().to_vec(),
            show_thinking: boot.config.preferences.show_thinking,
            started_in_december: local_today().month() == 12,
            // Fail closed: an organisation file that cannot be read pins every switch.
            floor: AppConfig::security_floor(&boot.paths).unwrap_or(EVERYTHING_PINNED),
            brand: boot.brand,
            paths: boot.paths,
            config: boot.config,
            themes: boot.theme_registry,
            workspace_root: boot.workspace_root,
            context: boot.context,
            timeline: Vec::new(),
            layout: RefCell::default(),
            scroll: Scroll::default(),
            token_usage: TokenUsage::default(),
            context_window: None,
            composer: Composer::default(),
            queue: VecDeque::new(),
            approval: None,
            question: None,
            modal: None,
            should_quit: false,
            tick: 0,
            busy_since: None,
            activity: String::new(),
        };
        if mode == PermissionMode::Auto {
            state.warn_of_auto_mode();
        }
        if state.config.names_retired_mode {
            let title = "Mode changed to ask";
            state.notify(NoticeLevel::Warning, title, RETIRED_MODE_NOTICE);
        }
        Self {
            state,
            engine: Arc::new(Mutex::new(engine)),
            policy: boot.policy,
            mcp: boot.mcp,
            secrets: boot.secret_store,
            redactor: boot.redactor,
            session_store: boot.session_store,
            turn: None,
            models: None,
            connection: None,
            memory: ModelMemory::default(),
        }
    }

    async fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        let mut terminal_events = EventStream::new();
        let mut ticker = tokio::time::interval(TICK);

        while !self.state.should_quit {
            terminal.draw(|frame| view::draw(frame, &self.state))?;
            tokio::select! {
                _ = ticker.tick() => self.state.tick += 1,
                event = next_event(&mut self.turn) => self.on_agent_event(event).await,
                answer = model_list(&mut self.models) => self.on_models(&answer.0, answer.1),
                event = terminal_events.next() => {
                    let Some(Ok(first)) = event else { break };
                    // Whatever is already waiting arrived in the same burst as `first`.
                    let mut burst = vec![first];
                    while let Some(Some(Ok(event))) = terminal_events.next().now_or_never() {
                        burst.push(event);
                    }
                    self.on_burst(burst).await;
                }
            }
        }
        Ok(())
    }

    /// Sends `prompt` to the model and streams the reply into the timeline.
    pub(crate) async fn start_turn(&mut self, prompt: String) {
        let (enriched, attachments) = {
            // The engine is locked for a whole turn, so settings changed meanwhile land here.
            let mut engine = self.engine.lock().await;
            engine.update_context(self.state.context.clone());
            engine.resolve_mentions(&prompt).await
        };
        let attachments = self.attachable(attachments);
        self.state.record("user", prompt.clone());
        self.state.timeline.push(TimelineItem::User {
            text: prompt,
            attachments: attachments.clone(),
        });
        self.state.scroll.follow();
        self.start(Work::Prompt(Prompt::new(enriched, &attachments)));
    }

    /// Leaves out images that cannot go along, and tells why.
    fn attachable(&mut self, attachments: Vec<AttachedFileInfo>) -> Vec<AttachedFileInfo> {
        let has_images = attachments.iter().any(|file| file.image.is_some());
        let facts = has_images.then(|| self.connection().ok().map(|c| c.facts()));
        let sees = facts.flatten().and_then(|facts| facts.images);
        let mut images: Vec<Image> = Vec::new();
        let mut kept = Vec::new();
        for file in attachments {
            let problem = match &file.image {
                None => None,
                Some(Err(error)) => Some(error.to_string()),
                Some(Ok(_)) if sees == Some(false) => {
                    let (_, profile) = self.state.config.active_model_profile();
                    let model = &profile.model;
                    Some(format!(
                        "the model {model} does not see images; choose another one, or set \
                         `images = \"yes\"` in the connection if it does"
                    ))
                }
                Some(Ok(image)) => {
                    let problem = too_many_images(&images, image);
                    images.push(image.clone());
                    problem
                }
            };
            match problem {
                None => kept.push(file),
                Some(why) => {
                    let body = format!("{}: {why}", file.path);
                    self.state
                        .notify(NoticeLevel::Warning, "Not attached", body);
                }
            }
        }
        kept
    }

    /// Hands `work` to the agent as the running turn; its events arrive in the event loop.
    pub(crate) fn start(&mut self, work: Work) {
        let connection = match self.connection() {
            Ok(connection) => connection,
            Err(error) => {
                self.state.unqueue();
                let error = error.to_string();
                return self
                    .state
                    .notify(NoticeLevel::Error, "Connection error", error);
            }
        };
        self.state.busy_since = Some(self.state.tick);
        self.state.activity = match work {
            Work::Prompt(_) => "Starting…".into(),
            Work::Compact => "Summarising the conversation…".into(),
        };
        let engine = self.engine.clone();
        let (sender, events) = mpsc::channel(AGENT_EVENT_BUFFER);
        let task = tokio::spawn(async move {
            let mut engine = engine.lock().await;
            match work {
                Work::Prompt(prompt) => engine.run_turn(prompt, &connection, sender).await,
                Work::Compact => {
                    let done = engine.compact(&connection).await;
                    let _ = sender.send(AgentEvent::Compacted(done)).await;
                }
            }
        });
        self.turn = Some(Turn {
            events,
            task: Task(task),
        });
    }

    /// The active connection. It is opened once and reused until its settings or its key
    /// change, which keeps the HTTP connections to the endpoint alive between turns.
    fn connection(&mut self) -> Result<Connection, LlmError> {
        let (_, profile) = self.state.config.active_model_profile();
        let key = self.api_key();
        let opened = self.connection.as_ref();
        if let Some((.., connection)) = opened.filter(|(of, with, _)| of == profile && *with == key)
        {
            return Ok(connection.clone());
        }
        let connection = Connection::open_with(
            profile,
            key.clone(),
            self.redactor.clone(),
            self.memory.clone(),
        )?;
        self.connection = Some((profile.clone(), key, connection.clone()));
        Ok(connection)
    }

    /// Re-reads everything the prompt is assembled from, after a setting that shapes it changed.
    pub(crate) async fn reload_context(&mut self) {
        let state = &mut self.state;
        let root = &state.workspace_root;
        let docs = knowledge::locate(state.config.preferences.docs_dir.as_deref(), root);
        let mut policy = self.policy.write().await;
        policy.set_docs_dir(docs.clone());
        state.workspace_files = mentionable_files(root, docs.as_deref(), &policy);
        // A row picked in the old list of files means nothing in the new one.
        state.composer.selected = 0;
        state.context = ContextBundle::load(root, &state.paths, &state.config.preferences);
    }

    /// Applies an event of the running turn; `None` means the turn ended without saying so.
    /// When a turn is over, the next queued message starts one.
    async fn on_agent_event(&mut self, event: Option<AgentEvent>) {
        let ended = matches!(event, None | Some(AgentEvent::TurnCompleted));
        if let Some(event) = event {
            self.state.apply(event);
        } else {
            self.report_crash().await;
            self.state.finish_turn();
        }
        if ended {
            self.turn = None;
            if let Some(next) = self.state.queue.pop_front() {
                self.start_turn(next).await;
            }
        }
    }

    /// A turn whose events end without `TurnCompleted` was ended by its task. If that task
    /// panicked, the timeline says so; the request would otherwise just fall silent.
    async fn report_crash(&mut self) {
        let Some(turn) = &mut self.turn else {
            return;
        };
        // The channel is closed, so the task is over, or will be once it has unwound.
        let Err(error) = (&mut turn.task.0).await else {
            return;
        };
        if error.is_panic() {
            let body = format!("The request ended on an internal error, which is a bug: {error}");
            self.state.apply(AgentEvent::Error(body));
        }
    }

    /// Stops the running turn. What was queued behind it returns to the composer unsent.
    pub(crate) fn stop_turn(&mut self) {
        self.turn = None;
        self.state.finish_turn();
        self.state.unqueue();
        self.state.notify(
            NoticeLevel::Warning,
            "Stopped",
            "Request cancelled. What it had already done stays.",
        );
    }

    pub(crate) async fn set_mode(&mut self, mode: PermissionMode) {
        if let Err(problem) = self.policy.write().await.set_mode(mode) {
            let title = "Mode not changed";
            return self.state.notify(NoticeLevel::Warning, title, problem);
        }
        if mode == PermissionMode::Auto && self.state.mode != mode {
            self.state.warn_of_auto_mode();
        }
        self.state.mode = mode;
    }

    /// The stored API key of the active connection, if it uses one.
    pub(crate) fn api_key(&self) -> Option<String> {
        let (name, profile) = self.state.config.active_model_profile();
        if profile.auth_type == AuthType::None {
            return None;
        }
        let key_ref = profile.effective_key_ref(name);
        self.secrets.get_secret(&key_ref).ok().flatten()
    }

    /// Asks the active connection which models it serves without holding up the UI; the
    /// answer reaches [`Self::on_models`]. A question still open is abandoned.
    pub(crate) fn ask_for_models(&mut self) {
        let connection = self.connection().map_err(|error| error.to_string());
        let (name, _) = self.state.config.active_model_profile();
        let task = tokio::spawn(async move {
            let provider = connection?.provider;
            let listing = tokio::time::timeout(MODEL_LIST_TIMEOUT, provider.list_models());
            let unanswered = |_| format!("no answer after {} s", MODEL_LIST_TIMEOUT.as_secs());
            let models = listing.await.map_err(unanswered)?;
            let models = models.map_err(|error| error.to_string())?;
            let ids = models.into_iter().map(|model| model.id);
            // An id goes back to the endpoint as it is, so one that cannot be shown as it is
            // is not offered.
            Ok(ids.filter(|id| !has_unprintable(id)).collect())
        });
        self.models = Some(ModelQuery {
            connection: name.to_owned(),
            task: Task(task),
        });
    }

    /// Abandons the open question to the endpoint, if any; nobody is waiting for it any more.
    pub(crate) fn forget_models(&mut self) {
        self.models = None;
    }

    /// Hands the endpoint's answer to the dialog that asked for it.
    fn on_models(&mut self, connection: &str, models: ModelList) {
        match self.state.modal.take() {
            Some(Modal::Settings(mut settings)) => {
                settings.testing = false;
                settings.status = Some(self.import_models(connection, models));
                self.state.modal = Some(Modal::Settings(settings));
            }
            Some(Modal::Model(mut picker)) => {
                picker.merge(&self.state.config, models);
                self.state.modal = Some(Modal::Model(picker));
            }
            other => self.state.modal = other,
        }
    }
}

/// The next event of the running turn. Pends while idle; `None` once the turn is gone.
async fn next_event(turn: &mut Option<Turn>) -> Option<AgentEvent> {
    match turn {
        Some(turn) => turn.events.recv().await,
        None => pending().await,
    }
}

/// The connection that was asked and its answer. Pends while nothing is being asked.
async fn model_list(query: &mut Option<ModelQuery>) -> (String, ModelList) {
    let Some(asked) = query else {
        return pending().await;
    };
    let answer = (&mut asked.task.0).await;
    let connection = query.take().map(|query| query.connection);
    let answer = answer.unwrap_or_else(|error| Err(error.to_string()));
    (connection.unwrap_or_default(), answer)
}

/// Appends the models that are not listed yet, keeping the existing order.
pub(crate) fn add_missing(models: &mut Vec<String>, new: impl IntoIterator<Item = String>) {
    for model in new {
        if !models.contains(&model) {
            models.push(model);
        }
    }
}

/// What `@` offers: the knowledge folder's documents under its alias, then the workspace files.
fn mentionable_files(root: &Path, docs: Option<&Path>, policy: &PolicyEngine) -> Vec<String> {
    let alias = DOCS_ALIAS.trim_start_matches('@');
    let documents = docs.map(KnowledgeIndex::scan).unwrap_or_default().docs;
    let documents = documents.iter().map(|doc| format!("{alias}/{}", doc.path));
    let mut files: Vec<String> = documents.collect();
    add_missing(&mut files, workspace_files(root, policy));
    files
}

/// Workspace files offered for `@` mentions: git-aware, shallow, and none of those the
/// policy keeps from the agent. The walk is ordered, so the limit always keeps the same files.
fn workspace_files(root: &Path, policy: &PolicyEngine) -> Vec<String> {
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(MAX_WORKSPACE_DEPTH))
        .sort_by_file_name(Ord::cmp)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    walker
        .flatten()
        .filter(|entry| !entry.path().is_dir())
        .filter_map(|entry| Some(entry.path().strip_prefix(root).ok()?.to_owned()))
        .filter(|relative| !policy.is_protected_file(relative))
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
        .take(MAX_WORKSPACE_FILES)
        .collect()
}

#[cfg(test)]
impl App {
    /// Waits for the endpoint's answer the way the event loop would.
    pub(crate) async fn models_answered(&mut self) {
        let (connection, models) = model_list(&mut self.models).await;
        self.on_models(&connection, models);
    }

    pub(crate) fn is_asking_for_models(&self) -> bool {
        self.models.is_some()
    }

    /// Feeds the running turn's events to the app until the turn is over.
    pub(crate) async fn turn_finished(&mut self) {
        while self.turn.is_some() {
            let event = next_event(&mut self.turn).await;
            self.on_agent_event(event).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Part;
    use crate::test_support::test_app;

    fn policy(root: &Path) -> PolicyEngine {
        PolicyEngine::new(root.to_path_buf(), PermissionMode::default(), true, true)
    }

    #[test]
    fn add_missing_keeps_order_and_skips_duplicates() {
        let mut models = vec!["a".to_owned(), "b".to_owned()];
        add_missing(&mut models, ["b", "c", "c"].map(String::from));
        assert_eq!(models, ["a", "b", "c"]);
    }

    #[test]
    fn workspace_files_are_relative_ordered_and_leave_out_what_the_policy_protects() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["src", "b", ".git", ".aws"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let protected = [
            ".env",
            ".env.local",
            "id_rsa",
            "server.pem",
            ".aws/credentials",
        ];
        let offered = ["src/main.rs", "README.md", "b/z.txt", "a.txt"];
        for file in protected.iter().chain(&offered).chain(&[".git/config"]) {
            std::fs::write(dir.path().join(file), "").unwrap();
        }
        assert_eq!(
            workspace_files(dir.path(), &policy(dir.path())),
            ["README.md", "a.txt", "b/z.txt", "src/main.rs"]
        );
    }

    #[test]
    fn knowledge_documents_are_offered_first_under_their_alias() {
        let (workspace, handbook) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(workspace.path().join("docs")).unwrap();
        for file in ["docs/git.md", "main.rs"] {
            std::fs::write(workspace.path().join(file), "").unwrap();
        }
        for file in ["git.md", "review.md"] {
            std::fs::write(handbook.path().join(file), "").unwrap();
        }
        let policy = policy(workspace.path());
        let files = mentionable_files(workspace.path(), Some(handbook.path()), &policy);
        assert_eq!(files, ["docs/git.md", "docs/review.md", "main.rs"]);
        assert_eq!(mentionable_files(workspace.path(), None, &policy).len(), 2);
    }

    #[tokio::test]
    async fn a_connection_is_opened_once_and_again_only_when_its_settings_change() {
        let (mut app, _dir) = test_app().await;
        let first = app.connection().unwrap();
        let again = app.connection().unwrap();
        assert!(Arc::ptr_eq(&first.provider, &again.provider));

        app.state.config.editable_profile().max_tokens = 99;
        let changed = app.connection().unwrap();
        assert!(!Arc::ptr_eq(&first.provider, &changed.provider));
        assert_eq!(changed.max_tokens, 99);
    }

    #[tokio::test]
    async fn a_mentioned_image_goes_along_only_to_a_model_that_may_see_it() {
        let gif = b"GIF89a\x08\0\x08\0\0\0\0\x2c\0\0\0\0\x08\0\x08\0\0\x02\x01\0\0\x3b";
        // (model, whether the image is attached)
        for (model, attached) in [("gpt-4.1", true), ("gpt-3.5-turbo", false)] {
            let (mut app, _dir) = test_app().await;
            let profile = ModelProfile {
                model: model.into(),
                ..ModelProfile::default()
            };
            app.state.config.profiles.insert("x".into(), profile);
            app.state.config.active_profile = "x".into();
            let image = Image::read(gif, Some("shot.gif"));
            let file = AttachedFileInfo {
                path: "shot.gif".into(),
                lines: 0,
                bytes: 1,
                image: Some(image),
            };
            assert_eq!(app.attachable(vec![file]).len(), usize::from(attached));
            let told = app.state.timeline.iter().any(
                |item| matches!(item, TimelineItem::Notice { body, .. } if body.contains(model)),
            );
            assert_eq!(told, !attached);
        }
    }

    #[tokio::test]
    async fn stopping_a_turn_returns_to_idle_and_says_so() {
        let (mut app, _dir) = test_app().await;
        app.start_turn("hello".to_owned()).await;
        assert!(app.state.is_busy());
        assert!(matches!(
            app.state.timeline.as_slice(),
            [TimelineItem::User { text, .. }] if text == "hello"
        ));

        app.stop_turn();
        assert!(!app.state.is_busy());
        assert!(matches!(
            app.state.timeline.last(),
            Some(TimelineItem::Notice { title, .. }) if title == "Stopped"
        ));
    }

    #[tokio::test]
    async fn a_stopped_turn_takes_its_pending_events_with_it() {
        let (mut app, _dir) = test_app().await;
        app.start_turn("hello".to_owned()).await;
        // Give the turn time to queue events before it is stopped.
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.stop_turn();
        assert!(app.turn.is_none());

        app.start_turn("again".to_owned()).await;
        app.turn_finished().await;
        let replies = app.state.timeline.iter();
        let replies = replies.filter(|item| matches!(item, TimelineItem::Assistant(_)));
        assert_eq!(
            replies.count(),
            1,
            "only the second turn may have written a reply"
        );
    }

    #[tokio::test]
    async fn a_turn_whose_task_panics_ends_with_an_error_instead_of_silence() {
        let (mut app, _dir) = test_app().await;
        app.state.busy_since = Some(0);
        app.state.queue.push_back("queued".to_owned());
        let (sender, events) = mpsc::channel::<AgentEvent>(1);
        // The receiver is still held, so this fails, and unwinding drops the sender.
        let task = tokio::spawn(async move {
            assert!(sender.is_closed(), "the engine broke");
        });
        let task = Task(task);
        app.turn = Some(Turn { events, task });
        app.turn_finished().await;

        assert!(!app.state.is_busy());
        assert_eq!(app.state.composer.text, "queued", "nothing more is sent");
        let Some(TimelineItem::Notice { level, body, .. }) = app.state.timeline.last() else {
            panic!("expected a notice");
        };
        assert_eq!(*level, NoticeLevel::Error);
        assert!(body.contains("the engine broke"), "{body}");
    }

    #[tokio::test]
    async fn a_finished_turn_sends_the_next_queued_message() {
        let (mut app, _dir) = test_app().await;
        app.start_turn("first".to_owned()).await;
        app.state.queue.push_back("second".to_owned());
        app.turn_finished().await;

        assert!(!app.state.is_busy());
        assert!(app.state.queue.is_empty());
        let prompts = app.state.timeline.iter().filter_map(|item| match item {
            TimelineItem::User { text, .. } => Some(text.as_str()),
            _ => None,
        });
        assert_eq!(prompts.collect::<Vec<_>>(), ["first", "second"]);
        assert!(matches!(
            app.state.timeline.last(),
            Some(TimelineItem::Assistant(parts)) if matches!(parts.last(), Some(Part::Text(_)))
        ));
    }

    #[tokio::test]
    async fn stopping_or_failing_returns_queued_messages_to_the_composer() {
        let (mut app, _dir) = test_app().await;
        app.start_turn("first".to_owned()).await;
        app.state
            .queue
            .extend(["second".to_owned(), "third".to_owned()]);
        app.state.composer.set("draft");
        app.stop_turn();
        assert_eq!(app.state.composer.text, "second\nthird\ndraft");

        app.state.composer.clear();
        app.state.queue.push_back("queued".to_owned());
        app.state.apply(AgentEvent::Error("HTTP 500".to_owned()));
        assert!(app.state.queue.is_empty());
        assert_eq!(app.state.composer.text, "queued");
    }
}
