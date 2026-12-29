//! The messages of one session: the turn that answers one of them, and those the user wrote
//! while it runs. A message is always in exactly one place, so none is lost or sent twice.

use crate::prompt::{assemble, Assembled};
use crate::protocol::ContentBlock;
use crate::rpc::{Id, RpcError};
use crate::server::locked;
use crate::session::{Session, Work};
use crate::turn::{announce_prompt, note_prompt, Channel};
use crate::{EXTENSION_PREFIX, META_PREFIX};
use async_trait::async_trait;
use codevello_agent::{AgentEngine, Inbox, Prompt};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{watch, Notify};

/// More than anybody writes during one turn.
const MAX_WAITING: usize = 20;

/// A `session/prompt` that has not been answered.
pub(crate) struct Message {
    pub request: Id,
    /// What the editor calls it, if it may wait for its turn.
    pub name: Option<String>,
    pub work: Work,
    pub without_images: bool,
}

pub(crate) struct Desk {
    root: PathBuf,
    state: Mutex<State>,
    arrivals: watch::Sender<u64>,
}

#[derive(Default)]
struct State {
    turn: Option<RunningTurn>,
    waiting: VecDeque<Message>,
    /// Those the running turn has read. The editor does not know yet.
    taken: VecDeque<Arc<Taken>>,
}

struct RunningTurn {
    request: Id,
    /// It answers a message. Taking changes back also holds the turn, but asks no model.
    answers: bool,
    stop: Arc<Notify>,
    /// Somebody wanted it to stop, even if it ended by itself before it noticed.
    stopped: bool,
}

struct Taken {
    request: Id,
    name: Option<String>,
    assembled: Assembled,
    /// How many of the steps of [`tell_taken`] are done.
    steps: AtomicU8,
}

/// What stops the turn that has begun.
pub(crate) type Stop = Arc<Notify>;

pub(crate) enum Submitted {
    Begins(Message, Stop),
    Waits,
}

/// What comes after a turn.
#[derive(Default)]
pub(crate) struct Next {
    pub begins: Option<(Message, Stop)>,
    /// Those that are not sent after all, because the turn before them did not go well.
    pub returned: Vec<Message>,
}

impl State {
    fn begin(&mut self, request: Id, answers: bool) -> Stop {
        let stop = Stop::default();
        self.turn = Some(RunningTurn {
            request,
            answers,
            stop: stop.clone(),
            stopped: false,
        });
        stop
    }

    /// Those a running turn can read: all up to a command, which needs a turn of its own.
    fn readable(&self) -> impl Iterator<Item = (&Id, &Arc<[ContentBlock]>)> {
        self.waiting
            .iter()
            .map_while(|message| match &message.work {
                Work::Prompt(blocks) => Some((&message.request, blocks)),
                _ => None,
            })
    }
}

