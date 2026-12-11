//! The provider client against a stand-in model server: a small server in this test that answers
//! the paths a test gives it and keeps what it was sent. No LM Studio and no model are needed.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sw_agent::settings::Settings;
use sw_agent::{Piece, Provider, ToolCall};

/// How the stand-in answers one path.
#[derive(Clone)]
struct Route {
    status: u16,
    kind: &'static str,
    body: Vec<u8>,
    /// `Some(n)`: chunked, `n` bytes a chunk. `None`: a `Content-Length` answer.
    chunks: Option<usize>,
    /// Close the connection after this many body bytes, without ending the answer properly.
    cut: Option<usize>,
}

fn json_route(status: u16, body: Value) -> Route {
    Route { status, kind: "application/json", body: body.to_string().into_bytes(), chunks: None, cut: None }
}

/// A streamed answer: one `data:` line per event, then `[DONE]`.
fn stream_route(events: &[Value], done: bool, chunk: usize) -> Route {
    let mut body = String::new();
    for e in events {
        body.push_str(&format!("data: {e}\n\n"));
    }
    if done {
        body.push_str("data: [DONE]\n\n");
    }
    Route { status: 200, kind: "text/event-stream; charset=utf-8", body: body.into_bytes(), chunks: Some(chunk), cut: None }
}

type Seen = Arc<Mutex<Vec<(String, String)>>>;

