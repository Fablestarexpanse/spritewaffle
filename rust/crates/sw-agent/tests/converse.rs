//! The tool loop against a stand-in model server whose answers are scripted: what the model is
//! sent, what is run, and what is left in the conversation.

mod common;

use common::*;
use serde_json::{json, Value};
use sw_agent::tools::{converse, Risk, Step, Tool, RESULT_LIMIT};
use sw_agent::{Piece, Provider};

const CHAT: &str = "/v1/chat/completions";

fn tools() -> Vec<Tool> {
    vec![
        Tool { name: "job", risk: Risk::Read, description: "One job.", parameters: json!({"type": "object", "properties": {"job_id": {"type": "string"}}, "required": ["job_id"]}) },
        Tool { name: "queue", risk: Risk::Read, description: "The queue.", parameters: json!({"type": "object", "properties": {}}) },
    ]
}

/// A streamed answer that asks for tools: (id, name, arguments as the model wrote them).
fn asks(calls: &[(&str, &str, &str)]) -> Route {
    let mut events: Vec<Value> = calls.iter().enumerate()
        .map(|(i, (id, name, arguments))| delta(json!({"tool_calls": [{"index": i, "id": id, "function": {"name": name, "arguments": arguments}}]})))
        .collect();
    events.push(finish("tool_calls"));
    stream_route(&events, true, 48)
}

fn says(words: &[&str]) -> Route {
    let mut events: Vec<Value> = words.iter().map(|w| delta(json!({"content": w}))).collect();
    events.push(finish("stop"));
    stream_route(&events, true, 48)
}

struct Ran {
    finish: Result<String, String>,
    messages: Vec<Value>,
    /// What was run: (tool, arguments).
    run: Vec<(String, Value)>,
    /// The steps as they came, one line each.
    steps: Vec<String>,
}

/// One request: the person says "what next?", tools answer `{tool} ran`, and `stop_at` (a step line)
/// ends it there.
fn request(provider: &Provider, max_turns: usize, stop_at: Option<&str>, result: &dyn Fn(&str) -> Result<String, String>) -> Ran {
    request_with(provider, &tools(), max_turns, stop_at, &mut |tool, _| panic!("the gate was asked about {}, a tool that only reads", tool.name), result)
}

fn request_with(provider: &Provider, tools: &[Tool], max_turns: usize, stop_at: Option<&str>, gate: &mut dyn FnMut(&Tool, &Value) -> Result<(), String>, result: &dyn Fn(&str) -> Result<String, String>) -> Ran {
    request_after(provider, tools, max_turns, stop_at, gate, result, &mut Vec::new)
}

fn request_after(provider: &Provider, tools: &[Tool], max_turns: usize, stop_at: Option<&str>, gate: &mut dyn FnMut(&Tool, &Value) -> Result<(), String>, result: &dyn Fn(&str) -> Result<String, String>, after: &mut dyn FnMut() -> Vec<Value>) -> Ran {
    let mut messages = vec![json!({"role": "user", "content": "what next?"})];
    let (mut run, mut steps) = (Vec::new(), Vec::new());
    let finish = converse(provider, "m1", &mut messages, tools, max_turns, gate,
        &mut |name, arguments| {
            run.push((name.to_string(), arguments.clone()));
            result(name)
        },
        after,
        &mut |step| {
            let line = match step {
                Step::Piece(Piece::Text(t)) => format!("text {t}"),
                Step::Piece(Piece::Thinking(t)) => format!("thinking {t}"),
                Step::Call { name, arguments } => format!("call {name} {arguments}"),
                Step::Result { name, ok, text } => format!("result {name} {ok} {text}"),
            };
            let go_on = stop_at != Some(line.as_str());
            steps.push(line);
            go_on
        });
    Ran { finish, messages, run, steps }
}

fn ran(name: &str) -> Result<String, String> {
    Ok(format!("{name} ran"))
}