impl Desk {
    pub(crate) fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            root,
            state: Mutex::default(),
            arrivals: watch::Sender::new(0),
        })
    }

    /// Holds the turn for `request`, which is not a message, and returns what stops it; `None`
    /// while another one is running.
    pub(crate) fn begin(&self, request: Id) -> Option<Stop> {
        let mut state = locked(&self.state);
        state.turn.is_none().then(|| state.begin(request, false))
    }

    /// Begins a turn with `message`, or has it wait for the running one if it has a name.
    pub(crate) fn submit(&self, message: Message) -> Result<Submitted, RpcError> {
        let mut state = locked(&self.state);
        if state.turn.is_none() {
            let stop = state.begin(message.request.clone(), true);
            return Ok(Submitted::Begins(message, stop));
        }
        if message.name.is_none() {
            let why = "this session is still answering a prompt";
            return Err(RpcError::invalid_request(why));
        }
        if state.waiting.iter().any(|known| known.name == message.name) {
            return Err(RpcError::invalid_params(
                "a message with this id is waiting already",
            ));
        }
        if state.waiting.len() >= MAX_WAITING {
            let why = "Too many messages are waiting. Send it again once the answer is finished.";
            return Err(RpcError::refused("too_many_messages", why));
        }
        state.waiting.push_back(message);
        drop(state);
        self.arrivals.send_modify(|count| *count += 1);
        Ok(Submitted::Waits)
    }

    /// Ends the turn. If it went well, the first waiting message begins the next one in the
    /// same moment, so that no other can come in between.
    pub(crate) fn next(&self, went_well: bool) -> Next {
        let mut state = locked(&self.state);
        let stopped = state.turn.take().is_some_and(|turn| turn.stopped);
        if stopped || !went_well {
            return Next {
                begins: None,
                returned: state.waiting.drain(..).collect(),
            };
        }
        let begins = state.waiting.pop_front().map(|message| {
            let stop = state.begin(message.request.clone(), true);
            (message, stop)
        });
        Next {
            begins,
            returned: Vec::new(),
        }
    }

    pub(crate) fn is_busy(&self) -> bool {
        locked(&self.state).turn.is_some()
    }

    /// Whether a message is being answered, or will be as soon as the turn is free.
    pub(crate) fn is_answering(&self) -> bool {
        let state = locked(&self.state);
        let turn = state.turn.as_ref();
        turn.is_some_and(|turn| turn.answers || !state.waiting.is_empty())
    }

    /// Stops the running turn, if there is one. A turn that has not got as far as listening
    /// yet finds the request waiting for it.
    pub(crate) fn cancel(&self) {
        if let Some(turn) = &mut locked(&self.state).turn {
            turn.stopped = true;
            turn.stop.notify_one();
        }
    }

    /// [`Self::cancel`] for the turn that answers `request`; whether that was this one.
    pub(crate) fn cancel_request(&self, request: &Id) -> bool {
        let mut state = locked(&self.state);
        let ours = state.turn.as_mut().filter(|turn| turn.request == *request);
        ours.map(|turn| {
            turn.stopped = true;
            turn.stop.notify_one();
        })
        .is_some()
    }

    /// Takes back a message nobody has read yet.
    pub(crate) fn withdraw(&self, is_meant: impl Fn(&Message) -> bool) -> Option<Message> {
        let waiting = &mut locked(&self.state).waiting;
        let at = waiting.iter().position(is_meant)?;
        waiting.remove(at)
    }
}

#[async_trait]
impl Inbox for Desk {
    async fn arrived(&self) {
        let mut arrivals = self.arrivals.subscribe();
        while locked(&self.state).readable().next().is_none() {
            // The sender lives as long as `self`.
            let _ = arrivals.changed().await;
        }
    }

    async fn take(&self, engine: &AgentEngine) -> Vec<Prompt> {
        let read: Vec<(Id, Arc<[ContentBlock]>)> = {
            let state = locked(&self.state);
            let readable = state.readable();
            readable
                .map(|(id, blocks)| (id.clone(), blocks.clone()))
                .collect()
        };
        let mut ready = Vec::new();
        for (request, blocks) in read {
            ready.push((request, assemble(engine, &self.root, &blocks).await));
        }
        // Nothing waits from here on: a message leaves its place only together with the return.
        let mut state = locked(&self.state);
        if state.turn.as_ref().is_none_or(|turn| turn.stopped) {
            return Vec::new();
        }
        let mut prompts = Vec::new();
        for (request, assembled) in ready {
            let at = state.waiting.iter().position(|m| m.request == request);
            let Some(message) = at.and_then(|at| state.waiting.remove(at)) else {
                // Withdrawn meanwhile.
                continue;
            };
            let mut prompt = assembled.prompt.clone();
            if message.without_images {
                prompt.leave_out_images();
            }
            prompts.push(prompt);
            state.taken.push_back(Arc::new(Taken {
                request,
                name: message.name,
                assembled,
                steps: AtomicU8::new(0),
            }));
        }
        prompts
    }
}

