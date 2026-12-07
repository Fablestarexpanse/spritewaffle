//! SpriteWaffle's ComfyUI side (port of `spritewaffle/comfy`): workflow templates and a client.
//!
//! The client attaches to a ComfyUI that is already running. It never starts, stops or restarts one,
//! and it never clears ComfyUI's queue: it only adds its own prompt and waits for that prompt.
//! Plain HTTP over the standard library; while a prompt runs it asks `/history` instead of listening
//! on the websocket (the Python client falls back to the same when it has no websocket).

pub mod templates;

use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

pub const DEFAULT_URL: &str = "http://127.0.0.1:8188";
/// Seconds between checks while a prompt waits behind other work in ComfyUI's queue.
const QUEUE_POLL: Duration = Duration::from_secs(5);
/// How long a prompt may wait in ComfyUI's queue (a long video, the user's own runs) before giving up.
const QUEUED_LIMIT: Duration = Duration::from_secs(12 * 3600);

fn hex(digits: usize) -> String {
    let mut out = String::new();
    while out.len() < digits {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out.truncate(digits);
    out
}

/// `application/x-www-form-urlencoded`, as Python's `urlencode` writes it.
fn form(pairs: &[(&str, &str)]) -> String {
    let encode = |text: &str| -> String {
        text.bytes().map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".to_string(),
            other => format!("%{other:02X}"),
        }).collect()
    };
    pairs.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&")
}

pub struct Client {
    base: String,
    host: String,
    client_id: String,
    timeout: Duration,
    /// How often `/history` is asked while a prompt runs.
    pub poll: Duration,
    object_info: Option<Value>,
}

impl Client {
    /// A client for the ComfyUI at `base` (`http://host:port`). Nothing is asked yet.
    pub fn new(base: &str) -> Result<Client, String> {
        let base = base.trim_end_matches('/').to_string();
        let host = base.strip_prefix("http://").ok_or("only http:// addresses are supported for ComfyUI")?.to_string();
        Ok(Client { base, host, client_id: hex(32), timeout: Duration::from_secs(30), poll: Duration::from_secs(1), object_info: None })
    }

