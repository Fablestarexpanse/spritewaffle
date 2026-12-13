//! The task queue on disk (`<jobs>/_queue/*.json`), as core/queue.py keeps it: reading it, and adding
//! a task to it. The tasks are run by the Python worker (`spritewaffle ui` or `spritewaffle worker`);
//! nothing here runs one. A task this writes is the task `Queue.submit` writes.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::Job;

/// The stages the Rust app may queue. Python knows more; they are added here as their gates are ported.
pub const STAGES: [&str; 17] = ["anchor", "facings", "extract", "select", "pixelize", "qa", "export", "mirror", "sway", "flow", "fill", "action", "transfer", "bridge", "sheet", "ortho", "stack"];
/// Of those, the ones that draw on ComfyUI (Python's `GPU_STAGES`); the rest run on the processor.
pub const GPU_STAGES: [&str; 8] = ["anchor", "facings", "fill", "action", "transfer", "bridge", "sheet", "ortho"];
/// What follows a drawn clip (Python's `POST_ACTION`).
pub const POST_ACTION: [&str; 4] = ["select", "pixelize", "qa", "export"];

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
    submit_after(jobs, job, stage, args, profile, &[])
}

/// `submit`, the task waiting for the tasks `after` names (Python's `after`): refused when one is not in the queue.
pub fn submit_after(jobs: &Path, job: &Path, stage: &str, args: Map<String, Value>, profile: Option<&str>, after: &[String]) -> Result<Value, String> {
    if !STAGES.contains(&stage) {
        return Err(format!("the app cannot queue {stage} yet; it queues: {}", STAGES.join(", ")));
    }
    if args.keys().any(|k| k.starts_with("project_reference")) {
        return Err("a project reference cannot be chosen from this app yet".into());
    }
    Job::open(job)?;
    let folder = folder(jobs);
    if let Some(a) = after.iter().find(|a| !folder.join(format!("{a}.json")).exists()) {
        return Err(format!("unknown task in after: {a}"));
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let id = new_id(&folder);
    let task = json!({
        "id": id, "seq": nanos() as u64, "job": job.display().to_string(), "stage": stage, "resource": if GPU_STAGES.contains(&stage) { "gpu" } else { "cpu" },
        "args": args, "profile": profile, "after": after, "status": "queued",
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

/// Facing and its mirror partner (Python's `stages.MIRROR_OF`).
const MIRROR_OF: [(&str, &str); 6] = [("W", "E"), ("NW", "NE"), ("SW", "SE"), ("E", "W"), ("NE", "NW"), ("SE", "SW")];

fn mirror_of(f: &str) -> Option<&'static str> {
    MIRROR_OF.iter().find(|(a, _)| *a == f).map(|(_, b)| *b)
}

fn args_of(pairs: &[(&str, &str)]) -> Map<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
}

/// Facings whose current pixel art for `action` is a mirror of `facing` (Python's `Queue._mirrored_from`).
fn mirrored_from(job: &Path, facing: &str, action: &str) -> Vec<String> {
    let plain = |n: &str| !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '\0']);
    if !plain(facing) || !plain(action) {
        return vec![];
    }
    ["W", "NW", "SW", "E", "NE", "SE"].into_iter().filter(|f| {
        let report = std::fs::read(job.join("04_pixel").join(f).join(action).join("pixel_report.json")).ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
        report["method"] == "mirror" && report["source"] == facing && *f != facing
    }).map(str::to_string).collect()
}