#[test]
fn a_tool_is_run_and_its_result_goes_back_to_the_model() {
    let (provider, seen) = stand_in(vec![(CHAT, asks(&[("c1", "job", "{\"job_id\": \"guard\"}")])), (CHAT, says(&["Check the ", "8 directions."]))]);
    let r = request(&provider, 8, None, &ran);
    assert_eq!(r.finish.unwrap(), "stop");
    assert_eq!(r.run, [("job".to_string(), json!({"job_id": "guard"}))]);
    assert_eq!(r.steps, ["call job {\"job_id\":\"guard\"}", "result job true job ran", "text Check the ", "text 8 directions."]);
    let conversation = json!([
        {"role": "user", "content": "what next?"},
        {"role": "assistant", "content": null, "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "job", "arguments": "{\"job_id\": \"guard\"}"}}]},
        {"role": "tool", "tool_call_id": "c1", "content": "job ran"},
        {"role": "assistant", "content": "Check the 8 directions."},
    ]);
    assert_eq!(json!(r.messages), conversation);

    let seen = seen.lock().unwrap();
    let sent: Vec<Value> = seen.iter().map(|s| serde_json::from_str(&s.1).unwrap()).collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["messages"], json!([conversation[0]]));
    assert_eq!(sent[1]["messages"], json!([conversation[0], conversation[1], conversation[2]]), "the second request carries the call and its result");
    assert_eq!(sent[0]["tools"], json!([
        {"type": "function", "function": {"name": "job", "description": "One job.", "parameters": {"type": "object", "properties": {"job_id": {"type": "string"}}, "required": ["job_id"]}}},
        {"type": "function", "function": {"name": "queue", "description": "The queue.", "parameters": {"type": "object", "properties": {}}}},
    ]));
    assert_eq!(sent[1]["tools"], sent[0]["tools"]);
}

#[test]
fn what_the_model_gets_wrong_is_told_to_it_and_nothing_is_run() {
    let wrong = asks(&[("a", "approve", "{\"stage\": \"anchor\"}"), ("b", "job", "{\"job_id\": "), ("c", "job", "[1]"), ("", "queue", ""), ("", "queue", "  ")]);
    let (provider, _) = stand_in(vec![(CHAT, wrong), (CHAT, says(&["Sorry."]))]);
    let r = request(&provider, 8, None, &ran);
    assert_eq!(r.finish.unwrap(), "stop");
    assert_eq!(r.run, [("queue".to_string(), json!({})), ("queue".to_string(), json!({}))], "only the two real calls ran; no arguments is an empty object");
    let results: Vec<(&str, &str)> = r.messages.iter().filter(|m| m["role"] == "tool").map(|m| (m["tool_call_id"].as_str().unwrap(), m["content"].as_str().unwrap())).collect();
    assert_eq!(results, [
        ("a", "error: there is no tool named approve. The tools are: job, queue"),
        ("b", "error: the arguments must be one JSON object"),
        ("c", "error: the arguments must be one JSON object"),
        ("call_4", "queue ran"),
        ("call_5", "queue ran"),
    ]);
    let ids: Vec<&str> = r.messages[1]["tool_calls"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["a", "b", "c", "call_4", "call_5"], "a call the server gave no id gets one, the same in the call and in its result");
    assert_eq!(&r.steps[..4], ["call approve null", "result approve false error: there is no tool named approve. The tools are: job, queue", "call job null", "result job false error: the arguments must be one JSON object"]);
}

#[test]
fn a_tool_that_fails_and_a_long_result() {
    let long = "x".repeat(RESULT_LIMIT + 250);
    let (provider, _) = stand_in(vec![(CHAT, asks(&[("a", "job", "{}"), ("b", "queue", "{}")])), (CHAT, says(&["Done."]))]);
    let r = request(&provider, 8, None, &|name| if name == "job" { Err("no job named guard".into()) } else { Ok(long.clone()) });
    assert_eq!(r.messages[2], json!({"role": "tool", "tool_call_id": "a", "content": "error: no job named guard"}));
    let cut = r.messages[3]["content"].as_str().unwrap();
    assert_eq!(cut, format!("{}\n[cut here: 250 more characters]", "x".repeat(RESULT_LIMIT)));
    assert!(r.steps.contains(&"result job false error: no job named guard".to_string()));
}

#[test]
fn a_model_that_keeps_asking_is_ended_at_the_limit() {
    let (provider, seen) = stand_in(vec![(CHAT, asks(&[("", "queue", "{}")]))]); // the same answer, for ever
    let r = request(&provider, 3, None, &ran);
    assert_eq!(r.finish.unwrap(), "limit");
    assert_eq!((r.run.len(), seen.lock().unwrap().len()), (3, 3));
    assert_eq!(r.messages.len(), 7, "the question, then three times a call and its result");
    assert_eq!(r.messages[6], json!({"role": "tool", "tool_call_id": "call_3", "content": "queue ran"}), "it ends on a result, so the conversation can go on");
}

