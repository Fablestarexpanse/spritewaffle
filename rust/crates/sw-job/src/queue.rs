//! The task queue on disk (`<jobs>/_queue/*.json`), as core/queue.py keeps it: reading it, and adding
//! a task to it. The tasks are run by the Python worker (`spritewaffle ui` or `spritewaffle worker`);
//! nothing here runs one. A task this writes is the task `Queue.submit` writes.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::Job;

/// The stages the Rust app may queue. Python knows more; they are added here as their gates are ported.
pub const STAGES: [&str; 11] = ["anchor", "facings", "extract", "select", "pixelize", "qa", "export", "mirror", "sway", "flow", "fill"];
/// Of those, the ones that draw on ComfyUI (Python's `GPU_STAGES`); the rest run on the processor.
pub const GPU_STAGES: [&str; 3] = ["anchor", "facings", "fill"];

pub fn folder(jobs: &Path) -> PathBuf {
    jobs.join("_queue")
}

/// Every task, oldest first. Files that are not tasks are skipped.
pub fn list(jobs: &Path) -> Vec<Value> {
    let mut tasks: Vec<Value> = std::fs::read_dir(folder(jobs)).into_iter().flatten().flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| serde_json::from_str::<Value>(&std::fs::read_to_string(p).ok()?).ok())
        .filter(|t| t.is_object() && t.get("seq").is_some())
        .collect();
    // whole numbers: two tasks a nanosecond apart are the same number as floats
    tasks.sort_by_key(|t| t["seq"].as_u64().unwrap_or_else(|| t["seq"].as_f64().unwrap_or(0.0) as u64));
    tasks
}

/// The worker that holds the queue's lock, as its lock file says ("pid 1234 since 2026-12-07T10:00:00"),
/// or `None`. A worker that crashed leaves its lock behind, so this is "was running", not "is running".
pub fn worker(jobs: &Path) -> Option<String> {
    std::fs::read_to_string(folder(jobs).join("worker.lock")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// The queued or running tasks of one job.
pub fn busy<'a>(tasks: &'a [Value], root: &Path) -> Vec<&'a Value> {
    let same = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let root = same(root);
    tasks.iter()
        .filter(|t| t["job"].as_str().is_some_and(|p| same(Path::new(p)) == root))
        .filter(|t| matches!(t["status"].as_str(), Some("queued" | "running")))
        .collect()
}

fn nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// Ten hex digits no other task has, like Python's `uuid4().hex[:10]`.
fn new_id(folder: &Path) -> String {
    loop {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(nanos());
        let id = format!("{:016x}", h.finish())[..10].to_string();
        if !folder.join(format!("{id}.json")).exists() {
            return id;
        }
    }
}

/// Add a task for `job` (its folder). Refuses a stage this app does not queue yet, a job that cannot be
/// read, and the project-reference arguments (their checks are not ported).
pub fn submit(jobs: &Path, job: &Path, stage: &str, args: Map<String, Value>, profile: Option<&str>) -> Result<Value, String> {
    if !STAGES.contains(&stage) {
        return Err(format!("the app cannot queue {stage} yet; it queues: {}", STAGES.join(", ")));
    }
    if args.keys().any(|k| k.starts_with("project_reference")) {
        return Err("a project reference cannot be chosen from this app yet".into());
    }
    Job::open(job)?;
    let folder = folder(jobs);
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let id = new_id(&folder);
    let task = json!({
        "id": id, "seq": nanos() as u64, "job": job.display().to_string(), "stage": stage, "resource": if GPU_STAGES.contains(&stage) { "gpu" } else { "cpu" },
        "args": args, "profile": profile, "after": [], "status": "queued",
        "created": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
        "started": null, "finished": null, "error": null, "result": null,
    });
    let path = folder.join(format!("{id}.json"));
    // written under another name first: the worker reads every *.json it finds
    let tmp = folder.join(format!("{id}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_string_pretty(&task).expect("JSON values always print")).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(task)
}
