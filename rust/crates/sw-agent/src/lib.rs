//! SpriteWaffle's in-app agent, first part (docs/PLAN_AGENT.md, step A1): model providers.
//!
//! A provider is a server that speaks the OpenAI-style chat API: LM Studio, Ollama, llama.cpp and
//! the like. This crate asks one which models it has and sends it a conversation, reading the answer
//! as it is written. It attaches to a server that is already running; it never starts or stops one.
//! A provider on another machine (OpenRouter, a server on the network) is used only once the person
//! switched it on, and gets pictures only once they allowed that too (`Provider::usable`, `takes_pictures`).

pub mod http;
pub mod keys;
pub mod settings;
pub mod tools;

use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Map, Value};

/// How long a provider may take to list its models.
const LIST_WAIT: Duration = Duration::from_secs(5);
/// How long a provider may be silent while answering (a model may have to load first).
const ANSWER_WAIT: Duration = Duration::from_secs(300);

/// A model server: a name a person reads and the address of its OpenAI-style API.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Provider {
    pub name: String,
    /// `http://host:port/v1` or `https://...`
    pub base: String,
    /// Switched on by the person. Needed only for a provider on another machine.
    pub on: bool,
    /// The person allowed pictures to go to it. Needed only for a provider on another machine.
    pub pictures: bool,
    /// Sent as a bearer token. Read from Credential Manager when needed; never serialized.
    #[serde(skip)]
    pub key: Option<String>,
}

/// The servers looked for without being asked: the usual local ones on their usual ports.
pub fn presets() -> Vec<Provider> {
    [("LM Studio", "http://127.0.0.1:1234/v1"), ("Ollama", "http://127.0.0.1:11434/v1")]
        .map(|(name, base)| Provider::new(name, base))
        .into()
}

/// One model of a provider. `None` means the provider did not say.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    pub id: String,
    /// Trained to call tools.
    pub tools: Option<bool>,
    /// Takes pictures as input.
    pub vision: Option<bool>,
    /// The longest conversation the model can hold, in tokens.
    pub context: Option<u64>,
    /// The context it is loaded with now, which is what a conversation gets; often far below `context`.
    pub loaded_context: Option<u64>,
    /// In memory now, so the first answer does not wait for it to load.
    pub loaded: Option<bool>,
}

/// A piece of an answer, as it arrives.
pub enum Piece<'a> {
    Text(&'a str),
    /// The model's reasoning before its answer (models that think first send it separately).
    Thinking(&'a str),
}

/// A tool the model asks to have run. `arguments` is the JSON text exactly as the model wrote it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// A whole answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reply {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    /// Why it ended: the provider's `finish_reason` ("stop", "tool_calls", "length"), or "stopped"
    /// when the caller ended it.
    pub finish: String,
}

/// The sentence in an error answer: OpenAI-style `{"error": {"message": ...}}`, or what there is.
fn error_text(body: &[u8]) -> String {
    let raw: String = String::from_utf8_lossy(body).chars().take(400).collect();
    match serde_json::from_slice::<Value>(body) {
        Ok(v) => v["error"]["message"].as_str().or(v["error"].as_str()).or(v["message"].as_str()).map_or(raw, str::to_string),
        Err(_) => raw,
    }
}

impl Provider {
    /// Switched off, no pictures, no key.
    pub fn new(name: &str, base: &str) -> Provider {
        Provider { name: name.into(), base: base.into(), on: false, pictures: false, key: None }
    }

    /// Whether the server is on this machine, so nothing sent to it leaves the machine.
    pub fn local(&self) -> bool {
        let Ok(at) = http::split(&self.base) else { return false };
        let name = at.name();
        name == "localhost" || name == "::1" || name.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
    }

    /// Whether anything may be sent to it: one on this machine always, another only once switched on.
    pub fn usable(&self) -> bool {
        self.local() || self.on
    }

    /// Whether pictures may be sent to it (to a model that sees): one on this machine always, another
    /// only once the person allowed it.
    pub fn takes_pictures(&self) -> bool {
        self.local() || (self.on && self.pictures)
    }

