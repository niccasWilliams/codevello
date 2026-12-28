//! An HTTP server for tests that answers what it is told to.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A scripted HTTP server: answers each request with the next raw reply
/// (sent in the given parts) and returns the requests it received.
pub async fn serve(replies: Vec<Vec<String>>) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let requests = tokio::spawn(async move {
        let mut requests = Vec::new();
        for parts in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = String::new();
            while !is_complete(&request) {
                let mut chunk = [0u8; 4096];
                let read = socket.read(&mut chunk).await.unwrap();
                request.push_str(std::str::from_utf8(&chunk[..read]).unwrap());
            }
            requests.push(request);
            for part in parts {
                socket.write_all(part.as_bytes()).await.unwrap();
                socket.flush().await.unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        requests
    });
    (url, requests)
}

fn is_complete(request: &str) -> bool {
    let Some((head, body)) = request.split_once("\r\n\r\n") else {
        return false;
    };
    let announced = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse::<usize>().unwrap())
    });
    body.len() >= announced.unwrap_or(0)
}

pub fn reply(status: &str, headers: &str, body: &str) -> Vec<String> {
    vec![format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )]
}

pub fn json_reply(headers: &str, body: &str) -> Vec<String> {
    reply(
        "200 OK",
        &format!("Content-Type: application/json\r\n{headers}"),
        body,
    )
}