/// Adds the messages the turn has read to the saved conversation and answers their requests.
/// Stopped half-way, it is done again when the turn is closed.
pub(crate) async fn tell_taken(channel: &Channel, session: &Session) {
    loop {
        let Some(taken) = locked(&session.desk.state).taken.front().cloned() else {
            return;
        };
        let done = |steps| taken.steps.store(steps, Ordering::SeqCst);
        if taken.steps.load(Ordering::SeqCst) < 1 {
            let mode = session.mode().await;
            note_prompt(session, &taken.assembled, mode);
            done(1);
        }
        if taken.steps.load(Ordering::SeqCst) < 2 {
            let sight = session.sight();
            if !taken.assembled.prompt.images.is_empty() && !sight.sees {
                let why = format!(
                    "The model {} does not see images, so it got the message without them.",
                    sight.model
                );
                channel
                    .notice(session, "warning", "Not attached", &why)
                    .await;
            }
            // A turn has run before it, so it is not the first one.
            announce_prompt(channel, session, &taken.assembled, false).await;
            channel.save(session).await;
            done(2);
        }
        if let Some(name) = taken
            .name
            .as_ref()
            .filter(|_| taken.steps.load(Ordering::SeqCst) < 3)
        {
            changed(channel, session, name, "taken").await;
            done(3);
        }
        channel
            .out
            .respond(&taken.request, Ok(answered("end_turn", "taken")))
            .await;
        locked(&session.desk.state).taken.pop_front();
    }
}

/// Tells what became of a waiting message, at the place in the conversation where it belongs.
pub(crate) async fn changed(channel: &Channel, session: &Session, name: &str, state: &str) {
    let params = json!({ "sessionId": session.id, "id": name, "state": state });
    let method = format!("{EXTENSION_PREFIX}messages/changed");
    channel.out.notify(&method, params).await;
}

/// The answer to a prompt that got no turn of its own.
pub(crate) fn answered(stop_reason: &str, how: &str) -> Value {
    json!({ "stopReason": stop_reason, "_meta": { format!("{META_PREFIX}message"): how } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(request: i64, name: Option<&str>) -> Message {
        Message {
            request: Id::Number(request),
            name: name.map(str::to_owned),
            work: Work::Prompt(Vec::new().into()),
            without_images: false,
        }
    }

    fn requests(messages: &[Message]) -> Vec<Id> {
        messages.iter().map(|m| m.request.clone()).collect()
    }

    #[test]
    fn what_waits_goes_on_in_order_and_never_beside_another_turn() {
        let desk = Desk::new(PathBuf::new());
        // Held by something that is no prompt, such as taking back changes.
        assert!(desk.begin(Id::Number(1)).is_some());
        assert!(desk.begin(Id::Number(2)).is_none());
        for (request, name) in [(3, "a"), (4, "b")] {
            let submitted = desk.submit(message(request, Some(name))).unwrap();
            assert!(matches!(submitted, Submitted::Waits));
        }
        assert!(desk.submit(message(5, None)).is_err());

        for request in [3, 4] {
            let (begins, _) = desk.next(true).begins.unwrap();
            assert_eq!(begins.request, Id::Number(request));
            assert!(desk.is_busy() && desk.begin(Id::Number(6)).is_none());
        }
        assert!(desk.next(true).begins.is_none() && !desk.is_busy());
    }

    #[test]
    fn a_turn_stopped_just_as_it_ended_starts_no_other() {
        let desk = Desk::new(PathBuf::new());
        desk.begin(Id::Number(1)).unwrap();
        desk.submit(message(2, Some("a"))).unwrap();
        desk.cancel();
        // It had ended by itself before it noticed.
        let next = desk.next(true);
        assert!(next.begins.is_none());
        assert_eq!(requests(&next.returned), [Id::Number(2)]);

        desk.begin(Id::Number(3)).unwrap();
        desk.submit(message(4, Some("a"))).unwrap();
        assert_eq!(requests(&desk.next(false).returned), [Id::Number(4)]);
    }

    #[test]
    fn only_so_many_wait() {
        let desk = Desk::new(PathBuf::new());
        desk.begin(Id::Number(0)).unwrap();
        for at in 1..=20 {
            desk.submit(message(at, Some(&at.to_string()))).unwrap();
        }
        let refused = desk.submit(message(21, Some("21"))).err().unwrap();
        assert_eq!(refused.data.unwrap()["reason"], "too_many_messages");
    }
}
