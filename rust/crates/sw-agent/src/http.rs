//! HTTP over the standard library, and HTTPS through rustls with the Mozilla roots built in, with an
//! answer that can be read while it is still coming (a streamed chat answer).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// How long to wait for a server to accept the connection.
const CONNECT: Duration = Duration::from_secs(2);

/// Where a server is: over TLS or not, `host[:port]`, and the path its API starts with.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub tls: bool,
    pub host: String,
    /// `/v1`, `/api/v1`, or nothing.
    pub prefix: String,
}

impl Address {
    /// The host's name or IP, without the port and without an IPv6 address's brackets.
    pub fn name(&self) -> &str {
        let host = self.host.as_str();
        let name = host.rsplit_once(':').map_or(host, |(name, port)| if port.parse::<u16>().is_ok() { name } else { host });
        name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).unwrap_or(name)
    }
}

/// `http://host[:port][/prefix]` or `https://...`.
pub fn split(base: &str) -> Result<Address, String> {
    let base = base.trim();
    let (tls, rest) = match (base.strip_prefix("https://"), base.strip_prefix("http://")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return Err("the address must start with http:// or https://".into()),
    };
    let rest = rest.trim_end_matches('/');
    let (host, prefix) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    let name = host.rsplit_once(':').map_or(host, |(name, port)| if port.parse::<u16>().is_ok() { name } else { host });
    if name.is_empty() || host.chars().any(|c| c.is_whitespace() || c == '@') || prefix.chars().any(|c| c.is_whitespace() || c == '?' || c == '#') {
        return Err("the address must look like http://host:port/v1".into());
    }
    Ok(Address { tls, host: host.to_string(), prefix: prefix.to_string() })
}

/// A connection: a plain socket or TLS over one.
trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

/// TLS 1.2 and 1.3 with the ring crypto and the Mozilla roots in webpki-roots: the same on every
/// machine, not whatever the system store holds.
// ring is marked deprecated in rustls 0.23.48 only for lacking post-quantum key exchange; the other
// backend, aws-lc-rs, needs CMake and NASM to build on Windows.
#[allow(deprecated)]
fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("ring does TLS 1.2 and 1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(config)
    }).clone()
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
    stream: BufReader<Box<dyn Conn>>,
    left: Left,
}

fn broken(why: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string())
}

impl Read for Answer {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match &mut self.left {
            // a TLS server may close without saying so first; the answer has still ended
            Left::UntilClose => match self.stream.read(buf) {
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(0),
                read => read,
            },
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

/// Send one request and give the answer once its head has arrived. `key` goes as a bearer token.
/// `wait` is how long any single read may take (a model that is loading can be silent for a long
/// time before its first word).
pub fn send(to: &Address, key: Option<&str>, method: &str, path: &str, body: Option<&[u8]>, wait: Duration) -> Result<Answer, String> {
    if key.is_some_and(|k| k.is_empty() || k.chars().any(|c| c.is_control() || c.is_whitespace())) {
        return Err("the key has a space or a line break in it; save it again".into()); // never sent: it would break the request
    }
    let host = to.host.as_str();
    let port = if to.tls { 443 } else { 80 };
    let address = if host.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) { host.to_string() } else { format!("{host}:{port}") };
    let found = address.to_socket_addrs().map_err(|_| format!("cannot find {address}"))?;
    let mut stream = None;
    for socket in found {
        if let Ok(open) = TcpStream::connect_timeout(&socket, CONNECT) {
            stream = Some(open);
            break;
        }
    }
    let socket = stream.ok_or("nothing is listening there")?;
    socket.set_read_timeout(Some(wait)).ok();
    socket.set_write_timeout(Some(wait)).ok();
    let mut stream: Box<dyn Conn> = if to.tls {
        let name = rustls::pki_types::ServerName::try_from(to.name().to_string()).map_err(|_| format!("{} cannot be checked against a certificate", to.name()))?;
        let conn = rustls::ClientConnection::new(tls_config(), name).map_err(|e| format!("cannot start TLS: {e}"))?;
        Box::new(rustls::StreamOwned::new(conn, socket))
    } else {
        Box::new(socket)
    };
    // a timeout is silence; anything else (a certificate that does not check out, a reset) is said as it is
    let silent = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => format!("it did not answer within {} seconds", wait.as_secs()),
        _ => e.to_string(),
    };
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, text/event-stream\r\nConnection: close\r\n");
    if let Some(key) = key {
        head.push_str(&format!("Authorization: Bearer {key}\r\n"));
    }
    if let Some(data) = body {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", data.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(body.unwrap_or_default())).and_then(|_| stream.flush()).map_err(silent)?;

    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    if stream.read_line(&mut line).map_err(silent)? == 0 {
        return Err("it closed the connection without answering".into());
    }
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
