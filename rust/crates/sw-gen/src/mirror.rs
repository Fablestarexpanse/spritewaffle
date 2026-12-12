//! The `mirror` stage: make a facing's action by flipping an already processed facing (by default its mirror
//! partner, W from E), the same pixels and no render (port of `core/stages.mirror_action`). Warns when the anchor
//! is not symmetric, since details swap sides. Leaves the action in review; nothing here approves it.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::Rgba;

use crate::clip::facing_action;
use crate::export::{mirror_frames, pixel_report, require_current, status};
use crate::pixel::{read_png, write_sets};
use crate::profile::Profile;

/// `stages.MIRROR_OF`: the facing each one is flipped from.
pub fn partner(facing: &str) -> Option<&'static str> {
    Some(match facing {
        "W" => "E", "NW" => "NE", "SW" => "SE", "E" => "W", "NE" => "NW", "SE" => "SW",
        _ => return None,
    })
}

/// Whether the app's worker takes a mirror task: its clip resolves and the source's frames are ones this app can
/// check (not made by flow, which stays with Python).
pub fn mine(job: &Job, args: &Map<String, Value>) -> bool {
    let Ok((facing, action)) = facing_action(job, args) else { return false };
    let source = args.get("source").and_then(Value::as_str).filter(|s| !s.is_empty()).or(partner(&facing));
    source.is_none_or(|s| crate::export::checkable(job, s, &action))
}

fn this_time(e: impl std::fmt::Display) -> Failed {
    Failed::this_time(e.to_string())
}

/// `processing.validate_mirror`: follow the chain of mirrored sources; refuse one that comes back round.
fn validate(job: &Job, facing: &str, action: &str, source: &str) -> Result<(), Failed> {
    let bad_name = || Failed::for_good("Facing and action must each be a single name.");
    let mut seen = vec![json!(facing)];
    let mut source = json!(source);
    while source.is_string() && !seen.contains(&source) {
        seen.push(source.clone());
        let report = pixel_report(job, &source, action).map_err(|_| bad_name())?.unwrap_or_else(|| json!({}));
        if report["method"] != "mirror" {
            return Ok(());
        }
        source = report.get("source").cloned().unwrap_or(Value::Null);
    }
    if !source.is_string() {
        return Err(Failed::for_good("A mirrored action is missing a valid source facing."));
    }
    Err(Failed::for_good(format!("Mirroring {facing}/{action} from this source would create a cycle.")))
}

fn flip(img: &Rgba) -> Rgba {
    let mut px = Vec::with_capacity(img.px.len());
    for y in 0..img.h {
        for x in (0..img.w).rev() {
            px.extend_from_slice(&img.px[(y * img.w + x) * 4..(y * img.w + x + 1) * 4]);
        }
    }
    Rgba { w: img.w, h: img.h, px }
}

fn colour(h: &str) -> Option<[u8; 3]> {
    let h = h.strip_prefix('#').filter(|h| h.len() == 6)?;
    let at = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([at(0)?, at(2)?, at(4)?])
}

/// The `mirror` stage. Arguments: `facing`, `action`, optional `source` (default: the facing's mirror partner).
pub fn mirror(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    if !profile.mirror_allowed {
        return Err(Failed::for_good(format!("profile '{}' has mirror_allowed = false", profile.name)));
    }
    let (facing, action) = facing_action(job, args)?;
    let source = match args.get("source").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(s) => s.to_string(),
        None => partner(&facing).ok_or_else(|| Failed::for_good(format!("facing {facing} has no mirror partner")))?.to_string(),
    };
    validate(job, &facing, &action, &source)?;
    require_current(&status(job, profile, &json!(source), &action, &[]), &format!("{source}/{action}"))?;
    let (before, frame_paths, selection) = mirror_frames(job, &json!(source), &action)
        .map_err(|_| Failed::for_good(format!("{action} {source} is not pixelized yet.")))?;
    let rep = &before["settings"];
    let palette: Option<Vec<[u8; 3]>> = match rep["palette"].as_array() {
        Some(list) if !list.is_empty() => Some(list.iter().map(|h| h.as_str().and_then(colour))
            .collect::<Option<_>>().ok_or_else(|| Failed::for_good("the mirror source's palette is not a list of colours"))?),
        _ => None, // a full-colour style
    };
    let mut sets = vec![];
    for (n, paths) in frame_paths {
        let frames: Vec<Rgba> = paths.iter().map(|p| read_png(p).map(|f| flip(&f))).collect::<Result<_, _>>().map_err(Failed::for_good)?;
        let sources = rep["sources"][&n].as_array().cloned().unwrap_or_default();
        sets.push((n, frames, sources));
    }
    let mut warnings: Vec<String> = vec![];
    let anchor = job.root.join("01_anchor").join("anchor.png");
    if anchor.exists() {
        if crate::measure::asymmetry(&crate::measure::Rgba::keyed(&anchor).map_err(Failed::for_good)?).2 {
            warnings.push("anchor is asymmetric: details swap sides in the mirrored facing".into());
        }
    }
    let d = job.root.join("03_actions").join(&facing).join(&action);
    std::fs::create_dir_all(&d).map_err(|e| this_time(format!("cannot make {}: {e}", d.display())))?;
    if selection.exists() {
        std::fs::copy(&selection, d.join("selection_report.json")).map_err(|e| this_time(format!("cannot copy the selection report: {e}")))?;
    }
    let cell = rep["cell"].as_u64().filter(|c| *c > 0).unwrap_or(profile.cell_size as u64) as usize;
    let info = Map::from_iter([
        ("grid".to_string(), rep["grid"].clone()), ("style".to_string(), rep["style"].clone()),
        ("method".to_string(), json!("mirror")), ("source".to_string(), json!(source)),
        ("processing".to_string(), json!({"version": 1, "inputs": before})),
    ]);
    let out = job.root.join("04_pixel").join(&facing).join(&action);
    let mut info = write_sets(&out, cell, profile.cell_size as usize, sets, palette.as_deref(), info)?;
    let clip = format!("{facing}/{action}");
    require_current(&status(job, profile, &json!(facing), &action, &[]), &clip)?;
    let report = json!({"mode_used": "mirror", "source": source, "facing": facing, "action": action, "warnings": warnings});
    write_text(&d.join("action_report.json"), &dumps(&report, Some(2)))?;
    let stage = Map::from_iter([("mode".to_string(), json!("mirror")), ("source".to_string(), json!(source)), ("warnings".to_string(), json!(warnings))]);
    write::set_stage(&job.root, &format!("action:{clip}"), "review", stage).map_err(this_time)?;
    info.insert("warnings".into(), json!(warnings));
    Ok(Value::Object(info))
}

pub(crate) fn write_text(path: &Path, text: &str) -> Result<(), Failed> {
    std::fs::write(path, text).map_err(|e| this_time(format!("cannot write {}: {e}", path.display())))
}
