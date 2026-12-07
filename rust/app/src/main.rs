//! SpriteWaffle studio, the desktop app. The window is the UI in `ui/`; everything it shows comes
//! from the commands here. Nothing in this file starts, stops or changes ComfyUI: it only asks.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

const COMFY_DEFAULT: &str = "http://127.0.0.1:8188";
const COMFY_WAIT: Duration = Duration::from_secs(3);

/// The project root, as `spritewaffle/paths.py`: `$SPRITEWAFFLE_HOME`, else the nearest folder
/// above the program or the current directory that holds `templates/`, else the current directory.
fn root() -> PathBuf {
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

fn jobs_dir() -> PathBuf {
    match std::env::var_os("SPRITEWAFFLE_JOBS").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => root().join("jobs"),
    }
}

fn comfy_url() -> String {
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
        jobs: job_folders(&dir).len(),
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// A character or job folder name the app will open: not hidden, not a store (`_library`, `_queue`).
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['_', '.']) && !name.contains(['/', '\\', ':']) && name != ".."
}

fn folders(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| plain(n))
        .collect();
    names.sort();
    names
}

/// Every `jobs/<character>/<job>/job.json`, as (character, job).
fn job_folders(dir: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for character in folders(dir) {
        for job in folders(&dir.join(&character)) {
            if dir.join(&character).join(&job).join("job.json").is_file() {
                found.push((character.clone(), job));
            }
        }
    }
    found
}

#[derive(Serialize)]
struct Asset {
    character: String,
    job_id: String,
    kind: String,
    anchor: String,
    facings: String,
    clips: usize,
    to_check: usize,
    exported: bool,
    has_picture: bool,
    problem: Option<String>,
}

fn status(stages: &Value, key: &str) -> String {
    stages[key]["status"].as_str().unwrap_or("not started").to_string()
}

fn asset(dir: &Path, character: String, job_id: String) -> Asset {
    let folder = dir.join(&character).join(&job_id);
    let read = std::fs::read_to_string(folder.join("job.json")).map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()));
    let (job, problem) = match read {
        Ok(job) => (job, None),
        Err(why) => (Value::Null, Some(format!("job.json cannot be read: {why}"))),
    };
    let stages = &job["stages"];
    let (mut clips, mut to_check) = (0, 0);
    for (key, stage) in stages.as_object().into_iter().flatten() {
        if key.starts_with("action:") {
            clips += 1;
        }
        // a clip's QA result other than "pass" is one a person should look at
        if key.starts_with("qa:") && stage["status"].as_str() != Some("pass") {
            to_check += 1;
        }
    }
    Asset {
        kind: job["inputs"]["asset_type"].as_str().unwrap_or("character").replace('_', " "),
        anchor: status(stages, "anchor"),
        facings: status(stages, "facings"),
        clips,
        to_check,
        exported: stages["export:character"]["status"].as_str() == Some("done"),
        has_picture: picture_path(&folder).is_some(),
        problem,
        character,
        job_id,
    }
}

/// Every job on disk, read as it is. Nothing is written.
#[tauri::command(async)]
fn library() -> Vec<Asset> {
    let dir = jobs_dir();
    job_folders(&dir).into_iter().map(|(c, j)| asset(&dir, c, j)).collect()
}

fn picture_path(folder: &Path) -> Option<PathBuf> {
    [".anchor.crop128.png", "anchor.png"].iter().map(|n| folder.join("01_anchor").join(n)).find(|p| p.is_file())
}

/// The anchor picture of one job, as PNG bytes.
#[tauri::command(async)]
fn picture(character: String, job_id: String) -> Result<tauri::ipc::Response, String> {
    if !plain(&character) || !plain(&job_id) {
        return Err(format!("no job {character}/{job_id}"));
    }
    let path = picture_path(&jobs_dir().join(&character).join(&job_id)).ok_or(format!("{character}/{job_id} has no anchor picture"))?;
    std::fs::read(&path).map(tauri::ipc::Response::new).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn main() {
    if std::env::args().any(|a| a == "--check") {
        // the same facts as the Start screen, for a terminal or a test
        let m = machine();
        println!("{}", serde_json::to_string_pretty(&m).unwrap());
        println!("{} jobs listed", library().len());
        return;
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![machine, library, picture])
        .run(tauri::generate_context!())
        .expect("SpriteWaffle could not open its window");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_hidden_folders_and_paths_are_not_jobs() {
        for ok in ["human", "body1_vest_cloak", "20261207_113539"] {
            assert!(plain(ok), "{ok}");
        }
        for bad in ["", "_library", "_queue", ".git", "..", "a/b", "a\\b", "c:x"] {
            assert!(!plain(bad), "{bad}");
        }
    }

    #[test]
    fn a_closed_port_is_reported_in_words_not_a_panic() {
        let err = http_get_json("http://127.0.0.1:9", "/system_stats").unwrap_err();
        assert_eq!(err, "nothing is listening there");
        assert!(http_get_json("https://127.0.0.1:8188", "/").unwrap_err().contains("only http://"));
    }

    #[test]
    fn jobs_are_listed_from_disk_and_a_broken_one_says_so() {
        let dir = std::env::temp_dir().join(format!("sw-app-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (c, j, text) in [("hero", "a", r#"{"stages":{"anchor":{"status":"approved"},"action:S/idle":{"status":"review"},"qa:S/idle":{"status":"warn"}}}"#),
                             ("hero", "b", "not json"), ("_library", "x", "{}")] {
            std::fs::create_dir_all(dir.join(c).join(j)).unwrap();
            std::fs::write(dir.join(c).join(j).join("job.json"), text).unwrap();
        }
        std::fs::create_dir_all(dir.join("hero").join("no_job_file")).unwrap();
        assert_eq!(job_folders(&dir), [("hero".to_string(), "a".to_string()), ("hero".to_string(), "b".to_string())]);
        let a = asset(&dir, "hero".into(), "a".into());
        assert_eq!((a.anchor.as_str(), a.facings.as_str(), a.clips, a.to_check, a.has_picture), ("approved", "not started", 1, 1, false));
        assert!(asset(&dir, "hero".into(), "b".into()).problem.unwrap().starts_with("job.json cannot be read"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