    fn request(&self, path: &str, body: Option<(&str, &[u8])>) -> Result<Vec<u8>, String> {
        let unreachable = |why: String| format!("cannot reach ComfyUI at {}: {why}", self.base);
        let address = if self.host.contains(':') { self.host.clone() } else { format!("{}:80", self.host) };
        let socket = address.to_socket_addrs().ok().and_then(|mut found| found.next()).ok_or_else(|| unreachable(format!("cannot resolve {address}")))?;
        let mut stream = TcpStream::connect_timeout(&socket, self.timeout).map_err(|e| unreachable(e.to_string()))?;
        stream.set_read_timeout(Some(self.timeout)).ok();
        stream.set_write_timeout(Some(self.timeout)).ok();
        let mut head = format!("{} {path} HTTP/1.0\r\nHost: {}\r\n", if body.is_some() { "POST" } else { "GET" }, self.host);
        if let Some((kind, data)) = body {
            head.push_str(&format!("Content-Type: {kind}\r\nContent-Length: {}\r\n", data.len()));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(body.map_or(&[][..], |b| b.1))).map_err(|e| unreachable(e.to_string()))?;
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).map_err(|e| unreachable(e.to_string()))?;
        let split = reply.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| format!("{path}: the answer was not HTTP"))?;
        let status_line = String::from_utf8_lossy(&reply[..split]).lines().next().unwrap_or_default().to_string();
        let code: u16 = status_line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| format!("{path}: the answer was not HTTP"))?;
        let payload = reply.split_off(split + 4);
        if !(200..300).contains(&code) {
            let shown: String = String::from_utf8_lossy(&payload).chars().take(500).collect();
            return Err(format!("{path}: HTTP {code} {shown}"));
        }
        Ok(payload)
    }

    fn json(&self, path: &str, payload: Option<&Value>) -> Result<Value, String> {
        let body = payload.map(|p| p.to_string());
        let reply = self.request(path, body.as_ref().map(|b| ("application/json", b.as_bytes())))?;
        serde_json::from_slice(&reply).map_err(|_| format!("{path}: the answer was not JSON"))
    }

    pub fn system_stats(&self) -> Result<Value, String> {
        self.json("/system_stats", None)
    }

    /// Every node ComfyUI has, asked once.
    pub fn object_info(&mut self) -> Result<&Value, String> {
        if self.object_info.is_none() {
            self.object_info = Some(self.json("/object_info", None)?);
        }
        Ok(self.object_info.as_ref().expect("just set"))
    }

    /// Node classes the workflow needs that this ComfyUI does not have.
    pub fn missing_nodes(&mut self, workflow: &Value) -> Result<Vec<String>, String> {
        let info = self.object_info()?;
        Ok(templates::class_types(workflow).into_iter().filter(|c| info.get(c).is_none()).collect())
    }

    /// POST `/upload/image`. Gives the name to put in a LoadImage input.
    pub fn upload_image(&self, path: &Path) -> Result<String, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("image.png").replace('"', "");
        let boundary = hex(32);
        let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"sw_{}_{name}\"\r\nContent-Type: image/png\r\n\r\n", hex(8)).into_bytes();
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n--{boundary}--\r\n").as_bytes());
        let reply = self.request("/upload/image", Some((&format!("multipart/form-data; boundary={boundary}"), &body)))?;
        let reply: Value = serde_json::from_slice(&reply).map_err(|_| "/upload/image: the answer was not JSON".to_string())?;
        let name = reply["name"].as_str().ok_or("/upload/image: the answer has no name")?;
        Ok(match reply["subfolder"].as_str().filter(|s| !s.is_empty()) {
            Some(folder) => format!("{folder}/{name}"),
            None => name.to_string(),
        })
    }

    /// Add `workflow` to ComfyUI's queue. Refuses first when ComfyUI lacks a node the workflow uses.
    pub fn queue(&mut self, workflow: &Value) -> Result<String, String> {
        let missing = self.missing_nodes(workflow)?;
        if !missing.is_empty() {
            return Err(format!("ComfyUI lacks nodes: {}", missing.join(", ")));
        }
        let reply = self.json("/prompt", Some(&json!({"prompt": workflow, "client_id": self.client_id})))?;
        if reply["node_errors"].as_object().is_some_and(|e| !e.is_empty()) {
            return Err(format!("node errors: {}", reply["node_errors"]));
        }
        reply["prompt_id"].as_str().map(str::to_string).ok_or_else(|| "/prompt: the answer has no prompt_id".to_string())
    }

    pub fn history(&self, prompt_id: &str) -> Result<Option<Value>, String> {
        Ok(self.json(&format!("/history/{prompt_id}"), None)?.get(prompt_id).cloned())
    }

    /// Wait until the prompt is no longer pending in ComfyUI's queue (it runs, or it finished).
    fn wait_started(&self, prompt_id: &str) -> Result<(), String> {
        let end = Instant::now() + QUEUED_LIMIT;
        while Instant::now() < end {
            let Ok(queue) = self.json("/queue", None) else { return Ok(()) }; // no /queue (a stand-in, a proxy): do not wait
            let pending = queue["queue_pending"].as_array().is_some_and(|list| list.iter().any(|p| p.get(1).and_then(Value::as_str) == Some(prompt_id)));
            if !pending {
                return Ok(());
            }
            std::thread::sleep(QUEUE_POLL.min(self.poll * 5));
        }
        Err(format!("prompt {prompt_id} still queued after 12 h"))
    }

    /// Block until the prompt finishes; gives its history entry. The timeout counts from when ComfyUI
    /// starts the prompt: time spent waiting behind other work does not count.
    pub fn wait(&self, prompt_id: &str, timeout: Duration) -> Result<Value, String> {
        self.wait_started(prompt_id)?;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(entry) = self.history(prompt_id)? {
                let status = &entry["status"];
                if status["status_str"] == "error" {
                    return Err(format!("prompt {prompt_id} failed: {}", status["messages"]));
                }
                if status["completed"].as_bool().unwrap_or(true) {
                    return Ok(entry);
                }
            }
            std::thread::sleep(self.poll);
        }
        Err(format!("prompt {prompt_id} timed out"))
    }

    /// GET `/view` for every file the node (or, with `None`, every node) produced, into `folder`.
    pub fn download_outputs(&self, entry: &Value, node: Option<&str>, folder: &Path) -> Result<Vec<PathBuf>, String> {
        std::fs::create_dir_all(folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
        let outputs = entry["outputs"].as_object().cloned().unwrap_or_default();
        let nodes: Vec<String> = node.map_or_else(|| outputs.keys().cloned().collect(), |n| vec![n.to_string()]);
        let mut files = Vec::new();
        for id in &nodes {
            for items in outputs.get(id).and_then(Value::as_object).into_iter().flat_map(|o| o.values()).filter_map(Value::as_array) {
                for item in items {
                    let Some(name) = item["filename"].as_str() else { continue };
                    // a file name from ComfyUI is only ever written inside `folder`
                    let plain = Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| *n == name).ok_or_else(|| format!("ComfyUI named an output {name}; that is not a plain file name"))?;
                    let query = form(&[("filename", name), ("subfolder", item["subfolder"].as_str().unwrap_or("")), ("type", item["type"].as_str().unwrap_or("output"))]);
                    let path = folder.join(plain);
                    std::fs::write(&path, self.request(&format!("/view?{query}"), None)?).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                    files.push(path);
                }
            }
        }
        if files.is_empty() {
            return Err(format!("no output files on node {}", node.unwrap_or("None")));
        }
        Ok(files)
    }

    /// Upload the file parameters, place the values, queue, wait, download into `out`. Gives the
    /// provenance the Python client gives: slot, prompt id, the values as passed in, the files.
    pub fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path, templates_dir: &Path, timeout: Duration) -> Result<Value, String> {
        let (workflow, mapping) = templates::load(slot, templates_dir)?;
        let mut placed = values.clone();
        for name in templates::IMAGE_PARAMS {
            let uploaded = match placed.get(name) {
                None | Some(Value::Null) => continue,
                Some(Value::Array(list)) => Value::Array(list.iter().map(|p| self.upload_image(Path::new(p.as_str().unwrap_or_default())).map(Value::from)).collect::<Result<_, _>>()?),
                Some(one) => Value::from(self.upload_image(Path::new(one.as_str().unwrap_or_default()))?),
            };
            placed.insert(name.to_string(), uploaded);
        }
        let prompt_id = self.queue(&templates::inject(&workflow, &mapping, &placed)?)?;
        let entry = self.wait(&prompt_id, timeout)?;
        let output_node = match &mapping["output_node"] {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let files = self.download_outputs(&entry, Some(&output_node), out)?;
        Ok(json!({"slot": slot, "prompt_id": prompt_id, "values": values, "files": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>()}))
    }
}
