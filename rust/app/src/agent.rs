//! The agent's model providers, as the Settings screen sees them (docs/PLAN_AGENT.md, step A1).
//! The app asks servers that are already running which models they have and sends the chosen one
//! a conversation. It never starts or stops a model server, and it loads no model on its own:
//! a model loads only when a person sends it a message.

use std::path::Path;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use sw_agent::settings::Settings;
use sw_agent::tools::{converse, Risk, Step};
use sw_agent::{Piece, Reply};
use tauri::ipc::Channel;

/// A model is answering now: one answer at a time.
static ANSWERING: AtomicBool = AtomicBool::new(false);
/// A person asked for the answer to stop.
static STOP: AtomicBool = AtomicBool::new(false);
/// How many more GPU drawings the person allowed without being asked, in this conversation.
static GPU_FREE: AtomicUsize = AtomicUsize::new(0);
/// The person's answer to the question the gate is asking now.
static ANSWER: Mutex<Option<String>> = Mutex::new(None);
/// "Yes, and the next ones too" allows this many more.
const GPU_AHEAD: usize = 5;

/// One acting call, once in an answer: a small model that repeats itself does not draw twice, and
/// does not ask the person again after a no.
fn once(seen: &mut HashSet<String>, name: &str, arguments: &Value) -> Result<(), String> {
    if seen.insert(format!("{name} {arguments}")) {
        Ok(())
    } else {
        Err("that same call was already made in this answer; it is not made twice".into())
    }
}

/// Whether a drawing on the GPU may run: from what the person allowed ahead, or by asking them now.
/// `ask` gives their answer: "yes", "yes_more" (and the next `GPU_AHEAD` without asking) or anything
/// else for no; its error is why there was no answer.
fn permit(free: &AtomicUsize, ask: &mut dyn FnMut() -> Result<String, String>) -> Result<(), String> {
    if free.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() {
        return Ok(());
    }
    match ask()?.as_str() {
        "yes" => Ok(()),
        "yes_more" => {
            free.store(GPU_AHEAD, Ordering::SeqCst);
            Ok(())
        }
        _ => Err("the person said no. Do not ask again in this answer; tell them nothing was drawn".into()),
    }
}

/// Said of a provider on another machine that is switched off. Nothing was sent to it.
const OFF: &str = "switched off";

/// The provider with its key from Credential Manager, when it is on another machine and has one.
fn keyed(mut provider: sw_agent::Provider) -> sw_agent::Provider {
    if !provider.local() {
        provider.key = sw_agent::keys::get(&provider.name);
    }
    provider
}

/// The chosen provider and model, ready to send to; refuses one that is gone or switched off.
fn chosen(settings: &Settings) -> Result<(sw_agent::Provider, String), String> {
    let (provider, model) = settings.chosen.clone().ok_or("No model is chosen yet. Choose one on the Settings screen.")?;
    let provider = settings.provider(&provider).ok_or(format!("The chosen provider, {provider}, is gone. Choose a model on the Settings screen."))?;
    if !provider.usable() {
        return Err(format!("{} is switched off, so nothing was sent. Switch it on on the Settings screen, or choose a model on this computer.", provider.name));
    }
    Ok((keyed(provider), model))
}

