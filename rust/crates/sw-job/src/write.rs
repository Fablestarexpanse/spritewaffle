//! The first things that write into a job: `job.json` changes (port of `Job.mutate`, `set_stage`,
//! `log_provenance`), kept takes (port of core/takes.py `stash`), and putting a new anchor in.
//!
//! Nothing here approves anything: a new anchor always goes back to waiting for a person.
//! Not guarded against the Python app changing the same `job.json` at the same instant (its lock is
//! inside its own process); the file is replaced whole, so it is never half-written.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::Job;

const ANCHOR: &str = "01_anchor/anchor.png";

pub fn replace(path: &Path, text: &str) -> Result<(), String> {
    replace_bytes(path, text.as_bytes())
}

/// Write a file whole through a temporary file beside it, so a reader never sees half of it.
pub fn replace_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, data).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    for attempt in 0..50 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            // Windows refuses while another program has the file open; it lets go in moments
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 49 => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("cannot write {}: {e}", path.display()));
            }
        }
    }
    unreachable!()
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).expect("JSON values always print")
}

/// Read `job.json`, change it, write it back whole.
pub fn mutate(root: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let mut job = Job::open(root)?;
    change(job.meta.as_object_mut().expect("Job::open only gives objects"));
    replace(&root.join("job.json"), &pretty(&job.meta))
}

fn object<'a>(of: &'a mut Map<String, Value>, key: &str, empty: Value) -> &'a mut Value {
    let slot = of.entry(key).or_insert(Value::Null);
    if slot.is_null() {
        *slot = empty;
    }
    slot
}

/// The folders every job has (Python's `STAGE_DIRS`).
pub const STAGE_DIRS: [&str; 6] = ["01_anchor", "02_facings", "03_actions", "04_pixel", "05_qa", "06_export"];

/// Make a new job outside any project (port of `Job.create` for that case): its folders and a
/// `job.json` with `inputs`, no stages and no provenance. Refuses a name that is not a plain folder
/// name, a job that is already there, and a jobs folder with a `project.json`: a new job there takes
/// its project's style and palette, which only the Python app works out.
pub fn create(jobs: &Path, character: &str, job_id: &str, inputs: Map<String, Value>) -> Result<PathBuf, String> {
    if !crate::plain(character) || !crate::plain(job_id) {
        return Err(format!("{character}/{job_id} is not a name a job can have"));
    }
    if jobs.join("project.json").exists() {
        return Err("this jobs folder has a project; a new job takes its project's style, which only the browser app applies, so make the job there".into());
    }
    let root = jobs.join(character).join(job_id);
    if root.join("job.json").exists() {
        return Err(format!("the job {character}/{job_id} already exists"));
    }
    for dir in STAGE_DIRS {
        std::fs::create_dir_all(root.join(dir)).map_err(|e| format!("cannot make {}: {e}", root.join(dir).display()))?;
    }
    let meta = json!({"character": character, "job_id": job_id, "inputs": inputs, "stages": {}, "provenance": []});
    replace(&root.join("job.json"), &pretty(&meta))?;
    Ok(root)
}

pub fn set_stage(root: &Path, stage: &str, status: &str, info: Map<String, Value>) -> Result<(), String> {
    let time = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    mutate(root, |meta| {
        let mut entry = Map::from_iter([("status".to_string(), json!(status)), ("time".to_string(), json!(time))]);
        entry.extend(info);
        object(meta, "stages", json!({}))[stage] = Value::Object(entry);
    })
}

pub fn log_provenance(root: &Path, output: &str, info: Map<String, Value>) -> Result<(), String> {
    mutate(root, |meta| {
        let mut entry = Map::from_iter([("output".to_string(), json!(output))]);
        entry.extend(info);
        if let Some(list) = object(meta, "provenance", json!([])).as_array_mut() {
            list.push(Value::Object(entry));
        }
    })
}

/// The files a re-roll keeps: the anchor, each facing, each action's raw clip.
fn keepable(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    match parts.as_slice() {
        ["01_anchor", "anchor.png"] => true,
        ["02_facings", file] => file.strip_suffix(".png").is_some_and(|f| crate::view::FACINGS.contains(&f)),
        ["03_actions", .., "raw.mp4"] => true,
        _ => false,
    }
}

fn index(folder: &Path) -> Result<Vec<Value>, String> {
    let path = folder.join("index.json");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} cannot be read: {e}", path.display()))
}

