//! SpriteWaffle studio, the desktop app. The window is the UI in `ui/`; everything it shows comes
//! from the commands here. Nothing in this file starts, stops or changes ComfyUI: it only asks.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod edit;
mod timeline;
mod tools;
mod work;

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use sw_job::{guide, view, Job};

const COMFY_DEFAULT: &str = "http://127.0.0.1:8188";
const COMFY_WAIT: Duration = Duration::from_secs(3);

/// The project root, as `spritewaffle/paths.py`: `$SPRITEWAFFLE_HOME`, else the nearest folder
/// above the program or the current directory that holds `templates/`, else the current directory.
pub(crate) fn root() -> PathBuf {
    if let Some(home) = std::env::var_os("SPRITEWAFFLE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home);
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let starts = [std::env::current_exe().ok(), Some(cwd.clone())];
    for start in starts.into_iter().flatten() {
        if let Some(found) = start.ancestors().find(|p| p.join("templates").is_dir()) {
            return found.to_path_buf();
        }
    }
    cwd
}

pub(crate) fn jobs_dir() -> PathBuf {
    match std::env::var_os("SPRITEWAFFLE_JOBS").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => root().join("jobs"),
    }
}

pub(crate) fn comfy_url() -> String {
    std::env::var("SPRITEWAFFLE_COMFY").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| COMFY_DEFAULT.into())
}

/// GET a small JSON document over plain HTTP. Errors are sentences a person can read.
fn http_get_json(url: &str, path: &str) -> Result<Value, String> {
    let host = url.strip_prefix("http://").ok_or("only http:// addresses are supported")?.trim_end_matches('/');
    let address = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let socket = address.to_socket_addrs().map_err(|e| format!("cannot resolve {address}: {e}"))?
        .next().ok_or(format!("cannot resolve {address}"))?;
    let mut stream = TcpStream::connect_timeout(&socket, COMFY_WAIT).map_err(|_| "nothing is listening there".to_string())?;
    stream.set_read_timeout(Some(COMFY_WAIT)).ok();
    stream.set_write_timeout(Some(COMFY_WAIT)).ok();
    let silent = "it is running but did not answer within 3 seconds; it may be busy";
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {host}\r\nAccept: application/json\r\n\r\n").map_err(|_| silent.to_string())?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).map_err(|_| silent.to_string())?;
    let text = String::from_utf8_lossy(&reply);
    let (head, body) = text.split_once("\r\n\r\n").ok_or("the answer was not HTTP")?;
    if !head.lines().next().unwrap_or("").contains(" 200") {
        return Err(format!("it answered {}", head.lines().next().unwrap_or("nothing")));
    }
    serde_json::from_str(body).map_err(|_| "the answer was not JSON; is this ComfyUI?".to_string())
}

#[derive(Serialize)]
struct Comfy {
    url: String,
    ok: bool,
    version: Option<String>,
    detail: String,
}

#[derive(Serialize)]
struct Machine {
    comfy: Comfy,
    home: String,
    jobs_path: String,
    jobs_found: bool,
    jobs: usize,
    version: &'static str,
}

fn comfy() -> Comfy {
    let url = comfy_url();
    match http_get_json(&url, "/system_stats") {
        Ok(stats) => {
            let system = &stats["system"];
            let version = system["comfyui_version"].as_str().map(str::to_string);
            let gpu = stats["devices"][0]["name"].as_str().unwrap_or("no GPU reported");
            Comfy { ok: version.is_some(), detail: format!("Attached to the one already running. {gpu}."), version, url }
        }
        Err(why) => Comfy { ok: false, version: None, detail: format!("Not reachable: {why}."), url },
    }
}

