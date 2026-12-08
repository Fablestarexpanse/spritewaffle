//! The queue's worker (port of `Worker` in core/queue.py): one worker per queue through a lock file,
//! tasks left running by a dead worker go back to waiting, a task waits for the tasks it comes after,
//! a failed GPU task is tried once more with a new seed.
//!
//! Two differences from Python, on purpose:
//! - one task at a time (Python runs one GPU and two CPU tasks side by side);
//! - a task whose stage this worker has no code for is left waiting, not failed, so the Python worker
//!   can still run it. Python fails a stage it does not know.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{queue, Job};

/// A failed render is tried once more, with a new seed.
pub const GPU_RETRIES: u64 = 1;

/// Why a stage failed. `retry` is false for what a second try cannot fix (bad input, a missing file,
/// a wrong setting): Python's `NO_RETRY` errors.
#[derive(Debug)]
pub struct Failed {
    pub message: String,
    pub retry: bool,
}

impl Failed {
    pub fn for_good(message: impl Into<String>) -> Failed {
        Failed { message: message.into(), retry: false }
    }
    pub fn this_time(message: impl Into<String>) -> Failed {
        Failed { message: message.into(), retry: true }
    }
}

/// The code of one stage: the job and the task's arguments in, the task's result out.
/// A stage's code: it gets the job and the whole task (`args`, `profile`, ...).
pub type Stage = Box<dyn Fn(&Job, &Value) -> Result<Value, Failed>>;

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Is a process with this id running?
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: plain Win32 calls on a handle this function opens and closes itself.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(handle, &mut code);
            CloseHandle(handle);
            ok != 0 && code == 259 // STILL_ACTIVE
        }
    }
    #[cfg(not(windows))]
    {
        Path::new("/proc").join(pid.to_string()).exists()
    }
}

fn lock_file(jobs: &Path) -> PathBuf {
    queue::folder(jobs).join("worker.lock")
}

/// The process id a lock file names, if it reads "pid <n> ...".
fn holder(jobs: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(lock_file(jobs)).ok()?;
    let mut words = text.split_whitespace();
    (words.next() == Some("pid")).then(|| words.next()?.parse().ok()).flatten()
}