    fn fail(&self, why: impl std::fmt::Display) -> String {
        format!("{} at {}: {why}", self.name, self.base)
    }

    /// An answer that is not a success, in words; a 401 without a key says what to do about it.
    fn refused(&self, status: u16, body: &[u8]) -> String {
        let hint = if status == 401 && self.key.is_none() { ". No key is saved for it: paste yours on the Settings screen" } else { "" };
        format!("HTTP {status} {}{hint}", error_text(body))
    }

    fn get(&self, at: &http::Address, path: &str) -> Result<Value, String> {
        let mut answer = http::send(at, self.key.as_deref(), "GET", path, None, LIST_WAIT)?;
        let mut body = Vec::new();
        answer.read_to_end(&mut body).map_err(|e| e.to_string())?;
        if !(200..300).contains(&answer.status) {
            return Err(self.refused(answer.status, &body));
        }
        serde_json::from_slice(&body).map_err(|_| format!("{path} did not answer with JSON"))
    }

    /// The models that can answer a chat, with what the provider says about each. The list is the
    /// OpenAI-style one; LM Studio's own list, when the server has it, adds the details.
    pub fn models(&self) -> Result<Vec<Model>, String> {
        let at = http::split(&self.base).map_err(|e| self.fail(e))?;
        let listed = self.get(&at, &format!("{}/models", at.prefix)).map_err(|e| self.fail(e))?;
        let ids = listed["data"].as_array().ok_or_else(|| self.fail("its model list has no \"data\""))?;
        // LM Studio: /api/v1/models (0.4 on) or /api/v0/models. Any other server answers 404, and the list
        // itself is all there is (OpenRouter's has the details in it). A server elsewhere is not asked twice more.
        let details: Vec<Value> = self.local().then(|| ["/api/v1/models", "/api/v0/models"].iter()
                .filter_map(|path| self.get(&at, path).ok())
                .find_map(|v| v["models"].as_array().or(v["data"].as_array()).cloned()))
            .flatten()
            .unwrap_or_else(|| ids.clone());
        let has = |list: &Value, what: &str| list.as_array().map(|l| l.iter().any(|x| x == what));
        let mut models = Vec::new();
        for id in ids.iter().filter_map(|m| m["id"].as_str()) {
            let d = details.iter().find(|d| d["key"] == id || d["id"] == id).cloned().unwrap_or(Value::Null);
            let kind = d["type"].as_str().unwrap_or_default();
            if kind.starts_with("embedding") {
                continue; // cannot chat
            }
            let caps = &d["capabilities"];
            models.push(Model {
                id: id.to_string(),
                // LM Studio's capabilities, Ollama's list of them, or OpenRouter's supported parameters and inputs
                tools: caps["trained_for_tool_use"].as_bool().or(has(caps, "tool_use")).or(has(&d["supported_parameters"], "tools")),
                vision: caps["vision"].as_bool().or((!kind.is_empty()).then_some(kind == "vlm")).or(has(&d["architecture"]["input_modalities"], "image")),
                context: d["max_context_length"].as_u64().or(d["context_length"].as_u64()),
                loaded_context: d["loaded_instances"][0]["config"]["context_length"].as_u64().or(d["loaded_context_length"].as_u64()),
                loaded: d["loaded_instances"].as_array().map(|l| !l.is_empty()).or(d["state"].as_str().map(|s| s == "loaded")),
            });
        }
        Ok(models)
    }