/// What the Start screen shows about this machine. Read-only.
#[tauri::command(async)]
fn machine() -> Machine {
    let dir = jobs_dir();
    Machine {
        comfy: comfy(),
        home: root().display().to_string(),
        jobs_path: dir.display().to_string(),
        jobs_found: dir.is_dir(),
        jobs: sw_job::folders_with_jobs(&dir).len(),
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[derive(Serialize)]
struct Asset {
    character: String,
    job_id: String,
    /// The list row as the Python app gives it: asset_type, project, tags, stages, base, item...
    row: Value,
    /// The guided next step (characters and bodies); `{"done": true, "text": ""}` for the rest.
    next: Value,
    /// One line saying where the job stands.
    standing: String,
    /// The picture that stands for the job, relative to its folder; the window asks for it as `job://`.
    picture: Option<String>,
    problem: Option<String>,
}

/// Where a job stands, in words. Guided jobs: their next step. The others have no guided path, so
/// this says what their stages are, as they are.
fn standing(row: &Value, next: &Value) -> String {
    if let Some(title) = next["title"].as_str() {
        return match next["done"].as_bool() {
            Some(true) => "Done: exported".into(),
            _ => format!("Step {} of {}: {title}", next["step"], next["of"]),
        };
    }
    let mut whole = Vec::new();                                 // "anchor approved"
    let mut groups: Vec<(String, usize)> = Vec::new();          // "effect:burst" and "effect:loop" -> ("effect", 2)
    for (key, status) in row["stages"].as_object().into_iter().flatten() {
        match key.split_once(':') {
            None => whole.push(format!("{key} {}", status.as_str().unwrap_or("?"))),
            Some((group, _)) => match groups.iter_mut().find(|g| g.0 == group) {
                Some(found) => found.1 += 1,
                None => groups.push((group.to_string(), 1)),
            },
        }
    }
    whole.extend(groups.into_iter().map(|(group, n)| format!("{n} {group} step{}", if n == 1 { "" } else { "s" })));
    if whole.is_empty() { "nothing made yet".into() } else { whole.join(", ") }
}

fn asset(dir: &Path, tasks: &[Value], character: String, job_id: String, job: Result<Job, String>) -> Asset {
    let picture = view::thumbnail(&dir.join(&character).join(&job_id));
    match job {
        Ok(job) => {
            let (row, next) = (job.row(), guide::next_step(&job, tasks));
            Asset { standing: standing(&row, &next), row, next, picture, problem: None, character, job_id }
        }
        Err(why) => Asset { row: Value::Null, next: Value::Null, standing: why.clone(), picture, problem: Some(why), character, job_id },
    }
}

/// Every job on disk, read as it is. Nothing is written.
#[tauri::command(async)]
fn library() -> Vec<Asset> {
    library_at(&jobs_dir())
}

pub(crate) fn library_at(dir: &Path) -> Vec<Asset> {
    let tasks = sw_job::queue::list(dir);
    sw_job::list(dir).into_iter().map(|(c, j, job)| asset(dir, &tasks, c, j, job)).collect()
}

pub(crate) fn profiles_dir() -> PathBuf {
    root().join("profiles")
}

/// One job opened: its list entry, what it holds (anchor, facings, clips) and what was asked for it.
#[tauri::command(async)]
fn job(character: String, job_id: String) -> Result<Value, String> {
    job_at(&jobs_dir(), character, job_id)
}

pub(crate) fn job_at(dir: &Path, character: String, job_id: String) -> Result<Value, String> {
    if !sw_job::plain(&character) || !sw_job::plain(&job_id) {
        return Err(format!("no job {character}/{job_id}"));
    }
    let opened = Job::open(dir.join(&character).join(&job_id)).map_err(|why| format!("{character}/{job_id}: {why}"))?;
    let holds = view::job_view(&opened, &profiles_dir());
    let (inputs, export) = (opened.inputs().clone(), opened.stages()["export:character"].clone());
    let tasks = sw_job::queue::list(dir);
    let busy: Vec<Value> = sw_job::queue::busy(&tasks, &opened.root).into_iter().cloned().collect();
    // what each stage warned about when it ran (a facing that drifted, a lopsided anchor)
    let warnings: serde_json::Map<String, Value> = opened.stages().as_object().into_iter().flatten()
        .filter(|(_, stage)| stage["warnings"].as_array().is_some_and(|w| !w.is_empty()))
        .map(|(name, stage)| (name.clone(), stage["warnings"].clone()))
        .collect();
    Ok(serde_json::json!({"asset": asset(dir, &tasks, character, job_id, Ok(opened)), "holds": holds, "inputs": inputs, "export": export, "busy": busy, "warnings": warnings}))
}

/// `%41` to `A`. A path that is not valid UTF-8 after decoding is refused by the caller.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `job://localhost/<character>/<job>/<path inside the job>.png`: the bytes of that picture, or why not.
fn job_picture(path: &str) -> Result<Vec<u8>, String> {
    let path = percent_decode(path.trim_start_matches('/')).ok_or("no picture: the address is not readable")?;
    let mut parts = path.splitn(3, '/');
    let (character, job_id, rel) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let file = view::picture_file(&jobs_dir(), character, job_id, rel)?;
    std::fs::read(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))
}

fn main() {
    if std::env::args().any(|a| a == "--check") {
        // the same facts as the Start and Library screens: two JSON documents, for a terminal or a test
        println!("{}", serde_json::to_string_pretty(&machine()).unwrap());
        println!("{}", serde_json::to_string_pretty(&library()).unwrap());
        return;
    }
    tauri::Builder::default()
        .register_uri_scheme_protocol("job", |_context, request| {
            let (status, kind, body) = match job_picture(request.uri().path()) {
                Ok(bytes) => (200, "image/png", bytes),
                Err(why) => (404, "text/plain; charset=utf-8", why.into_bytes()),
            };
            tauri::http::Response::builder().status(status).header("Content-Type", kind).header("Cache-Control", "no-store")
                .body(std::borrow::Cow::Owned(body)).expect("a response")
        })
        .manage(edit::Editor::default())
        .invoke_handler(tauri::generate_handler![
            machine, library, job,
            edit::edit_open, edit::edit_new, edit::edit_state, edit::edit_pixels, edit::edit_preview, edit::edit_apply,
            edit::edit_undo, edit::edit_redo, edit::edit_save, edit::edit_to_anchor, edit::edit_open_frame, edit::edit_to_frame,
            timeline::timeline_view, timeline::timeline_edit, timeline::timeline_compare, timeline::timeline_fill,
            work::approve, work::unapprove, work::reroll, work::approve_and_go, work::queue_state, work::run_here,
            agent::agent_state, agent::agent_add, agent::agent_remove, agent::agent_switch, agent::agent_pictures, agent::agent_key, agent::agent_forget_key, agent::agent_choose, agent::agent_ask, agent::agent_stop, agent::agent_chat, agent::agent_answer, agent::agent_new_chat, agent::agent_undo
        ])
        .run(tauri::generate_context!())
        .expect("SpriteWaffle could not open its window");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_port_is_reported_in_words_not_a_panic() {
        let err = http_get_json("http://127.0.0.1:9", "/system_stats").unwrap_err();
        assert_eq!(err, "nothing is listening there");
        assert!(http_get_json("https://127.0.0.1:8188", "/").unwrap_err().contains("only http://"));
    }

    #[test]
    fn where_a_job_stands_is_said_for_every_kind() {
        use serde_json::json;
        let none = json!({"done": true, "text": ""});
        assert_eq!(standing(&json!({"stages": {"anchor": "approved", "facings": "review"}}), &none), "anchor approved, facings review");
        assert_eq!(standing(&json!({"stages": {"effect:burst": "done", "effect:loop": "done"}}), &none), "2 effect steps");
        assert_eq!(standing(&json!({"stages": {}}), &none), "nothing made yet");
        let step = json!({"done": false, "step": 2, "of": 4, "title": "Check the 8 directions"});
        assert_eq!(standing(&json!({"stages": {}}), &step), "Step 2 of 4: Check the 8 directions");
        assert_eq!(standing(&json!({"stages": {}}), &json!({"done": true, "step": 4, "of": 4, "title": "Done"})), "Done: exported");
    }

    #[test]
    fn a_picture_address_with_a_path_in_it_is_refused() {
        assert_eq!(percent_decode("a%20b/%C3%A9.png").as_deref(), Some("a b/é.png"));
        assert_eq!(percent_decode("bad%2"), None);
        assert_eq!(percent_decode("bad%zz"), None);
        for address in ["/hero/v1/..%2F..%2Fsecret.png", "/hero/v1/%2e%2e/x.png", "/../x/y.png", "/hero/_x/a.png", "/hero/v1/job.json", "/hero", "/"] {
            assert!(job_picture(address).unwrap_err().starts_with("no picture"), "{address}");
        }
        assert_eq!(job("..".into(), "x".into()).unwrap_err(), "no job ../x");
    }
}
