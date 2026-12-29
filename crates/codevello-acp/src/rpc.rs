//! JSON-RPC 2.0 as the protocol uses it: requests, notifications and responses in both
//! directions, one object per message.

use crate::wire::MAX_MESSAGE_BYTES;
use codevello_core::SessionError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::{mpsc, oneshot};

const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const INTERNAL_ERROR: i32 = -32603;
const NOT_FOUND: i32 = -32002;
const CANCELLED: i32 = -32800;

/// Messages waiting to be written before a sender has to wait for the editor to read.
const OUTBOX_BUFFER: usize = 256;

/// The id of a request, as its sender chose it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Id {
    Number(i64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub(crate) fn parse(detail: impl std::fmt::Display) -> Self {
        Self::new(PARSE_ERROR, format!("Parse error: {detail}"))
    }

    pub(crate) fn invalid_request(detail: impl std::fmt::Display) -> Self {
        Self::new(INVALID_REQUEST, format!("Invalid request: {detail}"))
    }

    pub(crate) fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("Method not found: {method}"))
    }

    pub(crate) fn invalid_params(detail: impl std::fmt::Display) -> Self {
        Self::new(INVALID_PARAMS, format!("Invalid params: {detail}"))
    }

    /// A failure the user should read as it is, such as what the model endpoint answered.
    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }

    /// Something the user asked for that cannot be done as asked. `reason` in the data tells an
    /// editor the cases apart; the message is for the user.
    pub(crate) fn refused(reason: &str, message: impl Into<String>) -> Self {
        Self {
            data: Some(json!({ "reason": reason })),
            ..Self::new(INVALID_PARAMS, message)
        }
    }

    /// The reason of [`Self::refused`].
    pub(crate) fn reason(&self) -> Option<&str> {
        self.data.as_ref()?.get("reason")?.as_str()
    }

    /// The answer to a request the editor called off with `$/cancel_request`.
    pub(crate) fn cancelled() -> Self {
        Self {
            data: Some(json!({ "reason": "cancelled" })),
            ..Self::new(CANCELLED, "Cancelled.")
        }
    }

    /// Adds a field to the data of the error.
    pub(crate) fn with(mut self, field: &str, value: Value) -> Self {
        self.data.get_or_insert_with(|| json!({}))[field] = value;
        self
    }

    pub(crate) fn unknown_session(session: &str) -> Self {
        Self {
            data: Some(json!({ "sessionId": session })),
            ..Self::new(NOT_FOUND, "Resource not found: no such session")
        }
    }

    /// Why the saved conversation `session` cannot be opened or removed. `reason` in the data
    /// tells an editor the cases apart without reading the message.
    pub(crate) fn saved_session(session: &str, error: &SessionError) -> Self {
        let (code, reason) = match error {
            SessionError::NotFound => return Self::unknown_session(session),
            SessionError::InvalidId => return Self::invalid_params(error),
            SessionError::OtherWorkspace(_) => (INVALID_PARAMS, "other_project"),
            SessionError::InUse => (INVALID_REQUEST, "in_use"),
            SessionError::Damaged { .. } => (INTERNAL_ERROR, "damaged"),
            SessionError::Read { .. } | SessionError::Write { .. } => (INTERNAL_ERROR, "storage"),
        };
        Self {
            data: Some(json!({ "sessionId": session, "reason": reason })),
            ..Self::new(code, error.to_string())
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Incoming {
    Request {
        id: Id,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: Id,
        outcome: Result<Value, RpcError>,
    },
}

/// Reads one message. A message that is none comes back as the error to answer it with,
/// together with its id where it had a usable one.
pub(crate) fn parse(line: &[u8]) -> Result<Incoming, (Option<Id>, RpcError)> {
    let message: Value =
        serde_json::from_slice(line).map_err(|error| (None, RpcError::parse(error)))?;
    let Value::Object(mut message) = message else {
        let error = RpcError::invalid_request("a message is one JSON object");
        return Err((None, error));
    };
    // Taken for a notification, a request with an unusable id would never be answered.
    let id = match message.remove("id") {
        None | Some(Value::Null) => None,
        Some(id) => Some(serde_json::from_value::<Id>(id).map_err(|_| {
            let error = RpcError::invalid_request("`id` is neither a number nor a string");
            (None, error)
        })?),
    };
    let params = message.remove("params").unwrap_or(Value::Null);
    match (message.remove("method"), id) {
        (Some(Value::String(method)), Some(id)) => Ok(Incoming::Request { id, method, params }),
        (Some(Value::String(method)), None) => Ok(Incoming::Notification { method, params }),
        (Some(_), id) => Err((id, RpcError::invalid_request("`method` is not a string"))),
        (None, Some(id)) => response(id, &mut message),
        (None, None) => Err((
            None,
            RpcError::invalid_request("neither a method nor an id"),
        )),
    }
}

fn response(
    id: Id,
    message: &mut serde_json::Map<String, Value>,
) -> Result<Incoming, (Option<Id>, RpcError)> {
    let error = message.remove("error").filter(|error| !error.is_null());
    let outcome = match (error, message.remove("result")) {
        (Some(error), _) => Err(serde_json::from_value(error)
            .unwrap_or_else(|_| RpcError::failed("the editor answered with an unreadable error"))),
        (None, Some(result)) => Ok(result),
        (None, None) => {
            let error = RpcError::invalid_request("a response has a result or an error");
            return Err((Some(id), error));
        }
    };
    Ok(Incoming::Response { id, outcome })
}

type Answer = oneshot::Sender<Result<Value, RpcError>>;

#[derive(Default)]
struct Asked {
    last: i64,
    waiting: HashMap<i64, Answer>,
}

/// Everything this side sends: responses, notifications and its own requests to the editor.
#[derive(Clone)]
pub(crate) struct Outbox {
    lines: mpsc::Sender<String>,
    asked: Arc<Mutex<Asked>>,
}

impl Outbox {
    /// The outbox and the lines it produces, for [`crate::wire::write_lines`].
    pub(crate) fn new() -> (Self, mpsc::Receiver<String>) {
        let (lines, written) = mpsc::channel(OUTBOX_BUFFER);
        let outbox = Self {
            lines,
            asked: Arc::default(),
        };
        (outbox, written)
    }

    fn asked(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An editor that has gone away is not an error here: the read loop notices and ends.
    async fn send(&self, message: Value) {
        let _ = self.lines.send(message.to_string()).await;
    }

    pub(crate) async fn notify(&self, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let line = message.to_string();
        // A notification can be left out, unlike a response; its sender keeps it small.
        if line.len() > MAX_MESSAGE_BYTES {
            tracing::warn!(
                method,
                bytes = line.len(),
                "notification too large, not sent"
            );
            return;
        }
        let _ = self.lines.send(line).await;
    }

    pub(crate) async fn respond(&self, id: &Id, outcome: Result<Value, RpcError>) {
        let line = answer(id, outcome).to_string();
        if line.len() > MAX_MESSAGE_BYTES {
            let error = RpcError::failed("the answer is larger than a message may be");
            return self.send(answer(id, Err(error))).await;
        }
        let _ = self.lines.send(line).await;
    }

    /// Asks the editor and waits for its answer. Dropping the returned future, as a cancelled
    /// turn does, forgets the question; an answer that still arrives is ignored.
    pub(crate) async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let (answer, answered) = oneshot::channel();
        let id = {
            let mut asked = self.asked();
            asked.last += 1;
            let id = asked.last;
            asked.waiting.insert(id, answer);
            id
        };
        let _forget = Forget { outbox: self, id };
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        let gone = |_| RpcError::failed("the editor closed the connection");
        answered.await.map_err(gone)?
    }

    /// Hands the editor's answer to whoever asked.
    pub(crate) fn resolve(&self, id: &Id, outcome: Result<Value, RpcError>) {
        let Id::Number(id) = id else { return };
        if let Some(answer) = self.asked().waiting.remove(id) {
            let _ = answer.send(outcome);
        }
    }

    /// Ends every open question once the editor can no longer answer.
    pub(crate) fn close(&self) {
        self.asked().waiting.clear();
    }
}

struct Forget<'a> {
    outbox: &'a Outbox,
    id: i64,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.outbox.asked().waiting.remove(&self.id);
    }
}

