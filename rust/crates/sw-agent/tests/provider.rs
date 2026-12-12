//! The provider client against a stand-in model server: a small server in this test that answers
//! the paths a test gives it and keeps what it was sent. No LM Studio and no model are needed.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;

use common::*;
use serde_json::{json, Value};
use sw_agent::settings::Settings;
use sw_agent::{Piece, Provider, ToolCall};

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
    let nobody = Provider::new("Nobody", &format!("http://{free}/v1"));
    assert_eq!(nobody.models().unwrap_err(), format!("Nobody at http://{free}/v1: nothing is listening there"));
    assert_eq!(nobody.chat("m", &[], &[], &mut |_| true).unwrap_err(), format!("Nobody at http://{free}/v1: nothing is listening there"));

    // a list that is not a list
    let (provider, _) = stand_in(vec![("/v1/models", json_route(200, json!({"models": []})))]);
    assert!(provider.models().unwrap_err().ends_with("its model list has no \"data\""));

}

/// One request to a listener that records its head and answers `body`.
fn one_answer(body: Value) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap().to_string();
    let heard = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let (mut raw, mut buf) = (Vec::new(), [0u8; 4096]);
        while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
        }
        let body = body.to_string();
        let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
        String::from_utf8_lossy(&raw).to_string()
    });
    (at, heard)
}

#[test]
fn a_key_goes_as_a_bearer_token_and_https_speaks_tls() {
    // the key goes in the Authorization header, and OpenRouter-style details give the badges
    let list = json!({"data": [
        {"id": "maker/sees-and-calls", "context_length": 131072, "architecture": {"input_modalities": ["text", "image"]}, "supported_parameters": ["tools", "temperature"]},
        {"id": "maker/plain", "context_length": 8192, "architecture": {"input_modalities": ["text"]}, "supported_parameters": ["temperature"]},
    ]});
    let (at, heard) = one_answer(list);
    let mut keyed = Provider::new("Keyed", &format!("http://{at}/v1"));
    keyed.key = Some("sk-or-test-123".into());
    // a local server is also asked for LM Studio's list; this one answers once, so those fail and the list stands
    let models = keyed.models().unwrap();
    let head = heard.join().unwrap();
    assert!(head.starts_with("GET /v1/models HTTP/1.1\r\n") && head.contains("\r\nAuthorization: Bearer sk-or-test-123\r\n"), "{head}");
    assert_eq!(models.iter().map(|m| (m.id.as_str(), m.tools, m.vision, m.context)).collect::<Vec<_>>(),
        [("maker/sees-and-calls", Some(true), Some(true), Some(131072)), ("maker/plain", Some(false), Some(false), Some(8192))]);

    // no key, no header
    let (at, heard) = one_answer(json!({"data": []}));
    Provider::new("Open", &format!("http://{at}/v1")).models().unwrap();
    assert!(!heard.join().unwrap().to_lowercase().contains("authorization"));

    // refused for want of a key: said with what to do; with a key, as the server said it
    let want_key = |key: Option<&str>| {
        let (provider, _) = stand_in(vec![("/v1/chat/completions", json_route(401, json!({"error": {"message": "No cookie auth credentials found"}})))]);
        let provider = Provider { key: key.map(str::to_string), ..provider };
        provider.chat("m", &[], &[], &mut |_| true).unwrap_err()
    };
    assert!(want_key(None).ends_with("HTTP 401 No cookie auth credentials found. No key is saved for it: paste yours on the Settings screen"), "{}", want_key(None));
    assert!(want_key(Some("sk-old")).ends_with("HTTP 401 No cookie auth credentials found"));

    // a key that would break the request is never sent
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut broken = Provider::new("Broken", &format!("http://{}/v1", listener.local_addr().unwrap()));
    broken.key = Some("sk-1\r\nX-Other: 1".into());
    assert!(broken.models().unwrap_err().ends_with("the key has a space or a line break in it; save it again"));
    listener.set_nonblocking(true).unwrap();
    assert!(listener.accept().is_err(), "nothing was sent: not even a connection");

    // https:// speaks TLS: to a server that answers plain HTTP it fails in the handshake and sends no request
    let (at, heard) = one_answer(json!({"data": []}));
    let err = Provider::new("Tls", &format!("https://{at}/v1")).models().unwrap_err();
    assert!(err.starts_with(&format!("Tls at https://{at}/v1: ")) && !err.contains("nothing is listening"), "{err}");
    assert!(!heard.join().unwrap().contains("GET /v1/models"), "the request did not go out in the clear");
}

