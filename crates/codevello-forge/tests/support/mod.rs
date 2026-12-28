//! A small GitLab on 127.0.0.1 that answers what a test tells it to and records every request.
//! Also used by the tests of `codevello-acp`.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

/// Joined here, so that no scanner takes it for a real one.
pub fn token() -> String {
    ["glp", "at-invented0token0for0tests"].concat()
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Path and query, as they were sent.
    pub target: String,
    /// Names in lower case.
    pub headers: HashMap<String, String>,
    pub body: Value,
}

impl Request {
    /// Method and path below `/api/v4`, without the query.
    pub fn what(&self) -> String {
        let path = self.target.split('?').next().unwrap();
        let path = path.split_once("/api/v4").map_or(path, |(_, path)| path);
        format!("{} {path}", self.method)
    }

    pub fn asks(&self, query: &str) -> bool {
        let sent = self.target.split_once('?').map_or("", |(_, query)| query);
        sent.split('&').any(|one| one == query)
    }
}

pub enum Answer {
    Json(u16, Value),
    /// Status, headers and body.
    Raw(u16, Vec<(&'static str, String)>, Vec<u8>),
    /// The connection closes without an answer.
    Silence,
}

pub fn ok(value: Value) -> Answer {
    Answer::Json(200, value)
}

pub fn not_found() -> Answer {
    Answer::Json(404, json!({ "message": "404 Not found" }))
}

type Script = Box<dyn FnMut(&Request) -> Answer + Send>;

pub struct Fake {
    port: u16,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    pub fn start(script: impl FnMut(&Request) -> Answer + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
        let script: Arc<Mutex<Script>> = Arc::new(Mutex::new(Box::new(script)));
        let seen = requests.clone();
        // Ends with the test process.
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (seen, script) = (seen.clone(), script.clone());
                thread::spawn(move || serve(stream, &seen, &script));
            }
        });
        Self { port, requests }
    }

    pub fn host(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.host())
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// Everything that was asked to change something, in order.
    pub fn changes(&self) -> Vec<String> {
        let requests = self.requests().into_iter();
        let changes = requests.filter(|request| request.method != "GET");
        changes.map(|request| request.what()).collect()
    }

    pub fn count(&self, what: &str) -> usize {
        let requests = self.requests().into_iter();
        requests.filter(|request| request.what() == what).count()
    }
}

fn read(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next()?.to_owned(), parts.next()?.to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers.get("content-length");
    let length = length.and_then(|length| length.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        target,
        headers,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    })
}

fn serve(mut stream: TcpStream, seen: &Mutex<Vec<Request>>, script: &Mutex<Script>) {
    let Some(request) = read(&stream) else { return };
    seen.lock().unwrap().push(request.clone());
    let answer = script.lock().unwrap()(&request);
    let (status, headers, body) = match answer {
        Answer::Json(status, value) => {
            let json = ("content-type", "application/json".to_owned());
            (status, vec![json], value.to_string().into_bytes())
        }
        Answer::Raw(status, headers, body) => (status, headers, body),
        Answer::Silence => return,
    };
    let mut head = format!("HTTP/1.1 {status} X\r\nconnection: close\r\n");
    if status != 204 && status != 304 {
        let _ = write!(head, "content-length: {}\r\n", body.len());
    }
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    let _ = stream.write_all(format!("{head}\r\n").as_bytes());
    let _ = stream.write_all(&body);
}
