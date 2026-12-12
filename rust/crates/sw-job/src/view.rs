//! What a job holds, for the Job screen: its anchor, its eight facings and its animation clips.
//! Port of the reading parts of the Python job page (`ui/server.py` `job`, `core/profile.py`
//! `resolve`/`fps`, `core/processing.py` `active_sets`, `frames/video.py` `colour_frames`).
//! Read-only. Paths in the result are relative to the job folder, with `/`.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::{plain, Job};

/// The order the facings are shown in, as the Python job page.
pub const FACINGS: [&str; 8] = ["S", "E", "N", "W", "SE", "NE", "NW", "SW"];

/// The standard profiles that exist without a file (`core/profile.py` STANDARD).
const STANDARD: [&str; 7] = ["std-16", "std-24", "std-32", "default", "std-64", "std-96", "std-128"];

fn default_fps(action: &str) -> i64 {
    match action {
        "idle" => 8,
        "run" => 14,
        _ => 12,                                                // walk, attack and anything unnamed
    }
}

/// Frames per second of `action` under the job's profile, as `resolve(name).fps(action)`.
/// The error is the Python one: `no profile 'x' (looked in <dir>)`.
pub fn fps(profiles: &Path, profile: Option<&str>, action: &str) -> Result<i64, String> {
    let name = profile.filter(|n| !n.is_empty());
    let named = |n: &str| profiles.join(format!("{n}.json"));
    let file = match name {
        None => return Ok(default_fps(action)),
        Some(n) if STANDARD.contains(&n) && !named(n).exists() => return Ok(default_fps(action)),
        Some(n) if n.ends_with(".json") && Path::new(n).exists() => PathBuf::from(n),
        Some(n) if named(n).exists() => named(n),
        Some(n) => return Err(format!("no profile '{n}' (looked in {})", profiles.display())),
    };
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let saved: Value = serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", file.display()))?;
    Ok(match saved.get("fps_per_action") {
        None => default_fps(action),                            // a profile saved without the field keeps the defaults
        Some(per_action) => per_action[action].as_i64().unwrap_or(12),
    })
}

/// A pixel set's colour frames (`000.png`, `001.png`...), never the per-frame maps (`000_depth.png`).
pub fn colour_frames(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.len() == 7 && n.ends_with(".png") && n[..3].bytes().all(|b| b.is_ascii_digit()))
        .collect();
    names.sort();
    names
}

/// The frame sets of the latest completed processing run (`"12f"`...), or `None` for folders from
/// before processing was tracked.
fn active_sets(pixel_dir: &Path) -> Option<Vec<String>> {
    let report: Value = serde_json::from_str(&std::fs::read_to_string(pixel_dir.join("pixel_report.json")).ok()?).ok()?;
    let tracked = report["processing"].as_object()?;
    let truthy = |v: Option<&Value>| !matches!(v, None | Some(Value::Null) | Some(Value::Bool(false)))
        && v.and_then(Value::as_i64) != Some(0) && v.and_then(Value::as_str) != Some("");
    if tracked.get("version").and_then(Value::as_i64) != Some(1) || truthy(tracked.get("incomplete")) {
        return None;
    }
    let sets = report["sets"].as_object()?;
    Some(sets.keys().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|n| format!("{n}f")).collect())
}

fn subfolders(dir: PathBuf) -> Vec<String> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// Is `rel` there to show? A cut-out cache (`.S.crop.png` beside `S.png`) counts only while it is not
/// older than the picture it was cut from, as in the Python app: after a new anchor it is stale.
fn usable(root: &Path, rel: &str) -> bool {
    let file = root.join(rel);
    if !file.is_file() {
        return false;
    }
    let name = rel.rsplit('/').next().unwrap_or_default();
    let Some(stem) = name.strip_prefix('.').and_then(|n| n.split_once(".crop")).map(|(stem, _)| stem) else {
        return true;
    };
    let changed = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
    match (changed(&file), changed(&file.with_file_name(format!("{stem}.png")))) {
        (Some(cache), Some(source)) => cache >= source,
        _ => false,
    }
}

fn first_file(root: &Path, candidates: &[String]) -> Value {
    candidates.iter().find(|rel| usable(root, rel)).map_or(Value::Null, |rel| json!(rel))
}

