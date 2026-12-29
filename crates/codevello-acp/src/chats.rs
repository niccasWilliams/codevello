//! The chats that are open on one connection: how many there may be, how many may answer at
//! once, and what they have to know of each other.

use crate::rpc::RpcError;
use crate::server::locked;
use crate::session::Session;
use codevello_core::SessionError;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// More than anybody follows. Each one has its own MCP servers and its own history in memory.
pub(crate) const MAX_OPEN: usize = 12;
/// All of them share one machine and, mostly, the rate limit of one endpoint.
pub(crate) const MAX_ANSWERING: usize = 4;

#[derive(Default)]
pub(crate) struct Chats(Mutex<State>);

#[derive(Default)]
struct State {
    open: HashMap<String, Arc<Session>>,
    /// Places held by chats that are being opened.
    opening: usize,
    /// The saved chats that are asked for and not open yet.
    awaited: Vec<Awaited>,
    /// The editor has gone, and nothing opens any more.
    closed: bool,
}

/// A saved chat from the request to open it until it is open. Whether it was closed or deleted
/// meanwhile is noted here, as there is no chat yet to do that to.
#[derive(Clone)]
pub(crate) struct Awaited {
    id: String,
    is_called_off: Arc<AtomicBool>,
}

impl Awaited {
    pub(crate) fn is_called_off(&self) -> bool {
        self.is_called_off.load(Ordering::Relaxed)
    }
}

/// Room for one chat that is being opened, given back unless it is filled.
pub(crate) struct Place {
    chats: Arc<Chats>,
    is_filled: bool,
}

impl Drop for Place {
    fn drop(&mut self) {
        if !self.is_filled {
            locked(&self.chats.0).opening -= 1;
        }
    }
}

impl Place {
    /// Opens `session` in this place. It comes back if the editor has gone meanwhile or no longer
    /// wants it.
    pub(crate) fn fill(
        mut self,
        session: Arc<Session>,
        awaited: Option<&Awaited>,
    ) -> Result<(), Arc<Session>> {
        let mut state = locked(&self.chats.0);
        if state.closed || awaited.is_some_and(Awaited::is_called_off) {
            drop(state);
            return Err(session);
        }
        state.opening -= 1;
        state.open.insert(session.id.clone(), session);
        drop(state);
        self.is_filled = true;
        Ok(())
    }
}

impl Chats {
    pub(crate) fn all(&self) -> Vec<Arc<Session>> {
        locked(&self.0).open.values().cloned().collect()
    }

    pub(crate) fn get(&self, id: &str) -> Option<Arc<Session>> {
        locked(&self.0).open.get(id).cloned()
    }

    /// Notes that the saved chat `id` is about to be opened. Only the reader of the connection
    /// calls this, so whatever the editor asks for later finds it.
    pub(crate) fn await_chat(&self, id: &Value) -> Awaited {
        let awaited = Awaited {
            id: id.as_str().unwrap_or_default().to_owned(),
            is_called_off: Arc::default(),
        };
        let mut state = locked(&self.0);
        // Of the others only those are left that somebody still opens.
        state
            .awaited
            .retain(|one| Arc::strong_count(&one.is_called_off) > 1);
        state.awaited.push(awaited.clone());
        awaited
    }

    /// Takes the chat `id` out, also one that is only being opened: that one never appears.
    pub(crate) fn remove(&self, id: &str) -> Option<Arc<Session>> {
        let mut state = locked(&self.0);
        for one in state.awaited.iter().filter(|one| one.id == id) {
            one.is_called_off.store(true, Ordering::Relaxed);
        }
        state.open.remove(id)
    }

    /// Takes all of them out for good.
    pub(crate) fn close(&self) -> Vec<Arc<Session>> {
        let mut state = locked(&self.0);
        state.closed = true;
        state.open.drain().map(|(_, session)| session).collect()
    }

    /// A place for one more chat.
    pub(crate) fn place(self: &Arc<Self>) -> Result<Place, RpcError> {
        self.hold(&mut locked(&self.0))
    }