/// Every provider with its models, or with why it cannot be reached, and what is chosen.
/// The providers are asked at the same time, so one that is away does not hold up the rest.
/// One on another machine that is switched off is not asked at all.
fn state_at(home: &Path) -> Result<Value, String> {
    let settings = Settings::load(home)?;
    let presets = sw_agent::presets();
    let asked: Vec<_> = settings.providers().into_iter().map(|p| {
        let ask = keyed(p.clone());
        (p, std::thread::spawn(move || if ask.usable() { ask.models() } else { Err(format!("{} at {}: {OFF}", ask.name, ask.base)) }))
    }).collect();
    let providers: Vec<Value> = asked.into_iter().map(|(p, models)| {
        let models = models.join().unwrap_or_else(|_| Err("the check failed".into()));
        json!({
            "name": p.name, "base": p.base, "local": p.local(), "preset": presets.contains(&p),
            "on": p.usable(), "pictures": p.takes_pictures(), "has_key": !p.local() && sw_agent::keys::get(&p.name).is_some(),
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
    let (provider, model) = chosen(&Settings::load(home)?)?;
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

/// Removing a provider forgets its key too.
#[tauri::command(async)]
pub fn agent_remove(name: String) -> Result<Value, String> {
    change(|s| s.remove(&name).and_then(|_| sw_agent::keys::forget(&name)))
}

#[tauri::command(async)]
pub fn agent_switch(name: String, on: bool) -> Result<Value, String> {
    change(|s| s.switch(&name, on))
}

#[tauri::command(async)]
pub fn agent_pictures(name: String, allow: bool) -> Result<Value, String> {
    change(|s| s.allow_pictures(&name, allow))
}

/// Keep the key of a provider on another machine in Credential Manager. The key is not given back.
#[tauri::command(async)]
pub fn agent_key(name: String, key: String) -> Result<Value, String> {
    let settings = Settings::load(&crate::root())?;
    match settings.provider(&name) {
        None => return Err(format!("there is no provider named {name}")),
        Some(p) if p.local() => return Err(format!("{name} is on this computer: it needs no key")),
        Some(_) => sw_agent::keys::set(&name, &key)?,
    }
    state_at(&crate::root())
}

#[tauri::command(async)]
pub fn agent_forget_key(name: String) -> Result<Value, String> {
    sw_agent::keys::forget(&name)?;
    state_at(&crate::root())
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

/// The most answers a model may give to one message: each use of tools costs one.
const MAX_TURNS: usize = 8;
/// How much of a tool's result the chat panel shows; the model gets all of it.
const SHOWN: usize = 1500;

/// One message from the person, answered by the chosen model with the read tools. `messages` is the
/// conversation so far, the new message last. `tell` gets each step as JSON and gives `false` to stop.
/// Gives why it ended and the messages to add to the conversation.
fn chat_at(home: &Path, jobs: &Path, editor: &crate::edit::Editor, messages: Vec<Value>, open: Option<&str>, tell: &dyn Fn(Value) -> bool) -> Result<Value, String> {
    let (provider, model) = chosen(&Settings::load(home)?)?;
    // pictures go to a model on another machine only when the person allowed it for that provider, and only to a model that sees
    let pictures = messages.iter().any(has_picture);
    if pictures && !provider.takes_pictures() {
        return Err(format!("Pictures are not sent to {} until you allow it: tick \"Send pictures\" for it on the Settings screen, or send the message without the picture.", provider.name));
    }
    let found = provider.models().ok().and_then(|all| all.into_iter().find(|m| m.id == model));
    let sees = shown_pictures(&provider, found.as_ref());
    if pictures {
        if !sees {
            return Err(format!("{model} cannot see pictures. Choose one that can on the Settings screen (LM Studio marks them vision), or send the message without the picture."));
        }
    }
    // Every model gets the tools. LM Studio says "not trained for tool use" of models that call them well
    // (qwen4-35b-a3b, 2026-12-11): it passes tools to those in its own format. A wrong call is told to the model.
    let tools = crate::tools::list();
    let asked = messages.len();
    let mut all = vec![json!({"role": "system", "content": crate::tools::system(open, !tools.is_empty(), crate::edit::agent_open(editor).as_deref(), sees)})];
    all.extend(messages);
    let stopped = || STOP.load(Ordering::SeqCst);
    let acts = crate::tools::Acts {
        ready: &crate::work::comfy_ready,
        start: &|| match crate::work::start(jobs.to_path_buf()) {
            Err(why) if !crate::work::running() => Err(why),
            _ => Ok(()),
        },
        stopped: &stopped,
        pause: Duration::from_secs(1),
        editor: Some(editor),
    };
    // how the last change can be taken back, and whether anything changed: both go to the panel
    let (undo, changed) = (RefCell::new(None), RefCell::new(false));
    // the open picture drawn large, for a model that sees: it follows the picture tool's text
    let shown = RefCell::new(Vec::new());
    let mut seen = HashSet::new();
    let finish = converse(&provider, &model, &mut all, &tools, MAX_TURNS,
        &mut |tool, arguments| {
            once(&mut seen, tool.name, arguments)?;
            if tool.risk != Risk::Gpu {
                return Ok(()); // a change that can be taken back runs, and is shown with Undo
            }
            let Some(question) = crate::tools::gpu_question(jobs, &acts, tool.name, arguments)? else {
                return Ok(()); // this call will not use the GPU
            };
            permit(&GPU_FREE, &mut || {
                *ANSWER.lock().unwrap() = None;
                tell(json!({"kind": "ask", "text": question}));
                loop {
                    if let Some(answer) = ANSWER.lock().unwrap().take() {
                        return Ok(answer);
                    }
                    if stopped() {
                        return Err("the person stopped the answer before saying yes or no".into());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
        },
        &mut |name, arguments| {
            let done = crate::tools::act(jobs, home, &acts, name, arguments)?;
            *changed.borrow_mut() |= tools.iter().any(|t| t.name == name && t.risk != Risk::Read) || name == "wait";
            *undo.borrow_mut() = done.undo;
            if let Some(when) = picture_after(sees, name) {
                if let Ok((png, words)) = crate::edit::agent_picture_png(Some(editor)) {
                    shown.borrow_mut().push(picture_message(&words.replacen("The picture on the Draw screen", &format!("The picture on the Draw screen{when}"), 1), &png));
                }
            }
            Ok(done.text)
        },
        &mut || shown.borrow_mut().drain(..).collect(),
        &mut |step| tell(match step {
            Step::Piece(Piece::Text(text)) => json!({"kind": "text", "text": text}),
            Step::Piece(Piece::Thinking(text)) => json!({"kind": "thinking", "text": text}),
            Step::Call { name, arguments } => json!({"kind": "call", "name": name, "arguments": arguments}),
            Step::Result { name, ok, text } => json!({"kind": "result", "name": name, "ok": ok, "text": text.chars().take(SHOWN).collect::<String>(), "cut": text.chars().count() > SHOWN, "undo": undo.borrow_mut().take()}),
        }))?;
    let changed = *changed.borrow();
    Ok(json!({"finish": finish, "messages": all[1 + asked..], "changed": changed}))
}

/// Whether the model is given pictures: one the server says sees, on this computer or on a provider
/// the person allowed pictures for.
fn shown_pictures(provider: &sw_agent::Provider, model: Option<&sw_agent::Model>) -> bool {
    provider.takes_pictures() && model.and_then(|m| m.vision) == Some(true)
}

/// After which tools a model that sees is shown the open picture, and the words that say when: after a
/// change too, so it sees what it did (a recolour that stopped at a belt, a part left grey) and can go on.
fn picture_after(sees: bool, tool: &str) -> Option<&'static str> {
    match tool {
        _ if !sees => None,
        "picture" => Some(""),
        "edit_pixels" | "undo_edit" => Some(" after your change"),
        _ => None,
    }
}

/// Whether a message carries a picture (an `image_url` part).
fn has_picture(message: &Value) -> bool {
    message["content"].as_array().is_some_and(|parts| parts.iter().any(|p| p["type"] == "image_url"))
}

/// A user message with words and one PNG, as OpenAI-style servers take pictures.
fn picture_message(words: &str, png: &[u8]) -> Value {
    use base64::Engine;
    let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
    json!({"role": "user", "content": [{"type": "text", "text": words}, {"type": "image_url", "image_url": {"url": url}}]})
}

/// The chat panel's message. `open` is the job on the Job screen, as `character/job_id`.
#[tauri::command(async)]
pub fn agent_chat(editor: tauri::State<'_, crate::edit::Editor>, messages: Vec<Value>, open: Option<String>, on: Channel<Value>) -> Result<Value, String> {
    if ANSWERING.swap(true, Ordering::SeqCst) {
        return Err("A model is still answering. Stop it first.".into());
    }
    STOP.store(false, Ordering::SeqCst);
    let done = chat_at(&crate::root(), &crate::jobs_dir(), &editor, messages, open.as_deref(), &|step| on.send(step).is_ok() && !STOP.load(Ordering::SeqCst));
    ANSWERING.store(false, Ordering::SeqCst);
    done
}

/// The person's answer to the gate's question: "yes", "yes_more" or "no".
#[tauri::command]
pub fn agent_answer(answer: String) {
    *ANSWER.lock().unwrap() = Some(answer);
}

/// A new conversation starts with nothing allowed ahead.
#[tauri::command]
pub fn agent_new_chat() {
    GPU_FREE.store(0, Ordering::SeqCst);
}

/// The person's click on Undo beside a change the agent made.
#[tauri::command(async)]
pub fn agent_undo(editor: tauri::State<'_, crate::edit::Editor>, change: Value) -> Result<String, String> {
    if change["what"] == "pixels" {
        return crate::edit::agent_undo(&editor, &change);
    }
    crate::tools::undo(&crate::jobs_dir(), &change)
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
    fn an_acting_call_is_made_once_in_an_answer() {
        let mut seen = HashSet::new();
        assert_eq!(once(&mut seen, "draw", &json!({"job_id": "a", "what": "anchor"})), Ok(()));
        assert_eq!(once(&mut seen, "draw", &json!({"job_id": "a", "what": "anchor"})), Err("that same call was already made in this answer; it is not made twice".to_string()));
        assert_eq!(once(&mut seen, "draw", &json!({"job_id": "b", "what": "anchor"})), Ok(()), "another job is another call");
        assert_eq!(once(&mut seen, "new_job", &json!({"job_id": "a", "what": "anchor"})), Ok(()), "and so is another tool");
    }

    #[test]
    fn the_gpu_is_used_only_after_a_yes() {
        let free = AtomicUsize::new(0);
        let asked = RefCell::new(0);
        let says = |answer: &'static str| permit(&free, &mut || { *asked.borrow_mut() += 1; Ok(answer.to_string()) });
        assert_eq!(says("yes"), Ok(()));
        assert_eq!(says("yes"), Ok(()), "a plain yes is for that one drawing");
        assert_eq!(*asked.borrow(), 2);
        assert!(says("no").unwrap_err().starts_with("the person said no."));
        assert!(says("").is_err() && says("YES").is_err() && says("maybe").is_err(), "only an exact yes is a yes");
        assert_eq!(*asked.borrow(), 6);

        assert_eq!(says("yes_more"), Ok(()));
        for _ in 0..GPU_AHEAD {
            assert_eq!(says("no"), Ok(()), "allowed ahead: the person is not asked");
        }
        assert_eq!(*asked.borrow(), 7);
        assert!(says("no").is_err(), "and after those, asked again");
        assert_eq!(*asked.borrow(), 8);
        assert_eq!(permit(&free, &mut || Err("the person stopped".into())), Err("the person stopped".to_string()), "no answer is a no");
    }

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
        settings.add("Off", "http://192.0.2.2:9/v1").unwrap();
        settings.switch("Elsewhere", true).unwrap();
        settings.choose("Away", "some-model").unwrap();
        settings.save(&home).unwrap();

        let state = state_at(&home).unwrap();
        let rows = state["providers"].as_array().unwrap();
        assert_eq!(rows.iter().map(|r| r["name"].as_str().unwrap()).collect::<Vec<_>>(), ["LM Studio", "Ollama", "Away", "Elsewhere", "Off"]);
        assert_eq!(rows.iter().map(|r| (r["preset"] == true, r["local"] == true, r["on"] == true)).collect::<Vec<_>>(),
            [(true, true, true), (true, true, true), (false, true, true), (false, false, true), (false, false, false)]);
        assert_eq!((&rows[4]["models"], &rows[4]["error"], &rows[4]["has_key"]), (&Value::Null, &json!(OFF), &json!(false)), "switched off: not asked");
        assert_eq!((&rows[2]["models"], &rows[2]["error"]), (&Value::Null, &json!("nothing is listening there")));
        assert_eq!(rows[3]["error"], "nothing is listening there");
        assert_eq!(state["chosen"], json!({"provider": "Away", "model": "some-model"}));
        assert_eq!(ask_at(&home, &[], &mut |_| true).unwrap_err(), format!("Away at http://{free}/v1: nothing is listening there"));

        // a picture goes only to a model that sees, on this computer or where pictures are allowed; nothing is sent otherwise
        let jobs = home.join("jobs");
        let editor = crate::edit::Editor::default();
        let asked = vec![json!({"role": "user", "content": [{"type": "text", "text": "remake this"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]})];
        let told = RefCell::new(Vec::new());
        let tell = |v: Value| { told.borrow_mut().push(v); true };
        assert_eq!(chat_at(&home, &jobs, &editor, asked.clone(), None, &tell).unwrap_err(), "some-model cannot see pictures. Choose one that can on the Settings screen (LM Studio marks them vision), or send the message without the picture.");
        let mut settings = Settings::load(&home).unwrap();
        settings.choose("Elsewhere", "some-model").unwrap();
        settings.save(&home).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(chat_at(&home, &jobs, &editor, asked.clone(), None, &tell).unwrap_err(), "Pictures are not sent to Elsewhere until you allow it: tick \"Send pictures\" for it on the Settings screen, or send the message without the picture.");
        assert!(started.elapsed() < Duration::from_secs(1), "refused before anything was sent");
        // a provider switched off gets nothing at all, with or without a picture
        settings.choose("Off", "some-model").unwrap();
        settings.save(&home).unwrap();
        let off = "Off is switched off, so nothing was sent. Switch it on on the Settings screen, or choose a model on this computer.";
        assert_eq!(chat_at(&home, &jobs, &editor, asked, None, &tell).unwrap_err(), off);
        assert_eq!(chat_at(&home, &jobs, &editor, vec![json!({"role": "user", "content": "hello"})], None, &tell).unwrap_err(), off);
        assert_eq!(ask_at(&home, &[], &mut |_| true).unwrap_err(), off);
        assert!(started.elapsed() < Duration::from_secs(1), "refused before anything was sent");
        assert!(told.borrow().is_empty());

        // the open picture goes with the picture tool only to a model that sees, where pictures may go
        let model = |vision| sw_agent::Model { id: "m".into(), tools: None, vision, context: None, loaded_context: None, loaded: None };
        let here = sw_agent::Provider::new("Here", "http://127.0.0.1:1234/v1");
        let away = sw_agent::Provider::new("Away", "https://openrouter.ai/api/v1");
        let mut allowed = sw_agent::Provider::new("Allowed", "https://openrouter.ai/api/v1");
        (allowed.on, allowed.pictures) = (true, true);
        assert!(shown_pictures(&here, Some(&model(Some(true)))) && shown_pictures(&allowed, Some(&model(Some(true)))));
        assert!(!shown_pictures(&allowed, Some(&model(Some(false)))), "allowed, but the model does not see");
        for (provider, vision) in [(&away, Some(true)), (&here, Some(false)), (&here, None)] {
            assert!(!shown_pictures(provider, Some(&model(vision))), "{} {vision:?}", provider.name);
        }
        assert!(!shown_pictures(&here, None), "a model the server does not list");
        assert_eq!([picture_after(true, "picture"), picture_after(true, "edit_pixels"), picture_after(true, "undo_edit")], [Some(""), Some(" after your change"), Some(" after your change")]);
        assert_eq!([picture_after(true, "list_jobs"), picture_after(false, "picture"), picture_after(false, "edit_pixels")], [None, None, None]);
        std::fs::remove_dir_all(&home).unwrap();
    }
}
