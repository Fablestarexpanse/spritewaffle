//! Receipts: the exact inputs and output files of a finished write (port of `export/receipt.py`), so a reader
//! can tell whether what is on disk is still what that write made.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::clip::hex_sha256;

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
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
