//! The agent's model providers, as the Settings screen sees them (docs/PLAN_AGENT.md, step A1).
//! The app asks servers that are already running which models they have and sends the chosen one
//! a conversation. It never starts or stops a model server, and it loads no model on its own:
//! a model loads only when a person sends it a message.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{json, Value};
use sw_agent::settings::Settings;
use sw_agent::{Piece, Reply};
use tauri::ipc::Channel;

/// A model is answering now: one answer at a time.
static ANSWERING: AtomicBool = AtomicBool::new(false);
/// A person asked for the answer to stop.
static STOP: AtomicBool = AtomicBool::new(false);

/// Every provider with its models, or with why it cannot be reached, and what is chosen.
/// The providers are asked at the same time, so one that is away does not hold up the rest.
fn state_at(home: &Path) -> Result<Value, String> {
    let settings = Settings::load(home)?;
    let presets = sw_agent::presets();
    let asked: Vec<_> = settings.providers().into_iter().map(|p| {
        let ask = p.clone();
        (p, std::thread::spawn(move || ask.models()))
    }).collect();
    let providers: Vec<Value> = asked.into_iter().map(|(p, models)| {
        let models = models.join().unwrap_or_else(|_| Err("the check failed".into()));
        json!({
            "name": p.name, "base": p.base, "local": p.local(), "preset": presets.contains(&p),
            "models": models.as_ref().ok(),
            // the provider's name and address are already on the row
            "error": models.as_ref().err().map(|e| e.strip_prefix(&format!("{} at {}: ", p.name, p.base)).unwrap_or(e)),
        })
    }).collect();
    Ok(json!({
        "providers": providers,
        "chosen": settings.chosen.map(|(provider, model)| json!({"provider": provider, "model": model})),
    }))
}

/// Send `messages` to the chosen model. Refuses when none is chosen.
fn ask_at(home: &Path, messages: &[Value], on: &mut dyn FnMut(Piece) -> bool) -> Result<Reply, String> {
    let settings = Settings::load(home)?;
    let (provider, model) = settings.chosen.clone().ok_or("No model is chosen yet. Choose one on the Settings screen.")?;
    let provider = settings.provider(&provider).ok_or(format!("The chosen provider, {provider}, is gone. Choose a model on the Settings screen."))?;
    provider.chat(&model, messages, &[], on)
}

fn change(edit: impl FnOnce(&mut Settings) -> Result<(), String>) -> Result<Value, String> {
    let home = crate::root();
    let mut settings = Settings::load(&home)?;
    edit(&mut settings)?;
    settings.save(&home)?;
    state_at(&home)
}

#[tauri::command(async)]
pub fn agent_state() -> Result<Value, String> {
    state_at(&crate::root())
}

#[tauri::command(async)]
pub fn agent_add(name: String, base: String) -> Result<Value, String> {
    change(|s| s.add(&name, &base))
}

#[tauri::command(async)]
pub fn agent_remove(name: String) -> Result<Value, String> {
    change(|s| s.remove(&name))
}

#[tauri::command(async)]
pub fn agent_choose(provider: String, model: String) -> Result<Value, String> {
    change(|s| s.choose(&provider, &model))
}

/// Ask the chosen model. Each piece of the answer goes to `on` as `{"kind": "text" | "thinking",
/// "text": ...}`; the whole answer comes back at the end.
#[tauri::command(async)]
pub fn agent_ask(messages: Vec<Value>, on: Channel<Value>) -> Result<Reply, String> {
    if ANSWERING.swap(true, Ordering::SeqCst) {
        return Err("A model is still answering. Stop it first.".into());
    }
    STOP.store(false, Ordering::SeqCst);
    let reply = ask_at(&crate::root(), &messages, &mut |piece| {
        let (kind, text) = match piece {
            Piece::Text(text) => ("text", text),
            Piece::Thinking(text) => ("thinking", text),
        };
        on.send(json!({"kind": kind, "text": text})).is_ok() && !STOP.load(Ordering::SeqCst)
    });
    ANSWERING.store(false, Ordering::SeqCst);
    reply
}

/// A person's click on Stop: the answer ends at its next piece.
#[tauri::command]
pub fn agent_stop() {
    STOP.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_that_is_away_is_a_row_with_the_reason_not_a_failure() {
        let home = std::env::temp_dir().join(format!("sw_app_agent_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(ask_at(&home, &[], &mut |_| true).unwrap_err(), "No model is chosen yet. Choose one on the Settings screen.");

        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let mut settings = Settings::default();
        settings.add("Away", &format!("http://{free}/v1")).unwrap();
        settings.add("Elsewhere", "http://192.0.2.1:9/v1").unwrap(); // an address kept for documentation: nobody is there
        settings.choose("Away", "some-model").unwrap();
        settings.save(&home).unwrap();

        let state = state_at(&home).unwrap();
        let rows = state["providers"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), ["LM Studio", "Ollama", "Away", "Elsewhere"]);
        assert_eq!(rows.iter().map(|r| (r["preset"] == true, r["local"] == true)).collect::<Vec<_>>(), [(true, true), (true, true), (false, true), (false, false)]);
        assert_eq!((&rows[2]["models"], &rows[2]["error"]), (&Value::Null, &json!("nothing is listening there")));
        assert_eq!(rows[3]["error"], "nothing is listening there");
        assert_eq!(state["chosen"], json!({"provider": "Away", "model": "some-model"}));
        assert_eq!(ask_at(&home, &[], &mut |_| true).unwrap_err(), format!("Away at http://{free}/v1: nothing is listening there"));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
