//! Serves an editor over the Language Server Protocol.
//!
//! One thread answers, one reads, one looks for repositories, and a few wait for the GitLab
//! server if there is somebody to ask it. Nothing is written to disk, and nothing but such a
//! question is sent anywhere but back to the editor.

use crate::check::{check, Severity};
use crate::complete::{complete, opens_by_itself, Item, Kind};
use crate::images::{self, Images};
use crate::include::Workspace;
use crate::look::{definition, hover};
use crate::offer::{self, Act};
use crate::origin::{Answer, Origin, Question, Refusal};
use crate::repos::Repos;
use crate::settings::Settings;
use crate::source::{Place, Position};
use crate::view::View;
use crate::yaml::{FileId, Span};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

/// A message larger than this is no request about a pipeline file.
const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;
/// How long nothing is typed before findings are looked for. A word that is only half written
/// should not be called wrong.
const SETTLE: Duration = Duration::from_millis(600);
/// Answers of the GitLab server often come together, and are looked at together.
const GATHER: Duration = Duration::from_millis(40);
/// Questions to the GitLab server at the same time.
const ASKING: usize = 4;
/// How old the list of repositories may get before opening or saving a file renews it.
const REPOS_KEPT: Duration = Duration::from_secs(60);
/// The address of a file that is only in Git; the number behind it is its [`FileId`].
const SOURCE_SCHEME: &str = "codevello-gitlab";

const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;

enum Event {
    Message(Value),
    /// Repositories, with the number of the search that found them.
    Found(Repos, Images, usize),
    /// What the GitLab server said.
    Answered(Question, Result<Answer, Refusal>),
    End,
}