fn answer(id: &Id, outcome: Result<Value, RpcError>) -> Value {
    match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    }
}

/// The answer to a message that had no usable id.
pub(crate) fn unaddressed(error: &RpcError) -> Value {
    json!({ "jsonrpc": "2.0", "id": null, "error": error })
}

impl Outbox {
    /// Answers `message`, which could not be read as a request.
    pub(crate) async fn reject(&self, id: Option<Id>, error: RpcError) {
        match id {
            Some(id) => self.respond(&id, Err(error)).await,
            None => self.send(unaddressed(&error)).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(message: &str) -> Result<Incoming, (Option<Id>, RpcError)> {
        parse(message.as_bytes())
    }

    #[test]
    fn requests_notifications_and_responses_are_told_apart() {
        let request = read(r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{"a":1}}"#);
        let notification = read(r#"{"jsonrpc":"2.0","method":"session/cancel"}"#);
        let result = read(r#"{"jsonrpc":"2.0","id":"x","result":{"ok":true}}"#);
        let error = read(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"no"}}"#);

        assert_eq!(
            request.unwrap(),
            Incoming::Request {
                id: Id::Number(7),
                method: "initialize".into(),
                params: json!({ "a": 1 }),
            }
        );
        assert_eq!(
            notification.unwrap(),
            Incoming::Notification {
                method: "session/cancel".into(),
                params: Value::Null,
            }
        );
        assert_eq!(
            result.unwrap(),
            Incoming::Response {
                id: Id::Text("x".into()),
                outcome: Ok(json!({ "ok": true })),
            }
        );
        let Incoming::Response { outcome, .. } = error.unwrap() else {
            panic!("expected a response");
        };
        assert_eq!(outcome.unwrap_err().code, METHOD_NOT_FOUND);
    }

    #[test]
    fn what_is_no_message_is_answered_with_the_matching_error() {
        // (message, code, id it is answered under)
        let cases = [
            ("{not json", PARSE_ERROR, None),
            ("[]", INVALID_REQUEST, None),
            ("\"text\"", INVALID_REQUEST, None),
            ("{}", INVALID_REQUEST, None),
            (
                r#"{"id":3,"method":5}"#,
                INVALID_REQUEST,
                Some(Id::Number(3)),
            ),
            (r#"{"id":4}"#, INVALID_REQUEST, Some(Id::Number(4))),
        ];
        for (message, code, id) in cases {
            let (answered, error) = read(message).unwrap_err();
            assert_eq!((error.code, answered), (code, id), "{message}");
        }
    }

    #[tokio::test]
    async fn a_request_gets_the_answer_with_its_id_and_a_dropped_one_is_forgotten() {
        let (outbox, mut written) = Outbox::new();
        let asking = {
            let outbox = outbox.clone();
            tokio::spawn(async move {
                outbox
                    .request("session/request_permission", json!({}))
                    .await
            })
        };
        let sent: Value = serde_json::from_str(&written.recv().await.unwrap()).unwrap();
        assert_eq!(sent["method"], "session/request_permission");

        outbox.resolve(
            &Id::Number(sent["id"].as_i64().unwrap()),
            Ok(json!({ "ok": 1 })),
        );
        assert_eq!(asking.await.unwrap().unwrap(), json!({ "ok": 1 }));

        let mut abandoned = Box::pin(outbox.request("elicitation/create", json!({})));
        assert!(polled_once(&mut abandoned).await.is_none());
        assert_eq!(outbox.asked().waiting.len(), 1);
        drop(abandoned);
        assert_eq!(outbox.asked().waiting.len(), 0);
    }

    /// Polls `future` once.
    async fn polled_once<F: std::future::Future + Unpin>(future: &mut F) -> Option<F::Output> {
        tokio::select! {
            biased;
            output = future => Some(output),
            () = std::future::ready(()) => None,
        }
    }

    #[tokio::test]
    async fn an_answer_that_is_too_large_becomes_an_error_the_editor_can_read() {
        let (outbox, mut written) = Outbox::new();
        let huge = "x".repeat(MAX_MESSAGE_BYTES);

        outbox
            .respond(&Id::Number(1), Ok(json!({ "text": huge })))
            .await;
        outbox
            .notify("session/update", json!({ "text": huge }))
            .await;
        outbox.notify("session/update", json!({})).await;

        let answer: Value = serde_json::from_str(&written.recv().await.unwrap()).unwrap();
        assert_eq!(answer["error"]["code"], INTERNAL_ERROR);
        let next: Value = serde_json::from_str(&written.recv().await.unwrap()).unwrap();
        assert_eq!(next["params"], json!({}));
    }
}
