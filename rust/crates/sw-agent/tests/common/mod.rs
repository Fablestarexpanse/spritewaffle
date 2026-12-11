//! A stand-in model server for the tests: it answers the paths a test gives it and keeps what it was
//! sent. No LM Studio and no model are needed.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sw_agent::Provider;

/// How the stand-in answers one path.
#[derive(Clone)]
pub struct Route {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
    /// `Some(n)`: chunked, `n` bytes a chunk. `None`: a `Content-Length` answer.
    pub chunks: Option<usize>,
    /// Close the connection after this many body bytes, without ending the answer properly.
    pub cut: Option<usize>,
}

pub fn json_route(status: u16, body: Value) -> Route {
    Route { status, kind: "application/json", body: body.to_string().into_bytes(), chunks: None, cut: None }
}

/// A streamed answer: one `data:` line per event, then `[DONE]`.
pub fn stream_route(events: &[Value], done: bool, chunk: usize) -> Route {
    let mut body = String::new();
    for e in events {
        body.push_str(&format!("data: {e}\n\n"));
    }
    if done {
        body.push_str("data: [DONE]\n\n");
    }
    Route { status: 200, kind: "text/event-stream; charset=utf-8", body: body.into_bytes(), chunks: Some(chunk), cut: None }
}

pub type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Answers on a free port until the test ends. Gives the provider and what the server was sent
/// (request line, body). A path given more than once answers in that order; its last answer repeats.
pub fn stand_in(routes: Vec<(&'static str, Route)>) -> (Provider, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let provider = Provider { name: "Stand-in".into(), base: format!("http://{}/v1", listener.local_addr().unwrap()) };
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let mut answers: HashMap<&'static str, Vec<Route>> = HashMap::new();
    for (path, route) in routes {
        answers.entry(path).or_default().push(route);
    }
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
            let (head_end, length) = loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                raw.extend_from_slice(&buf[..n]);
                if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
                    let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                    break (at + 4, length);
                }
                if n == 0 {
                    break (raw.len(), 0);
                }
            };
            while raw.len() < head_end + length {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
            let line = head.lines().next().unwrap_or_default().to_string();
            let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
            record.lock().unwrap().push((line, String::from_utf8_lossy(&raw[head_end..]).to_string()));
            let Some(left) = answers.get_mut(path.as_str()) else {
                stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found").ok();
                continue;
            };
            let route = if left.len() > 1 { left.remove(0) } else { left[0].clone() };
            let body = &route.body[..route.cut.unwrap_or(route.body.len()).min(route.body.len())];
            let mut out = format!("HTTP/1.1 {} X\r\nContent-Type: {}\r\n", route.status, route.kind).into_bytes();
            match route.chunks {
                None => {
                    out.extend_from_slice(format!("Content-Length: {}\r\n\r\n", route.body.len()).as_bytes());
                    out.extend_from_slice(body);
                }
                Some(size) => {
                    out.extend_from_slice(b"Transfer-Encoding: chunked\r\n\r\n");
                    for piece in body.chunks(size) {
                        out.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
                        out.extend_from_slice(piece);
                        out.extend_from_slice(b"\r\n");
                    }
                    if route.cut.is_none() {
                        out.extend_from_slice(b"0\r\n\r\n");
                    }
                }
            }
            stream.write_all(&out).ok();
        }
    });
    (provider, seen)
}

pub fn delta(d: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": d, "finish_reason": null}]})
}

pub fn finish(why: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": why}]})
}