/// The newest provenance entry for one output, without its `output`.
fn latest_provenance(job: &Job, rel: &str) -> Map<String, Value> {
    let entries = job.meta["provenance"].as_array().map(Vec::as_slice).unwrap_or_default();
    entries.iter().rev().filter_map(Value::as_object)
        .find(|e| e.get("output").and_then(Value::as_str).is_some_and(|o| o.replace('\\', "/") == rel)) // older entries use Windows separators
        .map(|e| e.iter().filter(|(k, _)| *k != "output").map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

/// Copy a kept file aside before it is overwritten (`rel` is inside the job, with `/`). Gives the
/// take's path, or `None` when there is no such file or it is not one that is kept.
pub fn stash(root: &Path, rel: &str) -> Result<Option<PathBuf>, String> {
    let path = root.join(rel);
    if !keepable(rel) || !path.is_file() {
        return Ok(None);
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let (stem, suffix) = name.rsplit_once('.').unwrap_or((&name, ""));
    let folder = path.parent().expect("a file in a job has a folder").join("takes");
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let data = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut idx = index(&folder)?;
    for t in &idx {
        // swapping back and forth does not pile up copies
        let old = folder.join(t["take"].as_str().unwrap_or_default());
        if t["of"] == json!(name) && old.is_file() && std::fs::read(&old).is_ok_and(|bytes| bytes == data) {
            return Ok(Some(old));
        }
    }
    let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
    let mut take = folder.join(format!("{stem}_{stamp}.{suffix}"));
    let mut n = 2;
    while take.exists() {
        take = folder.join(format!("{stem}_{stamp}_{n}.{suffix}"));
        n += 1;
    }
    std::fs::copy(&path, &take).map_err(|e| format!("cannot keep {}: {e}", take.display()))?;
    let mut entry = Map::from_iter([
        ("take".to_string(), json!(take.file_name().and_then(|n| n.to_str()))),
        ("of".to_string(), json!(name)),
        ("kept".to_string(), json!(stamp)),
    ]);
    entry.extend(latest_provenance(&Job::open(root)?, rel));
    idx.push(Value::Object(entry));
    replace(&folder.join("index.json"), &pretty(&Value::Array(idx)))?;
    Ok(Some(take))
}

/// Make `png` the job's anchor. The anchor it replaces is kept as a take, and the anchor goes back to
/// waiting for a person. `info` says where the picture came from. Gives the kept take's file name.
pub fn put_anchor(root: &Path, png: &[u8], info: Map<String, Value>) -> Result<Option<String>, String> {
    let job = Job::open(root)?;
    if job.asset_type() == "effect" || root.join("01_tileset").exists() {
        return Err("only a sprite job has an anchor to replace".into());
    }
    let kept = stash(root, ANCHOR)?;
    let dest = root.join(ANCHOR);
    std::fs::create_dir_all(dest.parent().expect("has a folder")).map_err(|e| format!("cannot make 01_anchor: {e}"))?;
    std::fs::write(&dest, png).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
    let source = info.get("source").cloned().unwrap_or(Value::Null);
    log_provenance(root, ANCHOR, info)?;
    set_stage(root, "anchor", "review", Map::from_iter([("source".to_string(), source)]))?;
    Ok(kept.and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string)))
}

/// What a stage holds besides its status and time; an approval keeps it.
fn kept_info(stage: &Value) -> Map<String, Value> {
    stage.as_object().into_iter().flatten().filter(|(k, _)| *k != "status" && *k != "time").map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// A person's approval of a stage that has run (port of `generate.approve`). Only ever called for a
/// person's click: nothing in the app approves by itself.
pub fn approve(root: &Path, stage: &str) -> Result<(), String> {
    let job = Job::open(root)?;
    let Some(now) = job.stages().get(stage) else {
        return Err(format!("stage {stage} has not run"));
    };
    set_stage(root, stage, "approved", kept_info(now))
}

/// Take an approval back (port of `generate.unapprove`): the stage returns to review, nothing is deleted
/// or drawn again. Gives what was already built from it, so the person knows what to look at again.
pub fn unapprove(root: &Path, stage: &str) -> Result<Value, String> {
    let job = Job::open(root)?;
    let now = &job.stages()[stage];
    if now["status"] != "approved" {
        return Err(format!("stage {stage} is not approved"));
    }
    set_stage(root, stage, "review", kept_info(now))?;
    let later: &[&str] = match stage {
        "anchor" => &["facings", "ortho", "stack", "views"],
        "facings" => &["views"],
        _ => &[],
    };
    let mut built: Vec<String> = later.iter().filter(|s| job.stages().get(**s).is_some()).map(|s| s.to_string()).collect();
    if matches!(stage, "anchor" | "facings") {
        let dirs = |p: PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
        let clips = dirs(root.join("03_actions")).flat_map(dirs).count();
        if clips > 0 {
            built.push(format!("{clips} animation clip{}", if clips == 1 { "" } else { "s" }));
        }
    }
    Ok(json!({"stage": stage, "status": "review", "built_from_it": built}))
}