    fn hold(self: &Arc<Self>, state: &mut State) -> Result<Place, RpcError> {
        if state.open.len() + state.opening >= MAX_OPEN {
            let why = format!(
                "{MAX_OPEN} chats are open, which is the limit. Close one to open another."
            );
            return Err(RpcError::refused("too_many_chats", why));
        }
        state.opening += 1;
        Ok(Place {
            chats: self.clone(),
            is_filled: false,
        })
    }

    /// A place for the saved chat that is `awaited`, of the project at `root`. If it is open
    /// already, as when a view was closed and comes back, that one makes way and is returned,
    /// unless it is working.
    pub(crate) fn place_of(
        self: &Arc<Self>,
        awaited: &Awaited,
        root: &Path,
    ) -> Result<(Place, Option<Arc<Session>>), RpcError> {
        let id = awaited.id.as_str();
        let mut state = locked(&self.0);
        if awaited.is_called_off() {
            return Err(RpcError::cancelled());
        }
        if let Some(open) = state.open.get(id) {
            if open.root != root {
                let project = open.root.display().to_string();
                let error = SessionError::OtherWorkspace(project);
                return Err(RpcError::saved_session(id, &error));
            }
            if open.is_busy() {
                let why = "this session is still answering a prompt";
                return Err(RpcError::invalid_request(why));
            }
        }
        let before = state.open.remove(id);
        Ok((self.hold(&mut state)?, before))
    }

    /// Whether a message to `session` may begin a turn. One that waits for a turn there has its
    /// place already. Asked before anything is noted of the message; only the reader of the
    /// connection begins turns, so what it is told holds until it has begun one.
    pub(crate) fn may_begin(&self, session: &Session) -> Result<(), RpcError> {
        if session.desk.is_answering() {
            return Ok(());
        }
        let state = locked(&self.0);
        let answering = state.open.values().filter(|chat| chat.desk.is_answering());
        if answering.count() < MAX_ANSWERING {
            return Ok(());
        }
        let why = format!(
            "{MAX_ANSWERING} chats are answering already, which is the limit. Wait for one to \
             finish, or stop one."
        );
        Err(RpcError::refused("too_many_running", why))
    }

    /// The other chats that have changed the file at `path` or ask to change it right now, for
    /// the question `session` is about to put to the user. `shown` is what it calls the file.
    pub(crate) fn same_file(&self, session: &Session, path: &Path, shown: &str) -> Option<Value> {
        let mut others: Vec<Arc<Session>> = self.all();
        others.retain(|other| other.id != session.id);
        others.sort_by(|a, b| a.id.cmp(&b.id));
        let chats = others.iter().filter_map(|other| {
            let state = other.files.state_of(path)?;
            Some(json!({
                "sessionId": other.id,
                "title": other.transcript.title(),
                "state": state,
            }))
        });
        let chats: Vec<Value> = chats.collect();
        (!chats.is_empty()).then(|| json!({ "path": shown, "chats": chats }))
    }
}

/// The files a chat has to do with, by their real paths: two chats may have different roots.
#[derive(Default)]
pub(crate) struct Files(Mutex<Touched>);

#[derive(Default)]
struct Touched {
    /// Changed since the chat was opened here, also by taking a change back.
    changed: HashSet<PathBuf>,
    /// The one the user is asked about, until the change is made or refused.
    asked: Option<PathBuf>,
}

impl Files {
    pub(crate) fn note_changed(&self, path: &Path) {
        locked(&self.0).changed.insert(path.to_owned());
    }

    /// What the chat goes on with when it is opened again.
    pub(crate) fn hand_over(&self) -> Self {
        Self(Mutex::new(Touched {
            changed: locked(&self.0).changed.clone(),
            asked: None,
        }))
    }

    /// Notes that the user is asked about `path`, for as long as the result lives.
    pub(crate) fn ask(&self, path: &Path) -> Asking<'_> {
        locked(&self.0).asked = Some(path.to_owned());
        Asking(self)
    }

    fn state_of(&self, path: &Path) -> Option<&'static str> {
        let touched = locked(&self.0);
        if touched.asked.as_deref() == Some(path) {
            return Some("waiting");
        }
        touched.changed.contains(path).then_some("changed")
    }
}

pub(crate) struct Asking<'a>(&'a Files);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        locked(&self.0 .0).asked = None;
    }
}