    /// Send a conversation to `model` and read the answer as it is written. `messages` and `tools`
    /// are in the OpenAI chat format. Each piece goes to `on`; when `on` gives `false` the answer is
    /// dropped there and what arrived so far comes back with `finish` "stopped".
    pub fn chat(&self, model: &str, messages: &[Value], tools: &[Value], on: &mut dyn FnMut(Piece) -> bool) -> Result<Reply, String> {
        let at = http::split(&self.base).map_err(|e| self.fail(e))?;
        let mut body = Map::new();
        body.insert("model".into(), json!(model));
        body.insert("messages".into(), json!(messages));
        if !tools.is_empty() {
            body.insert("tools".into(), json!(tools));
        }
        body.insert("stream".into(), json!(true));
        let body = Value::Object(body).to_string();
        let mut answer = http::send(&at, self.key.as_deref(), "POST", &format!("{}/chat/completions", at.prefix), Some(body.as_bytes()), ANSWER_WAIT).map_err(|e| self.fail(e))?;
        if !(200..300).contains(&answer.status) {
            let mut said = Vec::new();
            answer.by_ref().take(65536).read_to_end(&mut said).ok();
            return Err(self.fail(self.refused(answer.status, &said)));
        }
        let mut reply = Reply { text: String::new(), tool_calls: Vec::new(), finish: String::new() };
        if !answer.kind.contains("text/event-stream") {
            // a server that does not stream answers with the whole message at once
            let mut said = Vec::new();
            answer.read_to_end(&mut said).map_err(|e| self.fail(e))?;
            let said: Value = serde_json::from_slice(&said).map_err(|_| self.fail("the answer was not JSON"))?;
            let choice = &said["choices"][0];
            reply.text = choice["message"]["content"].as_str().unwrap_or_default().to_string();
            reply.finish = choice["finish_reason"].as_str().unwrap_or("stop").to_string();
            for call in choice["message"]["tool_calls"].as_array().into_iter().flatten() {
                let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
                reply.tool_calls.push(ToolCall { id: text(&call["id"]), name: text(&call["function"]["name"]), arguments: text(&call["function"]["arguments"]) });
            }
            if !reply.text.is_empty() {
                on(Piece::Text(&reply.text));
            }
            return Ok(reply);
        }
        let mut lines = BufReader::new(answer);
        let (mut line, mut ended) = (Vec::new(), false);
        loop {
            line.clear();
            if lines.read_until(b'\n', &mut line).map_err(|e| self.fail(e))? == 0 {
                break;
            }
            let text = String::from_utf8_lossy(&line);
            let Some(data) = text.trim().strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                ended = true;
                break;
            }
            let Ok(event) = serde_json::from_str::<Value>(data) else { continue };
            if !event["error"].is_null() {
                return Err(self.fail(error_text(data.as_bytes())));
            }
            let choice = &event["choices"][0];
            let delta = &choice["delta"];
            let mut go_on = true;
            if let Some(thought) = delta["reasoning_content"].as_str().or(delta["reasoning"].as_str()).filter(|t| !t.is_empty()) {
                go_on &= on(Piece::Thinking(thought));
            }
            if let Some(words) = delta["content"].as_str().filter(|t| !t.is_empty()) {
                reply.text.push_str(words);
                go_on &= on(Piece::Text(words));
            }
            for call in delta["tool_calls"].as_array().into_iter().flatten() {
                // a call arrives in pieces: its id and name once, its arguments a few characters at a time
                let at = call["index"].as_u64().unwrap_or(0) as usize;
                while reply.tool_calls.len() <= at {
                    reply.tool_calls.push(ToolCall { id: String::new(), name: String::new(), arguments: String::new() });
                }
                let whole = &mut reply.tool_calls[at];
                whole.id.push_str(call["id"].as_str().unwrap_or_default());
                whole.name.push_str(call["function"]["name"].as_str().unwrap_or_default());
                whole.arguments.push_str(call["function"]["arguments"].as_str().unwrap_or_default());
            }
            if let Some(why) = choice["finish_reason"].as_str() {
                reply.finish = why.to_string();
            }
            if !go_on {
                reply.finish = "stopped".into();
                return Ok(reply);
            }
        }
        if !ended && reply.finish.is_empty() {
            return Err(self.fail("the answer stopped before it was finished"));
        }
        if reply.finish.is_empty() {
            reply.finish = "stop".into();
        }
        Ok(reply)
    }
}
