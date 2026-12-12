//! The motion library's read half (port of `core/motion.py` `get`): approved driving clips at
//! `<jobs>/_library/motions/<name>/clip.mp4` with `motion.json`. Adding and approving motions stays with Python;
//! approving is a person's call.

use std::path::{Path, PathBuf};

use serde_json::Value;

pub fn library(base: &Path) -> PathBuf {
    base.join("_library").join("motions")
}

/// `motion.get`: the motion's `motion.json` with `method` (None when older) and `clip` (its path) added.
pub fn get(name: &str, base: &Path) -> Result<Value, String> {
    let plain = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !plain {
        return Err("motion name: letters, digits, _ and - only".into());
    }
    let root = library(base);
    let (meta, clip) = (root.join(name).join("motion.json"), root.join(name).join("clip.mp4"));
    // as Python's resolve(): a motion folder that links outside the library is refused
    if let (Ok(r), Ok(d)) = (root.canonicalize(), root.join(name).canonicalize()) {
        if !d.starts_with(&r) {
            return Err("Motion files must stay inside the library.".into());
        }
    }
    if !meta.exists() {
        return Err(format!("no motion '{name}' in the library"));
    }
    let text = std::fs::read_to_string(&meta).map_err(|e| format!("cannot read {}: {e}", meta.display()))?;
    let mut m: Value = serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", meta.display()))?;
    let obj = m.as_object_mut().ok_or_else(|| format!("{} is not an object", meta.display()))?;
    obj.entry("method").or_insert(Value::Null);
    obj.insert("clip".into(), Value::String(clip.to_string_lossy().into_owned()));
    Ok(m)
}