/// One drawn clip and what follows it (Python's `submit_action_pipeline` with `generate`): action, then select,
/// pixelize, qa and export, each after the one before; then the facings mirrored from this one are mirrored again.
/// A `motion` (a library name) in `action_args` moves the facing with it instead: `method` "tara" (the default) draws
/// it on ComfyUI (`transfer`, then the same four), "flow" moves the facing's pixels (`flow`, which picks and
/// pixelizes itself, then qa and export; only `counts` and `loop` are passed on).
pub fn submit_action_pipeline(jobs: &Path, job: &Path, facing: &str, action: &str, profile: Option<&str>, action_args: &Map<String, Value>) -> Result<Vec<Value>, String> {
    let mut action_args = action_args.clone();
    let named = |v: Option<Value>| v.filter(|v| !matches!(v, Value::Null | Value::Bool(false)) && *v != "" && v.as_f64() != Some(0.0)
                                               && !v.as_array().is_some_and(Vec::is_empty) && !v.as_object().is_some_and(Map::is_empty));
    if action_args.remove("generate").is_some_and(|g| named(Some(g)).is_none()) {
        return Err("redoing a clip without drawing it is planned by the SpriteWaffle browser app only for now".into());
    }
    let motion = named(action_args.remove("motion"));
    let method = action_args.remove("method");
    let base = args_of(&[("facing", facing), ("action", action)]);
    let mut args = base.clone();
    let (stage, post): (&str, &[&str]) = match &motion {
        Some(m) if method.as_ref().is_some_and(|x| x == "flow") => {
            args.insert("motion".into(), m.clone());
            args.extend(["counts", "loop"].into_iter().filter_map(|k| action_args.get(k).map(|v| (k.to_string(), v.clone()))));
            ("flow", &["qa", "export"])
        }
        Some(m) => {
            args.insert("motion".into(), m.clone());
            args.extend(action_args);
            ("transfer", &POST_ACTION)
        }
        None => {
            args.extend(action_args);
            ("action", &POST_ACTION)
        }
    };
    let mut tasks = vec![submit(jobs, job, stage, args, profile)?];
    let id = |t: &Value| vec![t["id"].as_str().unwrap_or_default().to_string()];
    for &stage in post {
        let prev = id(tasks.last().unwrap());
        tasks.push(submit_after(jobs, job, stage, base.clone(), profile, &prev)?);
    }
    for f in mirrored_from(job, facing, action) {
        for stage in ["mirror", "qa", "export"] {
            let mut args = args_of(&[("facing", &f), ("action", action)]);
            if stage == "mirror" {
                args.insert("source".into(), json!(facing));
            }
            let prev = id(tasks.last().unwrap());
            tasks.push(submit_after(jobs, job, stage, args, profile, &prev)?);
        }
    }
    Ok(tasks)
}

/// Every facing x action (Python's `Queue.submit_animate`). With `mirror`, W/NW/SW whose partner is also asked for
/// are flipped from the partner's pixel art after its pixelize task instead of drawn; each still gets its own qa and
/// export. The job's mirror policy plans this: legacy (none set) and none here; the others are refused (their
/// plan uses the angle tables, not ported).
pub fn submit_animate(jobs: &Path, job: &Path, facings: &[String], actions: &[String], profile: Option<&str>, mirror: bool,
                      action_args: &Map<String, Value>) -> Result<Vec<Value>, String> {
    if facings.is_empty() || actions.is_empty() {
        return Err("pick at least one facing and one action".into());
    }
    let opened = Job::open(job)?;
    let policy = opened.inputs()["mirror_policy"].as_str().filter(|p| !p.is_empty()).unwrap_or("legacy").to_string();
    let flip: Vec<(String, String)> = match policy.as_str() {
        "legacy" => facings.iter().filter(|f| mirror && ["W", "NW", "SW"].contains(&f.as_str()))
            .filter_map(|f| mirror_of(f).filter(|m| facings.iter().any(|x| x == m)).map(|m| (f.clone(), m.to_string()))).collect(),
        "none" => vec![],
        other => return Err(format!("this job's mirror policy ({other}) is planned by the SpriteWaffle browser app only for now")),
    };
    let mut tasks = Vec::new();
    for action in actions {
        let mut pix_task: Vec<(String, String)> = Vec::new();
        let mut render: Vec<String> = facings.iter().filter(|f| !flip.iter().any(|(m, _)| m == *f)).cloned().collect();
        for (_, src) in &flip {
            if !render.contains(src) && !job.join("04_pixel").join(src).join(action).join("pixel_report.json").exists() {
                render.push(src.clone());
            }
        }
        for f in &render {
            let chain = submit_action_pipeline(jobs, job, f, action, profile, action_args)?;
            let pix = chain.iter().find(|t| t["stage"] == "pixelize" || t["stage"] == "flow").and_then(|t| t["id"].as_str()).unwrap_or_default();
            pix_task.push((f.clone(), pix.to_string()));
            tasks.extend(chain);
        }
        for (f, src) in &flip {
            let after: Vec<String> = pix_task.iter().filter(|(p, _)| p == src).map(|(_, id)| id.clone()).collect();
            let m = submit_after(jobs, job, "mirror", args_of(&[("facing", f), ("action", action), ("source", src)]), profile, &after)?;
            let q = submit_after(jobs, job, "qa", args_of(&[("facing", f), ("action", action)]), profile, &[m["id"].as_str().unwrap_or_default().to_string()])?;
            let e = submit_after(jobs, job, "export", args_of(&[("facing", f), ("action", action)]), profile, &[q["id"].as_str().unwrap_or_default().to_string()])?;
            tasks.extend([m, q, e]);
        }
    }
    Ok(tasks)
}