/// Answers on a free port until the test ends. Gives the provider and what the server was sent
/// (request line, body).
fn stand_in(routes: Vec<(&'static str, Route)>) -> (Provider, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let provider = Provider { name: "Stand-in".into(), base: format!("http://{}/v1", listener.local_addr().unwrap()) };
    let seen: Seen = Arc::default();
    let (record, routes) = (seen.clone(), routes.into_iter().collect::<HashMap<_, _>>());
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
            let Some(route) = routes.get(path.as_str()) else {
                stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\n\r\nnot found").ok();
                continue;
            };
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

fn delta(d: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": d, "finish_reason": null}]})
}

fn finish(why: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": why}]})
}

/// Run a chat and keep the pieces as they came: ("text" | "thinking", words).
fn chat(provider: &Provider, tools: &[Value]) -> (Result<sw_agent::Reply, String>, Vec<(&'static str, String)>) {
    let mut pieces = Vec::new();
    let reply = provider.chat("m1", &[json!({"role": "user", "content": "hello"})], tools, &mut |piece| {
        pieces.push(match piece {
            Piece::Text(t) => ("text", t.to_string()),
            Piece::Thinking(t) => ("thinking", t.to_string()),
        });
        true
    });
    (reply, pieces)
}

const OPENAI_LIST: &str = r#"{"object": "list", "data": [{"id": "qwen/qwen3-4b", "object": "model"}, {"id": "google/gemma-3-12b", "object": "model"}, {"id": "text-embedding-nomic", "object": "model"}, {"id": "mystery", "object": "model"}]}"#;

#[test]
fn models_carry_what_lm_studio_says_about_them() {
    let native = json!({"models": [
        {"type": "llm", "key": "qwen/qwen3-4b", "max_context_length": 32768, "loaded_instances": [{"id": "qwen/qwen3-4b", "engine": "llama.cpp", "config": {"context_length": 8192}}],
         "capabilities": {"vision": false, "trained_for_tool_use": true}},
        {"type": "llm", "key": "google/gemma-3-12b", "max_context_length": 131072, "loaded_instances": [],
         "capabilities": {"vision": true, "trained_for_tool_use": false}},
        {"type": "embedding", "key": "text-embedding-nomic", "max_context_length": 2048, "loaded_instances": []},
    ]});
    let (provider, seen) = stand_in(vec![
        ("/v1/models", json_route(200, serde_json::from_str(OPENAI_LIST).unwrap())),
        ("/api/v1/models", json_route(200, native)),
    ]);
    let models = serde_json::to_value(provider.models().unwrap()).unwrap();
    assert_eq!(models, json!([
        {"id": "qwen/qwen3-4b", "tools": true, "vision": false, "context": 32768, "loaded_context": 8192, "loaded": true},
        {"id": "google/gemma-3-12b", "tools": false, "vision": true, "context": 131072, "loaded_context": null, "loaded": false},
        {"id": "mystery", "tools": null, "vision": null, "context": null, "loaded_context": null, "loaded": null},
    ]), "the embedding model cannot chat and is left out; a model the details do not name keeps its unknowns");
    assert_eq!(seen.lock().unwrap().iter().map(|r| r.0.clone()).collect::<Vec<_>>(), ["GET /v1/models HTTP/1.1", "GET /api/v1/models HTTP/1.1"]);
}

#[test]
fn models_read_lm_studios_older_list_too() {
    let older = json!({"object": "list", "data": [
        {"id": "qwen/qwen3-4b", "type": "llm", "state": "not-loaded", "max_context_length": 32768, "capabilities": ["tool_use"]},
        {"id": "google/gemma-3-12b", "type": "vlm", "state": "loaded", "max_context_length": 131072, "loaded_context_length": 4096},
        {"id": "text-embedding-nomic", "type": "embeddings", "state": "not-loaded", "max_context_length": 2048},
    ]});
    let (provider, _) = stand_in(vec![
        ("/v1/models", json_route(200, serde_json::from_str(OPENAI_LIST).unwrap())),
        ("/api/v0/models", json_route(200, older)),
    ]);
    assert_eq!(serde_json::to_value(provider.models().unwrap()).unwrap(), json!([
        {"id": "qwen/qwen3-4b", "tools": true, "vision": false, "context": 32768, "loaded_context": null, "loaded": false},
        {"id": "google/gemma-3-12b", "tools": null, "vision": true, "context": 131072, "loaded_context": 4096, "loaded": true},
        {"id": "mystery", "tools": null, "vision": null, "context": null, "loaded_context": null, "loaded": null},
    ]));
}

#[test]
fn a_server_with_only_the_openai_list_gives_names_and_unknowns() {
    let (provider, _) = stand_in(vec![("/v1/models", json_route(200, json!({"data": [{"id": "llama3.2:3b"}]})))]);
    assert_eq!(serde_json::to_value(provider.models().unwrap()).unwrap(), json!([{"id": "llama3.2:3b", "tools": null, "vision": null, "context": null, "loaded_context": null, "loaded": null}]));
}

#[test]
fn an_answer_is_read_piece_by_piece() {
    // 7 bytes a chunk: every event, and the two-byte "é", is split across chunks
    let events = [
        delta(json!({"role": "assistant", "content": ""})),
        delta(json!({"reasoning_content": "They greet me."})),
        delta(json!({"content": "Hel"})),
        delta(json!({"content": "lo, café"})),
        delta(json!({"content": "!"})),
        finish("stop"),
    ];
    let (provider, seen) = stand_in(vec![("/v1/chat/completions", stream_route(&events, true, 7))]);
    let (reply, pieces) = chat(&provider, &[]);
    let reply = reply.unwrap();
    assert_eq!(pieces, [("thinking", "They greet me.".to_string()), ("text", "Hel".into()), ("text", "lo, café".into()), ("text", "!".into())]);
    assert_eq!((reply.text.as_str(), reply.finish.as_str(), reply.tool_calls.len()), ("Hello, café!", "stop", 0));
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].0, "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(serde_json::from_str::<Value>(&seen[0].1).unwrap(), json!({"model": "m1", "messages": [{"role": "user", "content": "hello"}], "stream": true}),
        "no \"tools\" is sent when there are none: some servers refuse an empty list");
}

#[test]
fn tool_calls_that_arrive_in_pieces_are_put_together() {
    let call = |index: u64, d: Value| delta(json!({"tool_calls": [{"index": index, "id": d["id"], "function": d["function"]}]}));
    let events = [
        call(0, json!({"id": "call_a", "function": {"name": "job", "arguments": ""}})),
        call(0, json!({"function": {"arguments": "{\"job_id\": \"gu"}})),
        call(1, json!({"id": "call_b", "function": {"name": "queue", "arguments": "{}"}})),
        call(0, json!({"function": {"arguments": "ard\"}"}})),
        finish("tool_calls"),
    ];
    let (provider, seen) = stand_in(vec![("/v1/chat/completions", stream_route(&events, true, 64))]);
    let tools = [json!({"type": "function", "function": {"name": "job", "parameters": {"type": "object"}}})];
    let (reply, pieces) = chat(&provider, &tools);
    let reply = reply.unwrap();
    assert!(pieces.is_empty());
    assert_eq!(reply.finish, "tool_calls");
    assert_eq!(reply.tool_calls, [
        ToolCall { id: "call_a".into(), name: "job".into(), arguments: "{\"job_id\": \"guard\"}".into() },
        ToolCall { id: "call_b".into(), name: "queue".into(), arguments: "{}".into() },
    ]);
    assert_eq!(serde_json::from_str::<Value>(&seen.lock().unwrap()[0].1).unwrap()["tools"], json!(tools));
}

#[test]
fn a_server_that_does_not_stream_is_read_whole() {
    let whole = json!({"choices": [{"message": {"role": "assistant", "content": "All at once.",
        "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "queue", "arguments": "{}"}}]}, "finish_reason": "tool_calls"}]});
    let (provider, _) = stand_in(vec![("/v1/chat/completions", json_route(200, whole))]);
    let (reply, pieces) = chat(&provider, &[]);
    let reply = reply.unwrap();
    assert_eq!(pieces, [("text", "All at once.".to_string())]);
    assert_eq!((reply.text.as_str(), reply.finish.as_str()), ("All at once.", "tool_calls"));
    assert_eq!(reply.tool_calls, [ToolCall { id: "c1".into(), name: "queue".into(), arguments: "{}".into() }]);
}

#[test]
fn the_caller_can_stop_an_answer() {
    let events = [delta(json!({"content": "one "})), delta(json!({"content": "two "})), delta(json!({"content": "three"})), finish("stop")];
    let (provider, _) = stand_in(vec![("/v1/chat/completions", stream_route(&events, true, 16))]);
    let mut count = 0;
    let reply = provider.chat("m1", &[], &[], &mut |_| {
        count += 1;
        count < 2
    }).unwrap();
    assert_eq!((reply.text.as_str(), reply.finish.as_str(), count), ("one two ", "stopped", 2));
}

#[test]
fn what_goes_wrong_is_said_in_a_sentence() {
    // the server refuses, in the OpenAI error shape
    let (provider, _) = stand_in(vec![("/v1/chat/completions", json_route(400, json!({"error": {"message": "No models loaded. Please load a model.", "type": "invalid_request_error"}})))]);
    let said = chat(&provider, &[]).0.unwrap_err();
    assert_eq!(said, format!("Stand-in at {}: HTTP 400 No models loaded. Please load a model.", provider.base));

    // an error in the middle of a stream
    let events = [delta(json!({"content": "So"})), json!({"error": {"message": "context length exceeded"}})];
    let (provider, _) = stand_in(vec![("/v1/chat/completions", stream_route(&events, true, 32))]);
    assert_eq!(chat(&provider, &[]).0.unwrap_err(), format!("Stand-in at {}: context length exceeded", provider.base));

    // the stream ends without saying it is finished (the server stopped the model, or went away)
    let mut cut = stream_route(&[delta(json!({"content": "So far"}))], false, 32);
    let (provider, _) = stand_in(vec![("/v1/chat/completions", cut.clone())]);
    assert_eq!(chat(&provider, &[]).0.unwrap_err(), format!("Stand-in at {}: the answer stopped before it was finished", provider.base));
    cut.cut = Some(20);
    let (provider, _) = stand_in(vec![("/v1/chat/completions", cut)]);
    assert!(chat(&provider, &[]).0.unwrap_err().contains("closed in the middle of the answer"));

    // a finish without [DONE] is a whole answer
    let (provider, _) = stand_in(vec![("/v1/chat/completions", stream_route(&[delta(json!({"content": "Done"})), finish("length")], false, 32))]);
    assert_eq!(chat(&provider, &[]).0.unwrap().finish, "length");

    // nothing there
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let nobody = Provider { name: "Nobody".into(), base: format!("http://{free}/v1") };
    assert_eq!(nobody.models().unwrap_err(), format!("Nobody at http://{free}/v1: nothing is listening there"));
    assert_eq!(nobody.chat("m", &[], &[], &mut |_| true).unwrap_err(), format!("Nobody at http://{free}/v1: nothing is listening there"));

    // a list that is not a list
    let (provider, _) = stand_in(vec![("/v1/models", json_route(200, json!({"models": []})))]);
    assert!(provider.models().unwrap_err().ends_with("its model list has no \"data\""));

    // https is not built
    let remote = Provider { name: "OpenRouter".into(), base: "https://openrouter.ai/api/v1".into() };
    assert_eq!(remote.models().unwrap_err(), "OpenRouter at https://openrouter.ai/api/v1: https:// addresses are not built yet; only http:// works for now");
}

#[test]
fn local_means_this_machine() {
    let at = |base: &str| Provider { name: "p".into(), base: base.into() }.local();
    assert!(at("http://127.0.0.1:1234/v1") && at("http://localhost:11434/v1") && at("http://[::1]:8080/v1") && at("http://127.0.0.2/v1"));
    assert!(!at("http://192.168.1.20:1234/v1") && !at("http://10.0.0.5/v1") && !at("https://openrouter.ai/api/v1") && !at("http://localhost.example.com/v1") && !at("nonsense"));
    assert!(sw_agent::presets().iter().all(Provider::local), "every preset is on this machine");
}

#[test]
fn settings_are_kept_and_refuse_what_cannot_work() {
    let home = std::env::temp_dir().join(format!("sw_agent_settings_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    assert_eq!(Settings::load(&home).unwrap(), Settings::default(), "no file is nothing set up");

    let mut s = Settings::default();
    s.add(" Workstation ", "http://192.168.1.20:1234/v1/").unwrap();
    assert_eq!(s.providers().iter().map(|p| (p.name.as_str(), p.base.as_str())).collect::<Vec<_>>(),
        [("LM Studio", "http://127.0.0.1:1234/v1"), ("Ollama", "http://127.0.0.1:11434/v1"), ("Workstation", "http://192.168.1.20:1234/v1")]);
    for (name, base, why) in [
        ("Workstation", "http://10.0.0.1/v1", "there is already a provider named Workstation"),
        ("LM Studio", "http://10.0.0.1/v1", "there is already a provider named LM Studio"),
        ("", "http://10.0.0.1/v1", "give the provider a name of 1 to 40 characters"),
        ("OpenRouter", "https://openrouter.ai/api/v1", "https:// addresses are not built yet; only http:// works for now"),
        ("X", "10.0.0.1:1234", "the address must start with http://"),
        ("X", "http://", "the address must look like http://host:port/v1"),
        ("X", "http://user@host/v1", "the address must look like http://host:port/v1"),
        ("X", "http://host/v1?key=abc", "the address must look like http://host:port/v1"),
    ] {
        assert_eq!(s.add(name, base).unwrap_err(), why, "{name} {base}");
    }
    assert_eq!(s.choose("Nobody", "m").unwrap_err(), "there is no provider named Nobody");
    assert_eq!(s.choose("Workstation", " ").unwrap_err(), "choose a model");
    s.choose("Workstation", "qwen/qwen3-4b").unwrap();
    s.save(&home).unwrap();
    assert_eq!(Settings::load(&home).unwrap(), s);
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(home.join("agent.json")).unwrap()).unwrap(),
        json!({"providers": [{"name": "Workstation", "base": "http://192.168.1.20:1234/v1"}], "provider": "Workstation", "model": "qwen/qwen3-4b"}));
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1, "no part file is left behind");

    assert_eq!(s.remove("LM Studio").unwrap_err(), "LM Studio is not a provider you added");
    s.remove("Workstation").unwrap();
    assert_eq!((s.added.len(), s.chosen.clone()), (0, None), "the choice goes with its provider");

    // a file that is not settings is refused, not replaced by an empty start
    std::fs::write(home.join("agent.json"), "{\"providers\": 3}").unwrap();
    assert!(Settings::load(&home).unwrap_err().ends_with("is not agent settings; fix or remove it"));
    std::fs::remove_dir_all(&home).unwrap();
}
