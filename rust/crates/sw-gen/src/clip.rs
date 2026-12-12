//! The clip stages that run on the processor, one at a time as they are ported (port of the clip half of
//! `core/stages.py`). So far: `select`, which picks the 12- and 24-frame sets from a clip's extracted frames.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_frames::cv::Img;
use sw_frames::picker;
use sw_job::worker::Failed;
use sw_job::{write, Job};

/// Actions that loop unless their own report says otherwise (Python's `CYCLIC`).
pub const CYCLIC: [&str; 4] = ["idle", "walk", "run", "march"];

/// The facing and action of a task: its arguments, else the job's last ones (Python's `_ctx`).
pub(crate) fn facing_action(job: &Job, args: &Map<String, Value>) -> Result<(String, String), Failed> {
    let pick = |key: &str| args.get(key).and_then(Value::as_str).or(job.inputs()[key].as_str()).filter(|v| !v.is_empty()).map(str::to_string);
    let (Some(facing), Some(action)) = (pick("facing"), pick("action")) else {
        return Err(Failed::for_good("facing/action unknown: pass --facing/--action or run extract first"));
    };
    if [&facing, &action].iter().any(|n| !sw_job::plain(n)) {
        return Err(Failed::for_good("Facing and action must each be a single name."));
    }
    Ok((facing, action))
}

pub(crate) fn hex_sha256(path: &Path) -> Option<String> {
    use sha2::Digest;
    let bytes = std::fs::read(path).ok()?;
    Some(sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
}

/// Refuse frames decoded from a clip that has changed since, is gone, or was not fully decoded
/// (Python's `processing.require_extracted`).
pub(crate) fn require_extracted(dir: &Path) -> Result<(), Failed> {
    let Ok(text) = std::fs::read_to_string(dir.join("extracted").join("extraction_report.json")) else { return Ok(()) };
    let Ok(report) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    let source = &report["clip_source"];
    let Some(name) = source["name"].as_str() else { return Ok(()) };
    let named = name.strip_prefix("raw.").is_some_and(|ext| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()));
    let digest = source["sha256"].as_str().filter(|d| d.len() == 64 && d.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    if !named || (source["incomplete"] != true && digest.is_none()) {
        return Ok(()); // not a record Python reads either
    }
    if digest.is_none() || hex_sha256(&dir.join(name)).as_deref() != digest {
        return Err(Failed::for_good(format!("{name} changed, is missing, or was not fully decoded. Re-process frames from the saved clip.")));
    }
    Ok(())
}

/// Whether the action loops: its own report's `spec.cyclic`, else whether it is one of `CYCLIC`.
fn loops(dir: &Path, action: &str) -> bool {
    let spec = std::fs::read_to_string(dir.join("action_report.json")).ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|r| r["spec"]["cyclic"].clone()).unwrap_or(Value::Null);
    match spec {
        Value::Null => CYCLIC.contains(&action),
        v => v.as_bool().unwrap_or_else(|| v.as_i64().is_some_and(|n| n != 0)),
    }
}

/// `selection_report.json` of a pick: its range, loop, keys, what was dropped, warnings and each set's frames.
pub(crate) fn selection_report(picked: &picker::Picked, looped: bool) -> Value {
    let sets: Map<String, Value> = picked.sets.iter().map(|(n, sel)| (n.to_string(), json!(sel.indices.iter().zip(&sel.reasons).enumerate()
        .map(|(out, (source, reason))| json!({"out": out, "source": source, "reason": reason})).collect::<Vec<_>>()))).collect();
    json!({
        "start": picked.start, "end": picked.end, "loop": looped, "loop_seam": picked.loop_seam,
        "keys": picked.keys.iter().map(|(k, why)| json!({"source": k, "reason": why})).collect::<Vec<_>>(),
        "dropped": picked.dropped.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<Map<_, _>>(),
        "warnings": picked.warnings,
        "sets": sets,
    })
}

/// The `select` stage: pick the 12- and 24-frame sets (or the frames in `indices`) from
/// `03_actions/<facing>/<action>/extracted`, write them to `selected_<n>f/` and `selection_report.json`.
/// `loop` in the arguments overrides the action's own setting.
pub fn select(job: &Job, args: &Map<String, Value>) -> Result<Value, Failed> {
    let (facing, action) = facing_action(job, args)?;
    let dir = job.root.join("03_actions").join(&facing).join(&action);
    require_extracted(&dir)?;
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir.join("extracted")).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
    paths.retain(|p| p.extension().is_some_and(|e| e == "png"));
    paths.sort();
    if paths.is_empty() {
        return Err(Failed::for_good(format!("no extracted frames for {facing}/{action}: extract the clip first")));
    }
    let frames: Vec<Img> = paths.iter().map(|p| Img::read(p)).collect::<Result<_, _>>().map_err(Failed::for_good)?;
    let looped = match args.get("loop") {
        Some(Value::Bool(b)) => *b,
        _ => loops(&dir, &action),
    };
    let clip = picker::analyse(&frames);
    let manual = args.get("indices").and_then(Value::as_str);
    let picked = picker::select(&clip, &[12, 24], looped, manual).map_err(Failed::for_good)?;

    for (n, sel) in &picked.sets {
        let folder = dir.join(format!("selected_{n}f"));
        if folder.exists() {
            std::fs::remove_dir_all(&folder).map_err(|e| Failed::this_time(format!("cannot clear {}: {e}", folder.display())))?;
        }
        std::fs::create_dir_all(&folder).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", folder.display())))?;
        for (out, source) in sel.indices.iter().enumerate() {
            frames[*source].write(&folder.join(format!("{out:03}_src{source:05}.png"))).map_err(Failed::this_time)?;
        }
    }
    let report = selection_report(&picked, looped);
    let sets = report["sets"].as_object().cloned().unwrap_or_default();
    let text = serde_json::to_string_pretty(&report).expect("plain JSON");
    std::fs::write(dir.join("selection_report.json"), text).map_err(|e| Failed::this_time(format!("cannot write the selection report: {e}")))?;
    let info = Map::from_iter([("sets".to_string(), json!(sets.keys().collect::<Vec<_>>())), ("warnings".to_string(), json!(picked.warnings))]);
    write::set_stage(&job.root, &format!("select:{facing}/{action}"), "done", info).map_err(Failed::this_time)?;
    Ok(report)
}