/// Take the queue's lock. Refuses while another live process holds it, unless `force`.
/// A lock left by a process that is gone is replaced.
pub fn acquire(jobs: &Path, force: bool) -> Result<(), String> {
    let path = lock_file(jobs);
    std::fs::create_dir_all(queue::folder(jobs)).map_err(|e| format!("cannot make the queue folder: {e}"))?;
    let me = std::process::id();
    let write = || std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("pid {me} since {}", now()).as_bytes()));
    if write().is_ok() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let pid = holder(jobs).unwrap_or(0);
    if !force && pid != me && pid_alive(pid) {
        return Err(format!("another worker holds {} ({}); stop it first", path.display(), text.split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    std::fs::remove_file(&path).map_err(|e| format!("cannot replace {}: {e}", path.display()))?;
    write().map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// True while the lock file still names this process. A worker that lost the lock must stop claiming tasks.
pub fn owns(jobs: &Path) -> bool {
    holder(jobs) == Some(std::process::id())
}

/// Give the lock back. Never removes another worker's lock.
pub fn release(jobs: &Path) {
    if owns(jobs) {
        let _ = std::fs::remove_file(lock_file(jobs));
    }
}

/// Change fields of one task file and give the task back.
pub fn update(jobs: &Path, id: &str, fields: Value) -> Result<Value, String> {
    let path = queue::folder(jobs).join(format!("{id}.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read task {id}: {e}"))?;
    let mut task: Value = serde_json::from_str(&text).map_err(|e| format!("task {id} cannot be read: {e}"))?;
    for (key, value) in fields.as_object().into_iter().flatten() {
        task[key] = value.clone();
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&task).expect("JSON values always print")).map_err(|e| format!("cannot write task {id}: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("cannot write task {id}: {e}"))?;
    Ok(task)
}

/// Tasks left "running" by a worker that is gone go back to waiting. Call only while holding the lock.
pub fn recover(jobs: &Path) -> Result<usize, String> {
    let stale: Vec<Value> = queue::list(jobs).into_iter().filter(|t| t["status"] == "running").collect();
    for task in &stale {
        update(jobs, task["id"].as_str().unwrap_or_default(), json!({"status": "queued", "started": null, "error": "re-queued after worker restart"}))?;
    }
    Ok(stale.len())
}

/// May `task` start? `(false, Some(why))` when a task it comes after failed or was cancelled.
/// A task it comes after that is no longer on disk had finished and was cleared.
fn ready(jobs: &Path, task: &Value) -> (bool, Option<String>) {
    for after in task["after"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let path = queue::folder(jobs).join(format!("{after}.json"));
        let Some(other) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
        match other["status"].as_str() {
            Some(status @ ("failed" | "cancelled")) => return (false, Some(format!("blocked: dependency {after} {status}"))),
            Some("done") => {}
            _ => return (false, None),
        }
    }
    (true, None)
}

/// Keep the last 20 durations of each stage, as Python does, for estimates.
fn record_time(jobs: &Path, stage: &str, seconds: f64) {
    let path = queue::folder(jobs).join("timings.txt"); // not *.json: those are read as tasks
    let mut all: Value = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut list = all[stage].as_array().cloned().unwrap_or_default();
    list.push(json!((seconds * 10.0).round() / 10.0));
    let from = list.len().saturating_sub(20);
    all[stage] = Value::Array(list[from..].to_vec());
    let _ = std::fs::write(path, all.to_string());
}

/// Run `task` (already marked running) and write how it ended.
fn execute(jobs: &Path, stages: &HashMap<&str, Stage>, task: &Value) -> Result<Value, String> {
    let id = task["id"].as_str().unwrap_or_default();
    let args = task["args"].as_object().cloned().unwrap_or_default();
    let started = std::time::Instant::now();
    let outcome = match Job::open(task["job"].as_str().unwrap_or_default()) {
        Err(why) => Err(Failed::for_good(why)),
        Ok(job) => stages[task["stage"].as_str().unwrap_or_default()](&job, task),
    };
    match outcome {
        Ok(result) => {
            let done = update(jobs, id, json!({"status": "done", "finished": now(), "result": result}))?;
            record_time(jobs, task["stage"].as_str().unwrap_or_default(), started.elapsed().as_secs_f64());
            Ok(done)
        }
        Err(failed) => {
            let attempt = task["attempt"].as_u64().unwrap_or(1);
            if task["resource"] == "gpu" && attempt <= GPU_RETRIES && failed.retry {
                let mut again = args;
                again.remove("seed"); // a new seed on the retry
                return update(jobs, id, json!({"status": "queued", "started": null, "attempt": attempt + 1, "args": again,
                    "error": format!("attempt {attempt} failed, retrying with a new seed: {}", failed.message)}));
            }
            update(jobs, id, json!({"status": "failed", "finished": now(), "error": failed.message}))
        }
    }
}

/// Run the first waiting task that may start and that `stages` has code for. Gives the task as it
/// ended (done, failed, or waiting again for its retry), or `None` when nothing could be started.
/// Tasks whose dependency failed are marked failed on the way, as Python does.
/// Does nothing unless this process holds the queue's lock.
pub fn run_one(jobs: &Path, stages: &HashMap<&str, Stage>) -> Result<Option<Value>, String> {
    run_one_of(jobs, stages, &|_| true)
}

/// As `run_one`, but only tasks `mine` says yes to. The others stay queued, untouched, for a worker
/// that can do them (Python's): a stage is ported one kind of task at a time.
pub fn run_one_of(jobs: &Path, stages: &HashMap<&str, Stage>, mine: &dyn Fn(&Value) -> bool) -> Result<Option<Value>, String> {
    if !owns(jobs) {
        return Ok(None);
    }
    for task in queue::list(jobs).into_iter().filter(|t| t["status"] == "queued") {
        let id = task["id"].as_str().unwrap_or_default();
        match ready(jobs, &task) {
            (_, Some(why)) => {
                update(jobs, id, json!({"status": "failed", "finished": now(), "error": why}))?;
            }
            (true, None) if stages.contains_key(task["stage"].as_str().unwrap_or_default()) && mine(&task) => {
                let running = update(jobs, id, json!({"status": "running", "started": now()}))?;
                return execute(jobs, stages, &running).map(Some);
            }
            _ => {}
        }
    }
    Ok(None)
}

/// Run tasks until none can be started. Gives how many ended (a retry counts each time).
pub fn run_until_idle(jobs: &Path, stages: &HashMap<&str, Stage>) -> Result<usize, String> {
    let mut ended = 0;
    while run_one(jobs, stages)?.is_some() {
        ended += 1;
    }
    Ok(ended)
}
