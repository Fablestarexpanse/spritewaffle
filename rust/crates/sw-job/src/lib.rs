//! The job model. A job is a folder `<jobs>/<character>/<job_id>/` with a `job.json`
//! (`character`, `job_id`, `inputs`, `stages`, `provenance`, and optionally `project`, `tags`).
//!
//! Everything here reads; nothing writes. The Python code is the reference and
//! `rust/parity/make_job_golden.py` writes the golden file the tests compare against.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

pub mod guide;
pub mod pyjson;
pub mod queue;
pub mod view;
pub mod worker;
pub mod write;

/// A character or job folder name that is a job: not hidden, not a store (`_library`, `_queue`,
/// `_archive`), and not a path.
pub fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(['_', '.']) && !name.contains(['/', '\\', ':']) && name != ".."
}

/// One job on disk, with its `job.json` as read.
pub struct Job {
    pub root: PathBuf,
    pub meta: Value,
}

impl Job {
    /// Open the job in `root`. The error is a sentence: no `job.json`, or one that is not a JSON object.
    pub fn open(root: impl Into<PathBuf>) -> Result<Job, String> {
        let root = root.into();
        let path = root.join("job.json");
        let text = std::fs::read_to_string(&path).map_err(|_| format!("no job.json in {}", root.display()))?;
        let meta: Value = serde_json::from_str(&text).map_err(|e| format!("job.json cannot be read: {e}"))?;
        if !meta.is_object() {
            return Err("job.json cannot be read: it is not an object".into());
        }
        Ok(Job { root, meta })
    }

    pub fn inputs(&self) -> &Value {
        &self.meta["inputs"]
    }

    pub fn stages(&self) -> &Value {
        &self.meta["stages"]
    }

    /// The status of one stage, if it has run.
    pub fn status(&self, stage: &str) -> Option<&str> {
        self.stages()[stage]["status"].as_str()
    }

    /// `inputs.asset_type`; jobs from before asset types are characters.
    pub fn asset_type(&self) -> &str {
        self.inputs()["asset_type"].as_str().unwrap_or("character")
    }

    /// The row the job list shows, as `/api/jobs` gives it (without the thumbnail, which the caller draws).
    pub fn row(&self) -> Value {
        let inputs = self.inputs();
        let parts = |key: &str, n: usize| -> Value {
            match inputs[key].as_str().filter(|s| !s.is_empty()) {
                None => Value::Null,
                Some(path) => {
                    let all: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
                    json!(all[all.len().saturating_sub(n)..].join("/"))
                }
            }
        };
        let stages: Map<String, Value> = self.stages().as_object().into_iter().flatten()
            .map(|(k, v)| (k.clone(), v["status"].clone())).collect();
        let tags: Vec<&str> = self.meta["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        json!({
            "character": self.meta["character"],
            "job_id": self.meta["job_id"],
            "project": self.meta["project"].as_str().unwrap_or(""),
            "tags": tags,
            "asset_type": self.asset_type(),
            "profile": inputs["profile"],
            "style": inputs["style"].as_str().filter(|s| !s.is_empty()).unwrap_or("pixel"),
            "stages": stages,
            "base": parts("base_job", 1),
            "item": parts("item_job", 2),
        })
    }
}

fn folders(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// Every job folder under `base` as (character, job_id): `<base>/<character>/<job_id>/job.json`,
/// leaving out characters whose name starts with `_` (the stores), as the Python list does.
pub fn folders_with_jobs(base: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for character in folders(base).into_iter().filter(|c| !c.starts_with('_')) {
        for job in folders(&base.join(&character)) {
            if base.join(&character).join(&job).join("job.json").is_file() {
                found.push((character.clone(), job));
            }
        }
    }
    found
}

/// The job list: one result per job folder, newest change first. A job whose `job.json` cannot be
/// read is in the list with its error, so it is seen instead of silently missing.
pub fn list(base: &Path) -> Vec<(String, String, Result<Job, String>)> {
    let changed = |c: &str, j: &str| std::fs::metadata(base.join(c).join(j).join("job.json")).and_then(|m| m.modified()).ok();
    let mut found = folders_with_jobs(base);
    found.sort_by(|a, b| changed(&b.0, &b.1).cmp(&changed(&a.0, &a.1)));
    found.into_iter().map(|(c, j)| { let job = Job::open(base.join(&c).join(&j)); (c, j, job) }).collect()
}
