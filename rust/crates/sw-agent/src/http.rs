//! Plain HTTP over the standard library, with an answer that can be read while it is still coming
//! (a streamed chat answer). No TLS: `https://` addresses are refused with a sentence.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// How long to wait for a server to accept the connection.
const CONNECT: Duration = Duration::from_secs(2);

/// `http://host[:port][/prefix]` as (`host[:port]`, `/prefix` or nothing).
pub fn split(base: &str) -> Result<(String, String), String> {
    let base = base.trim();
    if base.starts_with("https://") {
        return Err("https:// addresses are not built yet; only http:// works for now".into());
    }
    let rest = base.strip_prefix("http://").ok_or("the address must start with http://")?.trim_end_matches('/');
    let (host, prefix) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    let name = host.rsplit_once(':').map_or(host, |(name, port)| if port.parse::<u16>().is_ok() { name } else { host });
    if name.is_empty() || host.chars().any(|c| c.is_whitespace() || c == '@') || prefix.chars().any(|c| c.is_whitespace() || c == '?' || c == '#') {
        return Err("the address must look like http://host:port/v1".into());
    }
    Ok((host.to_string(), prefix.to_string()))
}

enum Left {
    Chunked { left: usize, first: bool, done: bool },
    Length(usize),
    UntilClose,
}

/// An answer whose body is read as it arrives.
pub struct Answer {
    pub status: u16,
    /// The `Content-Type`, lower case.
    pub kind: String,
    stream: BufReader<TcpStream>,
    left: Left,
}

fn broken(why: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string())
}

impl Read for Answer {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match &mut self.left {
            Left::UntilClose => self.stream.read(buf),
            Left::Length(left) => {
                let want = buf.len().min(*left);
                if want == 0 {
                    return Ok(0);
                }
                let n = self.stream.read(&mut buf[..want])?;
                *left -= n;
                Ok(n)
            }
            Left::Chunked { left, first, done } => {
                if *done {
                    return Ok(0);
                }
                if *left == 0 {
                    let mut line = String::new();
                    if !*first {
                        self.stream.read_line(&mut line)?; // the line end after the last chunk's bytes
                        line.clear();
                    }
                    *first = false;
                    if self.stream.read_line(&mut line)? == 0 {
                        return Err(broken("the connection closed in the middle of the answer"));
                    }
                    let size = line.trim().split(';').next().unwrap_or_default();
                    *left = usize::from_str_radix(size, 16).map_err(|_| broken("the answer's chunks are malformed"))?;
                    if *left == 0 {
                        *done = true;
                        return Ok(0);
                    }
                }
                let want = buf.len().min(*left);
                let n = self.stream.read(&mut buf[..want])?;
                if n == 0 {
                    return Err(broken("the connection closed in the middle of the answer"));
                }
                *left -= n;
                Ok(n)
            }
        }
    }
}

/// Send one request and give the answer once its head has arrived. `wait` is how long any single
/// read may take (a model that is loading can be silent for a long time before its first word).
pub fn send(host: &str, method: &str, path: &str, body: Option<&[u8]>, wait: Duration) -> Result<Answer, String> {
    let address = if host.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) { host.to_string() } else { format!("{host}:80") };
    let found = address.to_socket_addrs().map_err(|_| format!("cannot find {address}"))?;
    let mut stream = None;
    for socket in found {
        if let Ok(open) = TcpStream::connect_timeout(&socket, CONNECT) {
            stream = Some(open);
            break;
        }
    }
    let mut stream = stream.ok_or("nothing is listening there")?;
    stream.set_read_timeout(Some(wait)).ok();
    stream.set_write_timeout(Some(wait)).ok();
    let silent = |_| format!("it did not answer within {} seconds", wait.as_secs());
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, text/event-stream\r\nConnection: close\r\n");
    if let Some(data) = body {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", data.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(body.unwrap_or_default())).map_err(silent)?;

    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).map_err(silent)?;
    let status: u16 = line.split_whitespace().nth(1).and_then(|code| code.parse().ok()).ok_or("the answer was not HTTP")?;
    let (mut left, mut kind) = (Left::UntilClose, String::new());
    loop {
        line.clear();
        if stream.read_line(&mut line).map_err(silent)? == 0 || line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim().to_lowercase();
        match name.trim().to_lowercase().as_str() {
            "transfer-encoding" if value.contains("chunked") => left = Left::Chunked { left: 0, first: true, done: false },
            "content-length" if matches!(left, Left::UntilClose) => left = Left::Length(value.parse().map_err(|_| "the answer was not HTTP")?),
            "content-type" => kind = value,
            _ => {}
        }
    }
    Ok(Answer { status, kind, stream, left })
}
