//! Draw one animation clip on ComfyUI: port of `generate.action` with `resolve_action_spec` and `variant.layers`.
//!
//! Transition pose (rule 5) from the approved facing, then an H3 clip: FL2VA from the transition pose to itself
//! (a loop) or to the facing (a one-shot), or I2V when the action changes the character ("end": "free"). A frozen
//! FL2VA clip (rule 7) is kept aside and drawn again as I2V. Then the clip's frames are read (`video::extract`) and
//! the clip waits for a person ("review"). The AI prompt writer (a new action's text written by Qwen) stays with the
//! Python worker: `mine` says no to an action that needs it.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_frames::cv::Img;
use sw_job::worker::Failed;
use sw_job::{write, Job};

use crate::still::{self, Render};
use crate::{prompt, pyunicode};

pub const TRANSITION_SLOT: &str = "transition_pose";
pub const FL2VA_SLOT: &str = "h3_action_fl2va";
pub const I2V_SLOT: &str = "h3_action_i2v";

/// Python's truthiness of a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn str_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
}

/// The person's own text for this action, without empty fields (Python keeps what is not None or "").
fn override_of(inputs: &Value, action: &str) -> Map<String, Value> {
    inputs.get("action_overrides").filter(|o| truthy(o)).and_then(|o| o.get(action)).filter(|o| truthy(o)).and_then(Value::as_object)
        .map(|o| o.iter().filter(|(_, v)| !(v.is_null() || *v == "")).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
}

fn cached(inputs: &Value, action: &str) -> Option<Value> {
    inputs.get("action_specs").filter(|s| truthy(s)).and_then(|s| s.get(action)).filter(|s| truthy(s)).cloned()
}

/// Whether the app can draw this action itself: everything but a new spec from the AI prompt writer.
pub fn mine(job: &Job, args: &Map<String, Value>) -> bool {
    let (inputs, action) = (job.inputs(), str_of(args.get("action")).unwrap_or_default());
    !override_of(inputs, action).is_empty() || str_of(inputs.get("prompt_writer")) != Some("ai") || cached(inputs, action).is_some()
}

/// Python's `resolve_action_spec` without the AI writer: the person's text, else the preset, else a cached AI spec.
pub fn resolve_spec(job: &Job, action: &str) -> Result<Value, Failed> {
    let inputs = job.inputs();
    let presets = prompt::actions_for(str_of(inputs.get("asset_type")));
    let preset = presets.get(action).cloned();
    let edited = override_of(inputs, action);
    if !edited.is_empty() {
        let base = preset.clone().filter(truthy).or_else(|| cached(inputs, action)).and_then(|b| b.as_object().cloned()).unwrap_or_default();
        let mut spec = base;
        spec.extend(edited);
        spec.insert("source".into(), json!("edited"));
        if !spec.contains_key("cyclic") {
            spec.insert("cyclic".into(), json!(preset.as_ref().is_some_and(|p| truthy(&p["cyclic"]))));
        }
        let missing: Vec<&str> = ["motion", "transition"].into_iter().filter(|k| !spec.get(*k).is_some_and(truthy)).collect();
        if !missing.is_empty() {
            return Err(Failed::for_good(format!("action '{action}' needs {} text (Animations -> Prompts)", missing.join(" and "))));
        }
        return Ok(Value::Object(spec));
    }
    if str_of(inputs.get("prompt_writer")) != Some("ai") {
        return preset.ok_or_else(|| {
            let mut known: Vec<String> = presets.as_object().map(|p| p.keys().map(|k| crate::timeline::py_repr(k)).collect()).unwrap_or_default();
            known.sort();
            Failed::for_good(format!("no preset for action '{action}'; known: [{}] (turn on the AI prompt writer for new actions)", known.join(", ")))
        });
    }
    cached(inputs, action).ok_or_else(|| Failed::for_good(format!("the AI prompt writer has not written '{action}' yet; the SpriteWaffle worker writes it")))
}

/// Python's `variant.layers`'s `name`: an item description cut to its name ("the brown leather armor vest").
fn item_name(description: &str) -> String {
    const CUT: [&str; 7] = ["featuring", "with", "detailed", "decorated", "adorned", "that", "which"];
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let chars: Vec<(usize, char)> = description.char_indices().collect();
    let mut end = description.len();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        if c == ',' {
            end = at;
            break;
        }
        if pyunicode::is_space(c) {
            let mut j = i;
            while j < chars.len() && pyunicode::is_space(chars[j].1) {
                j += 1;
            }
            let rest = &description[chars.get(j).map_or(description.len(), |x| x.0)..];
            if CUT.iter().any(|k| rest.starts_with(k) && !rest[k.len()..].chars().next().is_some_and(word)) {
                end = at;
                break;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    let head = description[..end].trim_matches(pyunicode::is_space);
    for article in ["a", "an", "the"] {
        if head.len() > article.len() && head.is_char_boundary(article.len()) && head[..article.len()].eq_ignore_ascii_case(article) {
            let rest = &head[article.len()..];
            if rest.chars().next().is_some_and(pyunicode::is_space) {
                return rest.trim_start_matches(pyunicode::is_space).to_string();
            }
        }
    }
    head.to_string()
}

fn base_of(job: &Job) -> Option<Job> {
    let b = str_of(job.inputs().get("base_job")).filter(|b| !b.is_empty())?;
    Path::new(b).join("job.json").exists().then(|| Job::open(b).ok()).flatten()
}

/// Python's `variant.layers`: (top item, clothes under it) for an item fitted over another fitted item.
pub fn layers(job: &Job) -> (String, Vec<String>) {
    let Some(top) = str_of(job.inputs().get("item_description")).filter(|d| !d.is_empty()) else { return (String::new(), vec![]) };
    let top = item_name(top);
    let (mut under, mut seen) = (Vec::new(), vec![job.root.display().to_string()]);
    let mut b = base_of(job);
    while let Some(base) = b.filter(|b| !seen.contains(&b.root.display().to_string())) {
        seen.push(base.root.display().to_string());
        let inputs = base.inputs();
        if let Some(d) = str_of(inputs.get("item_description")).filter(|d| !d.is_empty()) {
            under.push(format!("the {}", item_name(d)));
        } else if str_of(inputs.get("asset_type")) == Some("base_body") {
            under.push("a plain grey sleeveless undershirt, plain grey knee-length shorts and simple brown cloth shoes".to_string());
            break;
        }
        b = base_of(&base);
    }
    if under.first().is_some_and(|u| u.starts_with("the ")) { (top, under) } else { (String::new(), vec![]) }
}

fn plain(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '\0'])
}

fn frames_of(clip: &Path) -> Result<Vec<Img>, Failed> {
    let mut frames = Vec::new();
    crate::video::frames(clip, |f| {
        frames.push(f);
        Ok(())
    }).map_err(Failed::for_good)?;
    Ok(frames)
}

/// The `action` stage: one clip for `facing`, made ready for picking frames. Arguments as Python's queue:
/// `facing`, `action`, `seconds` (2.0), `mode` (fl2va or i2v), `seed`. Gives the action report.
pub fn action(job: &Job, profiles_dir: &Path, render: &mut dyn Render, args: &Map<String, Value>) -> Result<Value, Failed> {
    let facing = str_of(args.get("facing")).unwrap_or_default();
    let name = str_of(args.get("action")).unwrap_or_default();
    let seconds_value = args.get("seconds").cloned().unwrap_or(json!(2.0));
    let seconds = seconds_value.as_f64().ok_or_else(|| Failed::for_good("seconds must be a number"))?;
    let mut mode = str_of(args.get("mode")).unwrap_or("fl2va").to_string();
    let seed = args.get("seed").and_then(Value::as_u64);
    // Python's `styles.use`
    let style = still::text(job.inputs().get("style")).unwrap_or("pixel");
    prompt::style(style).map_err(Failed::for_good)?;
    // Python's `require_approved` (a RuntimeError there, so the queue tries again)
    let status = job.status("facings");
    if status != Some("approved") {
        return Err(Failed::this_time(format!("stage 'facings' is {}; approve it first", status.filter(|s| !s.is_empty()).unwrap_or("not run yet"))));
    }
    let spec = resolve_spec(job, name)?;
    // checked before anything is drawn (Python finds a bad name only when reading the frames, and an unknown
    // mode not at all)
    if !plain(facing) || !plain(name) {
        return Err(Failed::for_good("Facing and action must each be a single name."));
    }
    if !["fl2va", "i2v"].contains(&mode.as_str()) {
        return Err(Failed::for_good(format!("mode must be fl2va or i2v, not {mode}")));
    }
    let face = job.root.join("02_facings").join(format!("{facing}.png"));
    if !face.exists() {
        return Err(Failed::for_good(format!("facing {facing} not generated")));
    }
    let d = job.root.join("03_actions").join(facing).join(name);
    std::fs::create_dir_all(&d).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", d.display())))?;
    let mut shown = Map::new();
    for k in ["motion", "transition", "sound", "cyclic"] {
        if let Some(v) = spec.get(k) {
            shown.insert(k.into(), v.clone());
        }
    }
    shown.insert("writer".into(), spec.get("writer").cloned().unwrap_or(json!("template")));
    let mut report = Map::from_iter([("facing".to_string(), json!(facing)), ("action".into(), json!(name)), ("mode".into(), json!(mode)),
                                     ("seconds".into(), seconds_value), ("spec".into(), Value::Object(shown))]);
    let key = |k: &str| spec.get(k).ok_or_else(|| Failed::for_good(crate::timeline::py_repr(k)));
    let seed_of = || json!(seed.unwrap_or_else(still::seed));

    let mut first = face.clone();
    if truthy(key("transition")?) {
        first = d.join("transition.png");
        let words = prompt::transition(facing, &spec, style).map_err(Failed::for_good)?;
        let values = Map::from_iter([("prompt".to_string(), json!(words)), ("ref_images".into(), json!([face.display().to_string()])), ("seed".into(), seed_of())]);
        still::run(job, profiles_dir, render, TRANSITION_SLOT, values, &format!("03_actions/{facing}/{name}/transition.png"))?;
    }
    // a fitted top layer (cloak) hides what is under it; the clip is told, unless the person wrote the text
    let outfit = if spec.get("source") != Some(&json!("edited")) { let (top, under) = layers(job); prompt::outfit_line(&top, &under) } else { String::new() };
    if !outfit.is_empty() {
        report.insert("outfit".into(), json!(outfit));
    }
    let cyclic = truthy(key("cyclic")?);
    let last: PathBuf = if cyclic { first.clone() } else { face.clone() };
    let frames = (seconds * 24.0).round_ties_even() as i64;
    let raw = d.join("raw.mp4");
    if spec.get("end") == Some(&json!("free")) && !cyclic {
        // the action changes the character (a thrown shield is gone): ending on the facing would put it back
        mode = "i2v".into();
        report.insert("end".into(), json!("free (no last frame)"));
    }
    if mode == "fl2va" {
        let words = prompt::action_video(facing, seconds, true, &spec, &outfit, style).map_err(Failed::for_good)?;
        let values = Map::from_iter([("prompt".to_string(), json!(words)), ("first_frame".into(), json!(first.display().to_string())),
                                     ("last_frame".into(), json!(last.display().to_string())), ("frames".into(), json!(frames)), ("seed".into(), seed_of())]);
        still::run_video(job, render, FL2VA_SLOT, values, &raw)?;
        let (frozen, diff) = sw_frames::analysis::is_frozen(&frames_of(&raw)?, 1.5);
        report.insert("fl2va_frozen".into(), json!({"frozen": frozen, "mean_diff": sw_pixel::np::py_round(diff, 3)}));
        if frozen {
            // rule 7: the same first and last frame can freeze the clip
            let kept = d.join("raw_frozen_fl2va.mp4");
            let _ = std::fs::remove_file(&kept);
            std::fs::rename(&raw, &kept).map_err(|e| Failed::this_time(format!("cannot keep the frozen clip: {e}")))?;
            mode = "i2v".into();
            report.insert("fallback".into(), json!("frozen FL2VA -> regenerated as I2V; ending picked from footage (loop search)"));
        }
    }
    if mode == "i2v" {
        let words = prompt::action_video(facing, seconds, false, &spec, &outfit, style).map_err(Failed::for_good)?;
        let values = Map::from_iter([("prompt".to_string(), json!(words)), ("first_frame".into(), json!(first.display().to_string())),
                                     ("frames".into(), json!(frames)), ("seed".into(), seed_of())]);
        still::run_video(job, render, I2V_SLOT, values, &raw)?;
    }
    let extract_args = Map::from_iter([("video".to_string(), json!(raw.display().to_string())), ("facing".into(), json!(facing)), ("action".into(), json!(name))]);
    let extracted = crate::video::extract(job, &extract_args)?;
    let frozen = extracted["frozen"].clone();
    report.insert("extract".into(), extracted);
    report.insert("mode_used".into(), json!(mode));
    let report = Value::Object(report);
    write::replace(&d.join("action_report.json"), &sw_job::pyjson::dumps(&report, Some(2))).map_err(Failed::this_time)?;
    write::set_stage(&job.root, &format!("action:{facing}/{name}"), "review", Map::from_iter([("mode".to_string(), json!(mode)), ("frozen".into(), frozen)]))
        .map_err(Failed::this_time)?;
    Ok(report)
}