/// Answers the editor at the other end of `input` and `output` until it says goodbye. What is
/// not on this machine is asked of `origin`, if there is one.
pub fn serve(
    input: impl Read + Send + 'static,
    output: impl Write,
    origin: Option<Arc<dyn Origin>>,
) -> io::Result<()> {
    let (events, inbox) = channel();
    let reader = events.clone();
    thread::spawn(move || {
        let mut input = BufReader::new(input);
        while let Ok(Some(message)) = read_message(&mut input) {
            if reader.send(Event::Message(message)).is_err() {
                return;
            }
        }
        // The server is gone already if this fails.
        let _ = reader.send(Event::End);
    });
    let questions = origin.as_ref().map(|origin| ask_with(origin, &events));
    let mut server = Server::new(output, events, questions);
    server.origin = origin;
    loop {
        let event = match server.due {
            Some(due) => inbox.recv_timeout(due.saturating_duration_since(Instant::now())),
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match event {
            Ok(Event::Message(message)) => {
                if !server.message(&message)? {
                    return Ok(());
                }
            }
            Ok(Event::Found(repos, images, search)) => server.found(repos, images, search),
            Ok(Event::Answered(question, answer)) => server.answered(question, answer),
            Err(RecvTimeoutError::Timeout) => {
                server.publish()?;
                server.ask_origin();
                server.offer_again()?;
                server.renew_lenses()?;
            }
            Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// Starts the threads that wait for the GitLab server, and returns where to put questions.
fn ask_with(origin: &Arc<dyn Origin>, events: &Sender<Event>) -> Sender<Question> {
    let (questions, waiting) = channel::<Question>();
    let waiting: Arc<Mutex<Receiver<Question>>> = Arc::new(Mutex::new(waiting));
    for _ in 0..ASKING {
        let (origin, events, waiting) = (origin.clone(), events.clone(), waiting.clone());
        thread::spawn(move || loop {
            let next = waiting
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv();
            let Ok(question) = next else { return };
            let answer = catch_unwind(AssertUnwindSafe(|| origin.look_up(&question)));
            let answer = answer.unwrap_or_else(|_| {
                Err(Refusal {
                    why: "Asking the GitLab server failed.".to_owned(),
                    everything: false,
                })
            });
            if events.send(Event::Answered(question, answer)).is_err() {
                return;
            }
        });
    }
    questions
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.by_ref().take(4096).read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let length = length.filter(|&length| length <= MAX_MESSAGE_BYTES);
    let length = length.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    // One message that cannot be read is no reason to stop.
    Ok(Some(serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

struct Document {
    path: PathBuf,
    version: Value,
}

/// Suggestions that were given while the GitLab server was still being asked.
struct Offered {
    params: Value,
    labels: Vec<String>,
}

struct Server<W> {
    output: W,
    events: Sender<Event>,
    /// Where questions to the GitLab server go. `None` if there is nobody to ask.
    questions: Option<Sender<Question>>,
    origin: Option<Arc<dyn Origin>>,
    offered: Option<Offered>,
    workspace: Workspace,
    settings: Settings,
    folders: Vec<PathBuf>,
    /// Open files by the address the editor uses for them.
    documents: HashMap<String, Document>,
    /// Documents with findings on display.
    marked: HashSet<String>,
    /// When to look for findings again.
    due: Option<Instant>,
    /// The number of the latest search for repositories, when it started, and if it is done.
    search: usize,
    searched: Option<Instant>,
    is_found: bool,
    /// The editor can show files that are only in Git.
    shows_sources: bool,
    /// The editor's command that opens the list of suggestions again.
    again: Option<String>,
    /// The editor has the commands that fill in inputs and show what to choose from.
    has_commands: bool,
}

impl<W: Write> Server<W> {
    fn new(output: W, events: Sender<Event>, questions: Option<Sender<Question>>) -> Self {
        Self {
            output,
            events,
            questions,
            origin: None,
            offered: None,
            workspace: Workspace::default(),
            settings: Settings::default(),
            folders: Vec::new(),
            documents: HashMap::new(),
            marked: HashSet::new(),
            due: None,
            search: 0,
            searched: None,
            is_found: false,
            shows_sources: false,
            again: None,
            has_commands: false,
        }
    }

    fn send(&mut self, mut message: Value) -> io::Result<()> {
        message["jsonrpc"] = "2.0".into();
        let body = message.to_string();
        write!(self.output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
        self.output.flush()
    }

    /// Handles one message. False when the editor is done.
    fn message(&mut self, message: &Value) -> io::Result<bool> {
        let method = message["method"].as_str().unwrap_or("");
        let params = &message["params"];
        let Some(id) = message.get("id").filter(|_| !method.is_empty()) else {
            if method == "exit" {
                return Ok(false);
            }
            self.notification(method, params);
            return Ok(true);
        };
        // A mistake in one answer must not take the others with it.
        let answer = catch_unwind(AssertUnwindSafe(|| self.request(method, params)));
        let answer = match answer {
            Ok(Some(result)) => json!({ "id": id, "result": result }),
            Ok(None) => {
                let message = format!("unknown method: {method}");
                json!({ "id": id, "error": { "code": METHOD_NOT_FOUND, "message": message } })
            }
            Err(_) => {
                json!({ "id": id, "error": { "code": INTERNAL_ERROR, "message": "internal error" } })
            }
        };
        self.send(answer)?;
        if self.workspace.answers.has_wanted() && self.due.is_none() {
            self.soon();
        }
        Ok(true)
    }

    fn answered(&mut self, question: Question, answer: Result<Answer, Refusal>) {
        self.workspace.answers.put(question, answer);
        if self.is_found {
            let soon = Instant::now() + GATHER;
            self.due = Some(self.due.map_or(soon, |due| due.min(soon)));
        }
    }

    /// Passes on what the last look at the open files was missing.
    fn ask_origin(&mut self) {
        for question in self.workspace.answers.take_wanted() {
            if let Some(to) = &self.questions {
                // The threads are there as long as this server is.
                let _ = to.send(question);
            }
        }
    }

    /// Tells the editor to ask for suggestions again if the GitLab server had more to say.
    fn offer_again(&mut self) -> io::Result<()> {
        if self.workspace.answers.is_waiting() {
            return Ok(());
        }
        let Some(Offered { params, labels }) = self.offered.take() else {
            return Ok(());
        };
        let items = catch_unwind(AssertUnwindSafe(|| self.suggestions(&params)));
        let now = items.ok().flatten().map(|(_, items)| labels_of(&items));
        if now.is_none_or(|now| now == labels) {
            return Ok(());
        }
        let place = json!({ "uri": params["textDocument"]["uri"], "position": params["position"] });
        self.send(json!({ "method": "codevello/suggestAgain", "params": place }))
    }

    fn request(&mut self, method: &str, params: &Value) -> Option<Value> {
        match method {
            "initialize" => Some(self.initialize(params)),
            "shutdown" => Some(Value::Null),
            "textDocument/completion" => Some(self.completion(params).unwrap_or(Value::Null)),
            "textDocument/hover" => Some(self.hover(params).unwrap_or(Value::Null)),
            "textDocument/definition" => Some(self.definition(params).unwrap_or(Value::Null)),
            "textDocument/codeLens" => Some(self.lenses(params).unwrap_or(Value::Null)),
            "textDocument/codeAction" => Some(self.actions(params).unwrap_or(Value::Null)),
            "codevello/opens" => Some(self.opens(params).into()),
            "codevello/choices" => Some(self.choices(params).unwrap_or(Value::Null)),
            "codevello/source" => Some(self.source(params).unwrap_or(Value::Null)),
            _ => None,
        }
    }

    fn notification(&mut self, method: &str, params: &Value) {
        let document = &params["textDocument"];
        let uri = document["uri"].as_str().unwrap_or("");
        match method {
            "textDocument/didOpen" => {
                self.changed(uri, &document["version"], &document["text"]);
                self.search_if_old();
            }
            "textDocument/didChange" => {
                let text = params["contentChanges"]
                    .as_array()
                    .and_then(|changes| changes.last());
                self.changed(
                    uri,
                    &document["version"],
                    text.map_or(&Value::Null, |change| &change["text"]),
                );
            }
            "textDocument/didClose" => {
                if let Some(document) = self.documents.remove(uri) {
                    self.workspace.files.close(&document.path);
                }
                self.soon();
            }
            "textDocument/didSave" => {
                self.search_if_old();
                self.soon();
            }
            "workspace/didChangeConfiguration" => {
                self.settings(&params["settings"]);
                self.look_for_repos();
            }
            "workspace/didChangeWorkspaceFolders" => {
                let gone = folders(&params["event"]["removed"]);
                self.folders.retain(|folder| !gone.contains(folder));
                self.folders.extend(folders(&params["event"]["added"]));
                self.look_for_repos();
            }
            _ => {}
        }
    }

    fn initialize(&mut self, params: &Value) -> Value {
        self.folders = folders(&params["workspaceFolders"]);
        if self.folders.is_empty() {
            self.folders
                .extend(params["rootUri"].as_str().and_then(path_of));
        }
        let options = &params["initializationOptions"];
        self.shows_sources = options["sources"].as_bool() == Some(true);
        self.again = options["suggestAgain"].as_str().map(str::to_owned);
        self.has_commands = options["commands"].as_bool() == Some(true);
        self.settings(&options["settings"]);
        self.look_for_repos();
        let mut answer = json!({
            "capabilities": {
                // Whole texts: a pipeline file is small, and nothing can get out of step.
                "textDocumentSync": { "openClose": true, "change": 1, "save": true },
                "completionProvider": { "triggerCharacters": ["$", ".", ":", " ", "[", "/", "\"", "'", "@", "\n"] },
                "hoverProvider": true,
                "definitionProvider": true,
                "workspace": { "workspaceFolders": { "supported": true, "changeNotifications": true } }
            },
            "serverInfo": { "name": "codevello-gitlab", "version": env!("CARGO_PKG_VERSION") }
        });
        if self.has_commands {
            answer["capabilities"]["codeLensProvider"] = json!({});
            answer["capabilities"]["codeActionProvider"] = true.into();
        }
        answer
    }

    /// Takes settings as they are, or as the part `codevello.gitlab` of all settings of an editor.
    fn settings(&mut self, settings: &Value) {
        let settings = settings.pointer("/codevello/gitlab").unwrap_or(settings);
        // A setting of the wrong form would otherwise switch everything off without a word.
        match serde_json::from_value::<Settings>(settings.clone()) {
            Ok(settings) => self.settings = settings,
            Err(_) if settings.is_null() => {}
            Err(error) => {
                eprintln!("GitLab settings were not understood and are left as they were: {error}");
            }
        }
    }

    fn look_for_repos(&mut self) {
        // Settings, folders or a sign-in may have changed.
        self.workspace.answers.try_again();
        self.search += 1;
        self.searched = Some(Instant::now());
        let search = self.search;
        let roots: Vec<PathBuf> = self
            .folders
            .iter()
            .chain(&self.settings.roots)
            .cloned()
            .collect();
        let named = self.settings.projects.clone();
        let events = self.events.clone();
        let origin = self.origin.clone();
        thread::spawn(move || {
            let servers = origin.map_or_else(Vec::new, |origin| origin.below_a_path());
            let repos = Repos::discover_on(&roots, &named, servers);
            let images = images::collect(&repos);
            // The server is gone if nobody takes the result.
            let _ = events.send(Event::Found(repos, images, search));
        });
    }

    fn search_if_old(&mut self) {
        if self.is_found && self.searched.is_none_or(|when| when.elapsed() > REPOS_KEPT) {
            self.look_for_repos();
        }
    }

    fn found(&mut self, repos: Repos, images: Images, search: usize) {
        if search == self.search {
            if repos.cut_short {
                eprintln!(
                    "there are too many folders to look through all of them; name closer ones in codevello.gitlab.roots"
                );
            }
            self.workspace.set_repos(repos);
            self.workspace.images = images;
            // Without the repositories everything seemed to be missing.
            self.workspace.answers.forget_wanted();
            self.is_found = true;
            self.soon();
        }
    }

    fn soon(&mut self) {
        // Until the repositories are known, everything from another one would seem to be missing.
        if self.is_found {
            self.due = Some(Instant::now() + SETTLE);
        }
    }

    fn changed(&mut self, uri: &str, version: &Value, text: &Value) {
        let (Some(path), Some(text)) = (path_of(uri), text.as_str()) else {
            return;
        };
        self.workspace.files.open(path.clone(), text.to_owned());
        self.workspace.answers.forget_wanted();
        self.offered = None;
        let version = version.clone();
        self.documents
            .insert(uri.to_owned(), Document { path, version });
        self.soon();
    }

    /// Sends the findings of all open files, since a change in one can matter to the others.
    fn publish(&mut self) -> io::Result<()> {
        self.due = None;
        let open = self.documents.iter();
        let open: Vec<_> = open
            .map(|(uri, document)| (uri.clone(), document.path.clone(), document.version.clone()))
            .collect();
        for (uri, path, version) in open {
            let found = catch_unwind(AssertUnwindSafe(|| self.findings(&path))).unwrap_or_default();
            if found.is_empty() && !self.marked.contains(&uri) {
                continue;
            }
            if found.is_empty() {
                self.marked.remove(&uri);
            } else {
                self.marked.insert(uri.clone());
            }
            let params = json!({ "uri": uri, "version": version, "diagnostics": found });
            self.send(json!({ "method": "textDocument/publishDiagnostics", "params": params }))?;
        }
        let closed: Vec<_> = self
            .marked
            .iter()
            .filter(|uri| !self.documents.contains_key(*uri))
            .cloned()
            .collect();
        for uri in closed {
            self.marked.remove(&uri);
            let params = json!({ "uri": uri, "diagnostics": [] });
            self.send(json!({ "method": "textDocument/publishDiagnostics", "params": params }))?;
        }
        Ok(())
    }

    fn findings(&mut self, path: &Path) -> Vec<Value> {
        let Some(view) = self.view(path) else {
            return Vec::new();
        };
        let findings = check(&mut self.workspace, &view);
        let findings = findings.into_iter().map(|finding| {
            let severity = match finding.severity {
                Severity::Error => 1,
                Severity::Warning => 2,
                Severity::Note => 3,
            };
            json!({
                "range": self.range(finding.span),
                "severity": severity,
                "code": finding.code,
                "source": "Codevello",
                // Editors show a finding as it is, without Markdown.
                "message": finding.message.replace('`', "'"),
                "data": finding.fix.map(|(span, text)| {
                    json!({ "range": self.range(span), "newText": text })
                }),
            })
        });
        findings.collect()
    }

    fn view(&mut self, path: &Path) -> Option<View> {
        self.workspace.settings = self.settings.for_file(path);
        self.workspace.is_looking = !self.is_found;
        self.workspace.answers.on = self.questions.is_some() && self.settings.ask_server;
        self.workspace.view(path)
    }

    /// The open file a request is about, and the place in it.
    fn place(&mut self, params: &Value) -> Option<(View, usize)> {
        let uri = params["textDocument"]["uri"].as_str()?;
        let path = self.documents.get(uri)?.path.clone();
        let view = self.view(&path)?;
        let number = |name: &str| usize::try_from(params["position"][name].as_u64()?).ok();
        let position = Position {
            line: number("line")?,
            character: number("character")?,
        };
        let offset = view.source.offset(position);
        Some((view, offset))
    }

    fn completion(&mut self, params: &Value) -> Option<Value> {
        let (view, items) = self.suggestions(params)?;
        let answers = &self.workspace.answers;
        let is_open = answers.on && (answers.has_wanted() || answers.is_waiting());
        self.offered = is_open.then(|| Offered {
            params: params.clone(),
            labels: labels_of(&items),
        });
        let items: Vec<_> = items.iter().map(|item| self.item(&view, item)).collect();
        Some(json!({ "isIncomplete": is_open, "items": items }))
    }

    fn suggestions(&mut self, params: &Value) -> Option<(View, Vec<Item>)> {
        let (view, offset) = self.place(params)?;
        // A list that opens with every new line would be in the way of the next line break.
        let is_new_line = params["context"]["triggerCharacter"] == "\n";
        let items = if is_new_line && !opens_by_itself(&mut self.workspace, &view, offset) {
            Vec::new()
        } else {
            complete(&mut self.workspace, &view, offset)
        };
        Some((view, items))
    }

    fn item(&self, view: &View, item: &Item) -> Value {
        let span = Span {
            file: view.file,
            start: item.start,
            end: item.end,
        };
        let kind = match item.kind {
            Kind::Keyword => 14,
            Kind::Value => 12,
            Kind::Job => 3,
            Kind::Template => 7,
            Kind::Stage => 20,
            Kind::Variable => 6,
            Kind::Input => 5,
            Kind::File => 17,
            Kind::Project => 19,
            Kind::Component => 9,
            Kind::Reference => 18,
        };
        let mut value = json!({
            "label": item.label,
            "kind": kind,
            "detail": item.detail,
            "sortText": format!("{:05}", item.rank),
            "textEdit": { "range": self.range(span), "newText": item.insert },
        });
        // What is typed is compared with what is inserted; a component is known by both names.
        let is_inserted = item.kind == Kind::Variable && item.insert.starts_with('$');
        if item.kind == Kind::Component || is_inserted {
            value["filterText"] = item.insert.trim_matches([' ', '"']).into();
        }
        if is_inserted {
            // In front of the names other extensions sort by their dollar sign.
            value["sortText"] = format!("!{:05}", item.rank).into();
        }
        if !item.about.is_empty() {
            value["documentation"] = json!({ "kind": "markdown", "value": item.about });
        }
        if let Some(snippet) = item.snippet.as_ref().filter(|_| self.has_commands) {
            value["textEdit"]["newText"] = snippet.clone().into();
            value["insertTextFormat"] = 2.into();
        }
        if let Some(command) = self.again.as_ref().filter(|_| item.again) {
            value["command"] = json!({ "title": "Suggest", "command": command });
        }
        value
    }

    fn hover(&mut self, params: &Value) -> Option<Value> {
        let (view, offset) = self.place(params)?;
        let (text, span) = hover(&mut self.workspace, &view, offset)?;
        Some(json!({
            "contents": { "kind": "markdown", "value": text },
            "range": self.range(span),
        }))
    }

    /// Whether the editor should open the list at a place somebody just came to.
    fn opens(&mut self, params: &Value) -> bool {
        let place = self.place(params);
        place.is_some_and(|(view, offset)| opens_by_itself(&mut self.workspace, &view, offset))
    }

    /// The lines above includes may say something else by now.
    fn renew_lenses(&mut self) -> io::Result<()> {
        if !self.has_commands {
            return Ok(());
        }
        self.send(json!({ "method": "codevello/lensesChanged", "params": {} }))
    }

    fn lenses(&mut self, params: &Value) -> Option<Value> {
        if !self.is_found {
            return None;
        }
        let uri = params["textDocument"]["uri"].as_str()?;
        let path = self.documents.get(uri)?.path.clone();
        let view = self.view(&path)?;
        let lenses = offer::lenses(&mut self.workspace, &view);
        let lenses = lenses.into_iter().map(|lens| {
            let command = Self::command(uri, &view, &lens.title, &lens.act);
            json!({ "range": self.range(lens.span), "command": command })
        });
        Some(lenses.collect())
    }

    fn command(uri: &str, view: &View, title: &str, act: &Act) -> Value {
        let position = |offset| {
            let Position { line, character } = view.source.position(offset);
            json!({ "line": line, "character": character })
        };
        match act {
            Act::Fill { at, snippet } => json!({
                "title": title,
                "command": "codevello.gitlab.fill",
                "arguments": [uri, position(*at), snippet],
            }),
            Act::Choose { at } => json!({
                "title": title,
                "command": "codevello.gitlab.choose",
                "arguments": [uri, position(*at)],
            }),
        }
    }

    /// What can be done with a click at the place of the cursor.
    fn actions(&mut self, params: &Value) -> Option<Value> {
        let mut at = params.clone();
        at["position"] = params["range"]["start"].clone();
        let (view, offset) = self.place(&at)?;
        let uri = params["textDocument"]["uri"].as_str()?;
        let mut actions = Vec::new();
        if let Some((count, act)) = offer::fill_at(&mut self.workspace, &view, offset) {
            let title = match count {
                1 => "Add the required input".to_owned(),
                count => format!("Add {count} required inputs"),
            };
            let command = Self::command(uri, &view, &title, &act);
            actions.push(json!({ "title": title, "kind": "quickfix", "command": command }));
        }
        if let Some(choices) = offer::choices(&mut self.workspace, &view, offset) {
            let title = format!("Choose another value for {}…", choices.name);
            let act = Act::Choose { at: offset };
            let command = Self::command(uri, &view, &title, &act);
            actions.push(json!({ "title": title, "kind": "refactor", "command": command }));
        }
        Some(actions.into())
    }

    fn choices(&mut self, params: &Value) -> Option<Value> {
        let (view, offset) = self.place(params)?;
        let choices = offer::choices(&mut self.workspace, &view, offset)?;
        let items = choices.items.iter().map(
            |item| json!({ "label": item.label, "detail": item.detail, "newText": item.insert }),
        );
        let items: Vec<_> = items.collect();
        Some(json!({
            "name": choices.name,
            "range": self.range(choices.span),
            "current": view.source.slice(choices.span),
            "items": items,
        }))
    }

    fn definition(&mut self, params: &Value) -> Option<Value> {
        let (view, offset) = self.place(params)?;
        let places = definition(&mut self.workspace, &view, offset);
        let places = places.into_iter().filter_map(|span| {
            Some(json!({ "uri": self.address(span.file)?, "range": self.range(span) }))
        });
        Some(places.collect())
    }

    /// The text of a file that is only in Git, for an editor that asked to show it.
    fn source(&mut self, params: &Value) -> Option<Value> {
        let id = usize::try_from(params["id"].as_u64()?).ok()?;
        let text = self.workspace.files.try_get(FileId(id))?.text.clone();
        Some(json!({ "text": text }))
    }

    fn range(&self, span: Span) -> Value {
        let source = self.workspace.files.get(span.file);
        let position = |offset| {
            let Position { line, character } = source.position(offset);
            json!({ "line": line, "character": character })
        };
        json!({ "start": position(span.start), "end": position(span.end) })
    }

    fn address(&self, file: FileId) -> Option<String> {
        let (repo, label, id, path) = match &self.workspace.files.get(file).place {
            Place::Disk(path) => {
                // The editor may know an open file by another name than the disk does.
                let open = self
                    .documents
                    .iter()
                    .find(|(_, document)| document.path == *path);
                let address = || Url::from_file_path(path).ok().map(String::from);
                return open.map(|(uri, _)| uri.clone()).or_else(address);
            }
            Place::Commit { repo, id, path } => {
                let label = self.workspace.repos.at(repo).map(|repo| repo.label());
                (Some(repo), label.unwrap_or_default(), id, path)
            }
            Place::Server { project, id, path } => (None, project.clone(), id, path),
        };
        if !self.shows_sources {
            // The file as it is in the folder now is the next best.
            let path = path
                .split('/')
                .fold(repo?.clone(), |folder, part| folder.join(part));
            return path
                .is_file()
                .then(|| Url::from_file_path(&path).ok())
                .flatten()
                .map(String::from);
        }
        let mut address = Url::parse(&format!("{SOURCE_SCHEME}:/")).ok()?;
        address.set_path(&format!("/{label}@{}/{path}", id.get(..8).unwrap_or(id)));
        address.set_query(Some(&file.0.to_string()));
        Some(address.into())
    }
}

fn labels_of(items: &[Item]) -> Vec<String> {
    items.iter().map(|item| item.label.clone()).collect()
}

/// The path behind a `file:` address, under the name the disk knows it by.
fn path_of(uri: &str) -> Option<PathBuf> {
    let url = Url::parse(uri).ok().filter(|url| url.scheme() == "file")?;
    let path = url.to_file_path().ok()?;
    if let Ok(path) = dunce::canonicalize(&path) {
        return Some(path);
    }
    // A new file that was never saved: its folder is there at least.
    let folder = dunce::canonicalize(path.parent()?).ok();
    Some(match (folder, path.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path,
    })
}

fn folders(list: &Value) -> Vec<PathBuf> {
    let folders = list.as_array().into_iter().flatten();
    folders
        .filter_map(|folder| path_of(folder["uri"].as_str()?))
        .collect()
}
