//! Tools, and the loop that lets a model use them (docs/PLAN_AGENT.md, sections 2 and 5).
//!
//! The model answers either in words or by asking for tools. Each tool it asks for is run by the
//! caller and its result is sent back, until the model answers in words, a person stops it, or the
//! limit on turns is reached. What a tool may do is the caller's decision: this loop runs nothing
//! itself, and a tool the caller did not list cannot be called.
//!
//! The gate: every tool has a `Risk`, and a tool that is not `Risk::Read` runs only after the caller's
//! `gate` said yes to that call. The check is here, in the loop, so nothing a model writes skips it.

use serde_json::{json, Value};

use crate::{Piece, Provider};

/// The most characters of a tool's result that are sent back to the model.
pub const RESULT_LIMIT: usize = 6000;

/// What a tool can do to the person's work and machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Looks; changes nothing.
    Read,
    /// Changes words or files in a way that can be taken back.
    Write,
    /// Makes the person's GPU work for a minute or more.
    Gpu,
}

/// Something the model can ask for.
pub struct Tool {
    pub name: &'static str,
    pub risk: Risk,
    /// What it gives and when to use it. The model reads this.
    pub description: &'static str,
    /// The JSON schema of its arguments, an object.
    pub parameters: Value,
}

/// What happens during a request, as it happens.
pub enum Step<'a> {
    Piece(Piece<'a>),
    /// The model asked for a tool; it runs next. `arguments` is null when they could not be read.
    Call { name: &'a str, arguments: &'a Value },
    /// What the model is told the tool gave.
    Result { name: &'a str, ok: bool, text: &'a str },
}

/// Send `messages` to `model` and let it use `tools` until it answers in words. The model's messages
/// and the tools' results are added to `messages`, which stays a conversation that can be sent again.
/// `gate` is asked before every call of a tool that is not `Risk::Read`; on `Err(why)` the tool is not
/// run and the model is told why. `run` runs one tool: its name and its arguments (always a JSON
/// object). `after` gives messages to add once a turn's tool results are in: a user message with a
/// picture a tool made, since a tool's result can only be text. `on` is told each step; when it gives
/// `false` the request ends there.
///
/// Gives why it ended: the provider's finish reason ("stop", "length"), "stopped" (`on` said so), or
/// "limit" (the model still wanted tools after `max_turns` answers).
pub fn converse(
    provider: &Provider, model: &str, messages: &mut Vec<Value>, tools: &[Tool], max_turns: usize,
    gate: &mut dyn FnMut(&Tool, &Value) -> Result<(), String>,
    run: &mut dyn FnMut(&str, &Value) -> Result<String, String>, after: &mut dyn FnMut() -> Vec<Value>,
    on: &mut dyn FnMut(Step) -> bool,
) -> Result<String, String> {
    let specs: Vec<Value> = tools.iter()
        .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.parameters}}))
        .collect();
    let mut calls_made = 0;
    for _ in 0..max_turns {
        let reply = provider.chat(model, messages, &specs, &mut |piece| on(Step::Piece(piece)))?;
        if reply.finish == "stopped" || reply.tool_calls.is_empty() {
            // a stopped answer keeps its words and drops the tool calls it had begun to ask for
            if !reply.text.is_empty() || reply.finish != "stopped" {
                messages.push(json!({"role": "assistant", "content": reply.text}));
            }
            return Ok(reply.finish);
        }
        let mut calls = reply.tool_calls;
        for call in &mut calls {
            calls_made += 1;
            if call.id.is_empty() {
                call.id = format!("call_{calls_made}"); // some servers leave it out; the result must still name its call
            }
        }
        messages.push(json!({
            "role": "assistant",
            "content": if reply.text.is_empty() { Value::Null } else { json!(reply.text) },
            "tool_calls": calls.iter().map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.arguments}})).collect::<Vec<_>>(),
        }));
        let mut stopped = false;
        for call in &calls {
            let result = if stopped {
                Err("not run: the person stopped the answer".to_string())
            } else if let Some(tool) = tools.iter().find(|t| t.name == call.name) {
                let text = if call.arguments.trim().is_empty() { "{}" } else { call.arguments.as_str() };
                match serde_json::from_str::<Value>(text) {
                    Ok(arguments) if arguments.is_object() => {
                        on(Step::Call { name: &call.name, arguments: &arguments });
                        let allowed = if tool.risk == Risk::Read { Ok(()) } else { gate(tool, &arguments) };
                        match allowed {
                            Ok(()) => run(&call.name, &arguments),
                            Err(why) => Err(format!("not run: {why}")),
                        }
                    }
                    _ => {
                        on(Step::Call { name: &call.name, arguments: &Value::Null });
                        Err("the arguments must be one JSON object".into())
                    }
                }
            } else {
                on(Step::Call { name: &call.name, arguments: &Value::Null });
                Err(format!("there is no tool named {}. The tools are: {}", call.name, tools.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")))
            };
            let ok = result.is_ok();
            let text = match result {
                Ok(text) if text.chars().count() > RESULT_LIMIT => {
                    let kept: String = text.chars().take(RESULT_LIMIT).collect();
                    format!("{kept}\n[cut here: {} more characters]", text.chars().count() - RESULT_LIMIT)
                }
                Ok(text) => text,
                Err(why) => format!("error: {why}"),
            };
            messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": text}));
            if !stopped && !on(Step::Result { name: &call.name, ok, text: &text }) {
                stopped = true;
            }
        }
        if stopped {
            return Ok("stopped".into());
        }
        messages.extend(after());
    }
    Ok("limit".into())
}
