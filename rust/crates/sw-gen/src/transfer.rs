//! Motion transfer on ComfyUI (port of `generate.transfer`, experimental): an approved library motion (TARA, a grey
//! mannequin's clip) is carried onto the job's approved facing by H3, then the clip's frames are read like any
//! action's and the clip waits for a person ("review"). How far the clip's colours stray from the facing is measured;
//! above `MAX_DRIFT` the report warns that the transfer is losing the character.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::np;

use crate::measure::{self, Rgba};
use crate::still::{self, Render};
use crate::{motion, prompt, timeline::py_repr};

pub const SLOT: &str = "h3_tara_transfer";
/// Same line as facing re-rolls (measured best case about 0.35).
pub const MAX_DRIFT: f64 = 0.35;

fn plain(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '\0'])
}

/// Python's `str()` of a JSON value, as an f-string writes it.
fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_f64() => sw_job::pyjson::float(n.as_f64().unwrap_or_default()),
        other => other.to_string(),
    }
}

/// The queue's `transfer` task: `facing`, `action` and `motion` (a library name), `size` (768), `steps` (8), `seed`.
/// Gives the action report.
pub fn transfer(job: &Job, render: &mut dyn Render, args: &Map<String, Value>) -> Result<Value, Failed> {
    let falsy = |v: Option<&Value>| v.is_none_or(|v| matches!(v, Value::Null | Value::Bool(false)) || v == "" || v.as_f64() == Some(0.0)
                                                       || v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(Map::is_empty));
    let missing: Vec<String> = ["facing", "action", "motion"].iter().filter(|k| falsy(args.get(**k))).map(|k| format!("'{k}'")).collect();
    if !missing.is_empty() {
        return Err(Failed::for_good(format!("missing args [{}]", missing.join(", "))));
    }
    let text = |k: &str| args[k].as_str().ok_or_else(|| Failed::for_good(format!("{k} must be text")));
    let (facing, name, motion_name) = (text("facing")?, text("action")?, text("motion")?);
    let size = args.get("size").cloned().unwrap_or(json!(768));
    let steps = args.get("steps").cloned().unwrap_or(json!(8));
    let seed = args.get("seed").and_then(Value::as_u64);
    // Python's `styles.use`
    prompt::style(still::text(job.inputs().get("style")).unwrap_or("pixel")).map_err(Failed::for_good)?;
    // Python's `require_approved` (a RuntimeError there, so the queue tries again)
    let status = job.status("facings");
    if status != Some("approved") {
        return Err(Failed::this_time(format!("stage 'facings' is {}; approve it first", status.filter(|s| !s.is_empty()).unwrap_or("not run yet"))));
    }
    let base = job.root.parent().and_then(Path::parent).unwrap_or(&job.root);
    // an unknown motion is a KeyError in Python, written as its repr
    let guide = motion::get(motion_name, base).map_err(|e| Failed::for_good(if e.starts_with("no motion '") { py_repr(&e) } else { e }))?;
    let status = guide.get("status").ok_or_else(|| Failed::for_good(py_repr("status")))?;
    if status != "approved" {
        return Err(Failed::this_time(format!("motion '{motion_name}' is {}; approve it first", py_str(status))));
    }
    let face = job.root.join("02_facings").join(format!("{facing}.png"));
    if !face.exists() {
        return Err(Failed::for_good(format!("facing {facing} not generated")));
    }
    // checked before anything is drawn (Python makes whatever folder the names point at, and refuses them when reading
    // the frames)
    if !plain(facing) || !plain(name) {
        return Err(Failed::for_good("Facing and action must each be a single name."));
    }
    let d = job.root.join("03_actions").join(facing).join(name);
    std::fs::create_dir_all(&d).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", d.display())))?;
    let raw = d.join("raw.mp4");
    let length = guide.get("frames").ok_or_else(|| Failed::for_good(py_repr("frames")))?;
    let length = length.as_i64().ok_or_else(|| Failed::for_good(format!("the motion's frames must be a whole number, not {length}")))?;
    let frames = length - (length - 5).rem_euclid(17);          // 17n+5, never longer than the clip
    let values = Map::from_iter([("prompt".to_string(), json!(prompt::motion_transfer())), ("ref_images".into(), json!([face.display().to_string()])),
                                 ("ref_video".into(), guide["clip"].clone()), ("frames".into(), json!(frames)), ("width".into(), size.clone()),
                                 ("height".into(), size.clone()), ("steps".into(), steps.clone()), ("seed".into(), json!(seed.unwrap_or_else(still::seed)))]);
    still::run_video(job, render, SLOT, values, &raw)?;
    let face_rgba = Rgba::keyed(&face).map_err(Failed::for_good)?;
    let mut vid = Vec::new();
    crate::video::frames(&raw, |f| {
        vid.push(f);
        Ok(())
    }).map_err(Failed::for_good)?;
    let step = (vid.len() / 7).max(1);
    let drifts: Vec<f64> = vid.iter().step_by(step).map(|f| {
        let frame = Rgba { w: f.w, h: f.h, px: sw_pixel::chroma::key(&f.rgb(), f.w, f.h, false) };
        measure::drift(&face_rgba, &frame).0
    }).collect();
    let Some(most) = drifts.iter().copied().reduce(f64::max) else {
        return Err(Failed::for_good("max() iterable argument is empty"));
    };
    let mean = np::py_round(np::sum(&drifts) / drifts.len() as f64, 3);
    let identity = json!({"mean": mean, "max": np::py_round(most, 3)});
    let mut warnings = Vec::new();
    if mean > MAX_DRIFT {
        warnings.push(json!(format!("identity drift {} > {}: the transfer is losing the character; re-roll (seed) or render with H3",
                                    sw_job::pyjson::float(mean), sw_job::pyjson::float(MAX_DRIFT))));
    }
    let mut report = Map::from_iter([("experimental".to_string(), json!(true)), ("mode_used".into(), json!("tara")), ("facing".into(), json!(facing)),
                                     ("action".into(), json!(name)), ("motion".into(), json!(motion_name)), ("size".into(), size),
                                     ("steps".into(), steps), ("frames".into(), json!(frames)), ("identity_drift".into(), identity.clone()),
                                     ("warnings".into(), json!(warnings))]);
    let extract_args = Map::from_iter([("video".to_string(), json!(raw.display().to_string())), ("facing".into(), json!(facing)), ("action".into(), json!(name))]);
    report.insert("extract".into(), crate::video::extract(job, &extract_args)?);
    let report = Value::Object(report);
    write::replace(&d.join("action_report.json"), &sw_job::pyjson::dumps(&report, Some(2))).map_err(Failed::this_time)?;
    write::set_stage(&job.root, &format!("action:{facing}/{name}"), "review",
                     Map::from_iter([("mode".to_string(), json!("tara")), ("motion".into(), json!(motion_name)),
                                     ("identity_drift".into(), identity), ("warnings".into(), json!(warnings))]))
        .map_err(Failed::this_time)?;
    Ok(report)
}
