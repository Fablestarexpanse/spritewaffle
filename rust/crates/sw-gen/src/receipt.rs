//! Receipts: the exact inputs and output files of a finished write (port of `export/receipt.py`), so a reader
//! can tell whether what is on disk is still what that write made.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::pyjson::dumps;
use sw_job::write;

use crate::clip::hex_sha256;

/// `os.path.relpath(p, root)` with forward slashes: a file outside the job (a library motion's clip) goes up
/// with `..` from the job to the folder both share.
fn rel(root: &Path, p: &Path) -> String {
    let names = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>();
    if let Ok(inside) = p.strip_prefix(root) {
        return names(inside).join("/");
    }
    let (a, b) = (std::path::absolute(root).unwrap_or(root.into()), std::path::absolute(p).unwrap_or(p.into()));
    let (a, b) = (names(&a), names(&b));
    let shared = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if shared == 0 {
        return b.join("/"); // another drive (Python refuses those)
    }
    std::iter::repeat_n("..".to_string(), a.len() - shared).chain(b[shared..].iter().cloned()).collect::<Vec<_>>().join("/")
}

/// `{"settings": ..., "files": {relative path: sha256}}` for the files that exist.
pub fn snapshot(root: &Path, files: &[std::path::PathBuf], settings: Value) -> Value {
    let files: Map<String, Value> = files.iter().filter_map(|p| Some((rel(root, p), json!(hex_sha256(p)?)))).collect();
    json!({"settings": settings, "files": files})
}

/// A version-1 receipt: one marked incomplete, or one with inputs and outputs. None otherwise.
pub fn load(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let record: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    if record["version"] != 1 {
        return None;
    }
    if record["incomplete"] == true {
        return Some(record);
    }
    let (previous, outputs) = (&record["inputs"], &record["outputs"]);
    let ok = previous["files"].is_object() && previous["settings"].is_object()
        && outputs.as_object().is_some_and(|o| !o.is_empty() && o.values().all(Value::is_string));
    ok.then_some(record)
}

/// Python's `==` on JSON values (a whole number equals the same float).
fn py_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (Some(Value::Array(x)), Some(Value::Array(y))) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(Some(p), Some(q))),
        (Some(Value::Object(x)), Some(Value::Object(y))) => x.len() == y.len() && x.iter().all(|(k, v)| py_eq(Some(v), y.get(k))),
        (a, b) => a == b,
    }
}

fn changed(previous: &Value, current: &Value) -> Vec<String> {
    let (p, c) = (previous.as_object().cloned().unwrap_or_default(), current.as_object().cloned().unwrap_or_default());
    let mut names: Vec<String> = p.keys().chain(c.keys()).filter(|k| !py_eq(p.get(*k), c.get(*k))).cloned().collect();
    names.sort();
    names.dedup();
    names
}

/// `receipt.input_changes`: the input files and the settings that differ, each sorted.
pub fn input_changes(previous: &Value, current: &Value) -> (Vec<String>, Vec<String>) {
    (changed(&previous["files"], &current["files"]), changed(&previous["settings"], &current["settings"]))
}

/// Mark a write as begun: a reader sees "incomplete" until `save` replaces it. Keeps the last outputs so the
/// next write can still prune what it made.
pub fn incomplete(path: &Path) -> Result<(), String> {
    let outputs = load(path).map(|r| r["outputs"].clone()).filter(|o| !o.is_null()).unwrap_or(json!({}));
    write::replace(path, &dumps(&json!({"version": 1, "incomplete": true, "outputs": outputs}), None))
}

/// The finished write: its inputs and the sha256 of every file it made, by path inside `out_dir`.
pub fn save(path: &Path, out_dir: &Path, inputs: &Value, files: &[PathBuf]) -> Result<(), String> {
    let mut outputs = Map::new();
    for file in files {
        let digest = hex_sha256(file).ok_or("An export file disappeared before the bundle finished. Export again.")?;
        outputs.insert(rel(out_dir, file), json!(digest));
    }
    if outputs.is_empty() {
        return Err("An export file disappeared before the bundle finished. Export again.".into());
    }
    write::replace(path, &dumps(&json!({"version": 1, "options": {}, "inputs": inputs, "outputs": outputs}), Some(2)))
}

/// Remove frames the previous write made that this one did not, when their bytes are still what it made.
pub fn prune_exported_frames(out_dir: &Path, previous: &Value, files: &[PathBuf]) {
    let Some(recorded) = previous["outputs"].as_object() else { return };
    let expected: Vec<String> = files.iter().map(|f| rel(out_dir, f)).collect();
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let frame_dirs: Vec<PathBuf> = files.iter().filter(|f| f.parent().is_some_and(|d| d.file_name().is_some_and(|n| n == "frames")))
        .filter_map(|f| f.parent().map(canon)).collect();
    for (name, want) in recorded {
        if expected.contains(name) {
            continue;
        }
        let path = out_dir.join(name);
        let in_frames = path.parent().is_some_and(|d| frame_dirs.contains(&canon(d)));
        if path.extension().is_some_and(|e| e == "png") && in_frames && want.as_str().is_some() && hex_sha256(&path).as_deref() == want.as_str() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// `receipt.compare`: what changed since the receipt was written.
pub fn compare(record: &Value, out_dir: &Path, current: &Value) -> Value {
    let changed_inputs = changed(&record["inputs"]["files"], &current["files"]);
    let settings_changed = changed(&record["inputs"]["settings"], &current["settings"]);
    let resolved = std::fs::canonicalize(out_dir).unwrap_or_else(|_| out_dir.to_path_buf());
    let mut changed_outputs: Vec<String> = record["outputs"].as_object().into_iter().flatten().filter(|(name, want)| {
        let path = std::fs::canonicalize(out_dir.join(name.as_str())).unwrap_or_else(|_| out_dir.join(name.as_str()));
        !path.starts_with(&resolved) || path == resolved || hex_sha256(&path).as_deref() != want.as_str()
    }).map(|(name, _)| name.clone()).collect();
    changed_outputs.sort();
    let stale = !changed_inputs.is_empty() || !settings_changed.is_empty() || !changed_outputs.is_empty();
    json!({"status": if stale { "stale" } else { "current" }, "changed_inputs": changed_inputs, "settings_changed": settings_changed,
           "changed_outputs": changed_outputs})
}
