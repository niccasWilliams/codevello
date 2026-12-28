//! A scripted HTTP server for exercising the providers without a network.

use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::io::{Error, ErrorKind};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A request as the server received it; header names are lower-cased.
#[derive(Clone)]
pub(crate) struct Received {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Value,
}

#[derive(Clone)]
pub(crate) struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    chunks: Vec<Vec<u8>>,
    /// Accept the request but never answer it.
    silent: bool,
    /// Leave the connection open after the last chunk.
    open_ended: bool,
}

impl Reply {
    pub(crate) fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        let headers = vec![("content-type".to_owned(), content_type.to_owned())];
        Self {
            status,
            headers,
            chunks: vec![body.into()],
            silent: false,
            open_ended: false,
        }
    }

    pub(crate) fn json(status: u16, body: &Value) -> Self {
        Self::new(status, "application/json", body.to_string())
    }

    /// An event stream with one `data:` event per item, each written on its own.
    pub(crate) fn sse<T: ToString>(events: impl IntoIterator<Item = T>) -> Self {
        let events = events
            .into_iter()
            .map(|event| format!("data: {}\n\n", event.to_string()));
        let chunks = events.map(String::into_bytes).collect();
        Self {
            chunks,
            ..Self::new(200, "text/event-stream", "")
        }
    }

    pub(crate) fn silent() -> Self {
        Self {
            silent: true,
            ..Self::new(200, "text/plain", "")
        }
    }

    pub(crate) fn open_ended(self) -> Self {
        Self {
            open_ended: true,
            ..self
        }
    }

    pub(crate) fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
}

pub(crate) struct MockServer {
    pub(crate) url: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl MockServer {
    /// Answers each request with the next reply; a request beyond the script gets a 599.
    pub(crate) async fn start(replies: impl IntoIterator<Item = Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&received);
        let mut replies: VecDeque<Reply> = replies.into_iter().collect();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let reply = replies
                    .pop_front()
                    .unwrap_or_else(|| Reply::new(599, "text/plain", ""));
                // A client that hangs up early is part of some tests, not a failure.
                tokio::spawn(serve(socket, reply, Arc::clone(&log)));
            }
        });
        Self { url, received }
    }

    /// The address of a port nothing listens on.
    pub(crate) async fn unreachable() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    }

    pub(crate) fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

async fn serve(
    mut socket: TcpStream,
    reply: Reply,
    log: Arc<Mutex<Vec<Received>>>,
) -> std::io::Result<()> {
    let request = read_request(&mut socket).await?;
    log.lock().unwrap().push(request);
    if reply.silent {
        std::future::pending::<()>().await;
    }
    let mut head = format!(
        "HTTP/1.1 {} Scripted\r\nconnection: close\r\n",
        reply.status
    );
    for (name, value) in &reply.headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    socket.write_all(format!("{head}\r\n").as_bytes()).await?;
    for chunk in &reply.chunks {
        socket.write_all(chunk).await?;
        socket.flush().await?;
        tokio::task::yield_now().await;
    }
    if reply.open_ended {
        std::future::pending::<()>().await;
    }
    socket.shutdown().await
}

async fn read_request(socket: &mut TcpStream) -> std::io::Result<Received> {
    let mut raw = Vec::new();
    let head_end = loop {
        if let Some(at) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        read_more(socket, &mut raw).await?;
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut request_line = lines.next().unwrap_or_default().split(' ');
    let method = request_line.next().unwrap_or_default().to_owned();
    let target = request_line.next().unwrap_or_default().to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    while raw.len() < head_end + length {
        read_more(socket, &mut raw).await?;
    }
    let body = serde_json::from_slice(&raw[head_end..]).unwrap_or(Value::Null);
    Ok(Received {
        method,
        target,
        headers,
        body,
    })
}

async fn read_more(socket: &mut TcpStream, raw: &mut Vec<u8>) -> std::io::Result<()> {
    match socket.read_buf(raw).await? {
        0 => Err(Error::from(ErrorKind::UnexpectedEof)),
        _ => Ok(()),
    }
}