/// The anchor, the facings and the clips of `job`. `profiles` is the folder that holds the saved profiles.
pub fn job_view(job: &Job, profiles: &Path) -> Value {
    let root = &job.root;
    let report: Value = std::fs::read_to_string(root.join("02_facings").join("facings_report.json")).ok()
        .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let facings: Vec<Value> = FACINGS.iter().map(|f| {
        let has = root.join("02_facings").join(format!("{f}.png")).is_file();
        // the cut-out the Python app caches next to the picture, when it is there
        let picture = if has { first_file(root, &[format!("02_facings/.{f}.crop.png"), format!("02_facings/{f}.png")]) } else { Value::Null };
        // how far it is from the anchor in colour and height, as the facings run measured it
        let drift = report["facings"].get(*f).filter(|d| d.is_object()).cloned().unwrap_or(Value::Null);
        json!({"facing": f, "picture": picture, "mirrored": report["mirrored"].get(*f).is_some(), "drift": drift})
    }).collect();

    let mut pairs: Vec<(String, String)> = Vec::new();          // a clip shows when it has a raw render or finished frames
    for top in ["03_actions", "04_pixel"] {
        for facing in subfolders(root.join(top)) {
            for action in subfolders(root.join(top).join(&facing)) {
                pairs.push((facing.clone(), action));
            }
        }
    }
    pairs.sort();
    pairs.dedup();
    let profile = job.inputs()["profile"].as_str();
    let clips: Vec<Value> = pairs.into_iter().map(|(facing, action)| {
        let pixel_dir = root.join("04_pixel").join(&facing).join(&action);
        let active = active_sets(&pixel_dir);
        let mut sets = Map::new();
        for n in ["12f", "24f"] {
            let frames = match &active {
                Some(active) if !active.iter().any(|a| a == n) => Vec::new(),
                _ => colour_frames(&pixel_dir.join(n).join("frames")),
            };
            sets.insert(n.into(), json!({"has_frames": !frames.is_empty(), "frames": frames}));
        }
        let (speed, problem) = match fps(profiles, profile, &action) {
            Ok(speed) => (json!(speed), Value::Null),
            Err(why) => (Value::Null, json!(why)),
        };
        let stage = |kind: &str| job.stages()[format!("{kind}:{facing}/{action}")]["status"].clone();
        json!({"facing": facing, "action": action, "status": stage("action"), "qa": stage("qa"),
               "has_clip": root.join("03_actions").join(&facing).join(&action).join("raw.mp4").is_file(),
               "fps": speed, "fps_problem": problem, "sets": sets})
    }).collect();

    let has_anchor = root.join("01_anchor").join("anchor.png").is_file();
    json!({
        "anchor": if has_anchor { first_file(root, &["01_anchor/.anchor.crop.png".into(), "01_anchor/anchor.png".into()]) } else { Value::Null },
        "facings": facings,
        "clips": clips,
    })
}

/// The picture that stands for a job in a list: the cut-out thumbnails the Python app caches, then the
/// plain pictures. Relative to the job folder.
pub fn thumbnail(root: &Path) -> Option<String> {
    ["02_facings/.S.crop128.png", "01_anchor/.anchor.crop128.png", "02_facings/S.png", "01_anchor/anchor.png", "01_anchor/item.png"]
        .iter().find(|rel| usable(root, rel)).map(|rel| rel.to_string())
}

/// The file of one picture inside one job, for showing it. Refuses anything that is not a `.png`
/// inside that job's folder: a path with `..`, a drive, a backslash, or a store or hidden job name.
pub fn picture_file(base: &Path, character: &str, job_id: &str, rel: &str) -> Result<PathBuf, String> {
    let refused = || format!("no picture {character}/{job_id}/{rel}");
    let part_ok = |p: &str| !p.is_empty() && p != "." && p != ".." && !p.contains(['\\', ':', '\0']);
    if !plain(character) || !plain(job_id) || !rel.to_ascii_lowercase().ends_with(".png") || !rel.split('/').all(part_ok) {
        return Err(refused());
    }
    let path = rel.split('/').fold(base.join(character).join(job_id), |p, part| p.join(part));
    if path.is_file() { Ok(path) } else { Err(refused()) }
}