#[test]
fn a_person_can_stop_it_in_the_words_or_between_tools() {
    // in the middle of the words: what was said stays
    let (provider, _) = stand_in(vec![(CHAT, says(&["One ", "two ", "three"]))]);
    let r = request(&provider, 8, Some("text two "), &ran);
    assert_eq!(r.finish.unwrap(), "stopped");
    assert_eq!(r.messages[1], json!({"role": "assistant", "content": "One two "}));

    // after the first of two tools: the second is not run, but is answered, so the conversation is still whole
    let (provider, seen) = stand_in(vec![(CHAT, asks(&[("a", "job", "{}"), ("b", "queue", "{}")])), (CHAT, says(&["never asked"]))]);
    let r = request(&provider, 8, Some("result job true job ran"), &ran);
    assert_eq!(r.finish.unwrap(), "stopped");
    assert_eq!(r.run.len(), 1);
    assert_eq!(r.messages[2..], [json!({"role": "tool", "tool_call_id": "a", "content": "job ran"}), json!({"role": "tool", "tool_call_id": "b", "content": "error: not run: the person stopped the answer"})]);
    assert_eq!(seen.lock().unwrap().len(), 1, "the model is not asked again");

    // stopped at the first word: that word stays
    let (provider, _) = stand_in(vec![(CHAT, says(&["One"]))]);
    let r = request(&provider, 8, Some("text One"), &ran);
    assert_eq!((r.finish.unwrap().as_str(), r.messages.len()), ("stopped", 2));
}

#[test]
fn a_provider_error_ends_the_request_with_its_sentence() {
    let refuse = json_route(400, json!({"error": {"message": "This model does not support tools."}}));
    let (provider, _) = stand_in(vec![(CHAT, asks(&[("a", "queue", "{}")])), (CHAT, refuse)]);
    let r = request(&provider, 8, None, &ran);
    assert_eq!(r.finish.unwrap_err(), format!("Stand-in at {}: HTTP 400 This model does not support tools.", provider.base));
    assert_eq!(r.run.len(), 1);
}

#[test]
fn a_picture_a_tool_made_follows_its_result() {
    let (provider, seen) = stand_in(vec![(CHAT, asks(&[("c1", "job", "{\"job_id\": \"guard\"}")])), (CHAT, says(&["A guard."]))]);
    let picture = json!({"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]});
    let mut given = vec![picture.clone()];
    let r = request_after(&provider, &tools(), 8, None, &mut |_, _| Ok(()), &ran, &mut || std::mem::take(&mut given));
    assert_eq!(r.finish.unwrap(), "stop");
    let seen = seen.lock().unwrap();
    let second: Value = serde_json::from_str(&seen[1].1).unwrap();
    let sent = second["messages"].as_array().unwrap();
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert_eq!(sent[2]["role"], "tool");
    assert_eq!(sent[3], picture, "the picture comes after the tool's result, before the model answers");
    assert_eq!(r.messages.iter().filter(|m| **m == picture).count(), 1, "and it is given once");
}

#[test]
fn a_tool_that_acts_runs_only_after_the_gate_says_yes() {
    let acting = || {
        let mut all = tools();
        all.push(Tool { name: "draw", risk: Risk::Gpu, description: "Draw.", parameters: json!({"type": "object", "properties": {"what": {"type": "string"}}}) });
        all.push(Tool { name: "note", risk: Risk::Write, description: "Write.", parameters: json!({"type": "object", "properties": {}}) });
        all
    };
    let script = || vec![
        (CHAT, asks(&[("c1", "job", "{}"), ("c2", "draw", "{\"what\": \"anchor\"}"), ("c3", "note", "{}"), ("c4", "draw", "{\"what\": \"N\"}"), ("c5", "draw", "not json")])),
        (CHAT, says(&["Done."])),
    ];

    // the gate is asked about each acting call, with its arguments, and about nothing else
    let (provider, _) = stand_in(script());
    let mut asked = Vec::new();
    let r = request_with(&provider, &acting(), 8, None, &mut |tool, arguments| {
        asked.push(format!("{} {:?} {arguments}", tool.name, tool.risk));
        if arguments["what"] == "N" { Err("the person said no".into()) } else { Ok(()) }
    }, &ran);
    assert_eq!(r.finish.unwrap(), "stop");
    assert_eq!(asked, ["draw Gpu {\"what\":\"anchor\"}", "note Write {}", "draw Gpu {\"what\":\"N\"}"], "a reading tool and a call that cannot be read never reach the gate");
    assert_eq!(r.run.iter().map(|(name, arguments)| format!("{name} {arguments}")).collect::<Vec<_>>(), ["job {}", "draw {\"what\":\"anchor\"}", "note {}"], "the refused call was not run");
    assert_eq!(r.messages[5], json!({"role": "tool", "tool_call_id": "c4", "content": "error: not run: the person said no"}), "and the model is told why");
    assert_eq!(r.messages[6]["content"], "error: the arguments must be one JSON object");
    assert!(r.steps.contains(&"result draw false error: not run: the person said no".to_string()), "{:?}", r.steps);

    // a gate that says no to everything: nothing that acts is run
    let (provider, _) = stand_in(script());
    let r = request_with(&provider, &acting(), 8, None, &mut |_, _| Err("no".into()), &ran);
    assert_eq!(r.run.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["job"]);
}