#[test]
fn local_means_this_machine() {
    let at = |base: &str| Provider::new("p", base).local();
    assert!(at("http://127.0.0.1:1234/v1") && at("http://localhost:11434/v1") && at("http://[::1]:8080/v1") && at("http://127.0.0.2/v1") && at("https://localhost:8443/v1"));
    assert!(!at("http://192.168.1.20:1234/v1") && !at("http://10.0.0.5/v1") && !at("https://openrouter.ai/api/v1") && !at("http://localhost.example.com/v1") && !at("nonsense"));
    assert!(sw_agent::presets().iter().all(Provider::local), "every preset is on this machine");

    // one elsewhere is used only once switched on, and gets pictures only once allowed as well
    let mut away = Provider::new("Away", "https://openrouter.ai/api/v1");
    assert!(!away.usable() && !away.takes_pictures(), "a new one is off");
    away.pictures = true;
    assert!(!away.takes_pictures(), "allowed pictures do not go while it is off");
    away.on = true;
    assert!(away.usable() && away.takes_pictures());
    away.pictures = false;
    assert!(away.usable() && !away.takes_pictures());
    let here = Provider::new("Here", "http://127.0.0.1:1234/v1");
    assert!(here.usable() && here.takes_pictures(), "one on this machine needs no switch");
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
        ("X", "10.0.0.1:1234", "the address must start with http:// or https://"),
        ("X", "ftp://10.0.0.1/v1", "the address must start with http:// or https://"),
        ("X", "http://", "the address must look like http://host:port/v1"),
        ("X", "http://user@host/v1", "the address must look like http://host:port/v1"),
        ("X", "http://host/v1?key=abc", "the address must look like http://host:port/v1"),
    ] {
        assert_eq!(s.add(name, base).unwrap_err(), why, "{name} {base}");
    }
    assert_eq!(s.choose("Nobody", "m").unwrap_err(), "there is no provider named Nobody");
    assert_eq!(s.choose("Workstation", " ").unwrap_err(), "choose a model");
    s.choose("Workstation", "qwen/qwen3-4b").unwrap();
    s.add("OpenRouter", "https://openrouter.ai/api/v1").unwrap();
    s.switch("OpenRouter", true).unwrap();
    s.allow_pictures("Workstation", true).unwrap();
    assert_eq!(s.switch("LM Studio", true).unwrap_err(), "LM Studio is not a provider you added");
    s.add("Here", "http://localhost:1234/v1").unwrap();
    assert_eq!(s.switch("Here", true).unwrap_err(), "Here is on this computer: it needs no switch");
    assert_eq!(s.allow_pictures("Here", true).unwrap_err(), "Here is on this computer: it needs no switch");
    s.remove("Here").unwrap();
    s.save(&home).unwrap();
    assert_eq!(Settings::load(&home).unwrap(), s);
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(home.join("agent.json")).unwrap()).unwrap(),
        json!({"providers": [{"name": "Workstation", "base": "http://192.168.1.20:1234/v1", "on": false, "pictures": true},
                             {"name": "OpenRouter", "base": "https://openrouter.ai/api/v1", "on": true, "pictures": false}],
               "provider": "Workstation", "model": "qwen/qwen3-4b"}));
    assert!(!std::fs::read_to_string(home.join("agent.json")).unwrap().contains("key"), "no key in the file");
    s.remove("OpenRouter").unwrap();
    // a file from before the switches: off, no pictures
    std::fs::write(home.join("agent.json"), r#"{"providers": [{"name": "Old", "base": "http://10.0.0.9:1234/v1"}]}"#).unwrap();
    let old = Settings::load(&home).unwrap();
    assert_eq!((old.added[0].on, old.added[0].pictures), (false, false));
    s.save(&home).unwrap();
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1, "no part file is left behind");

    assert_eq!(s.remove("LM Studio").unwrap_err(), "LM Studio is not a provider you added");
    s.remove("Workstation").unwrap();
    assert_eq!((s.added.len(), s.chosen.clone()), (0, None), "the choice goes with its provider");

    // a file that is not settings is refused, not replaced by an empty start
    std::fs::write(home.join("agent.json"), "{\"providers\": 3}").unwrap();
    assert!(Settings::load(&home).unwrap_err().ends_with("is not agent settings; fix or remove it"));
    std::fs::remove_dir_all(&home).unwrap();
}
