//! Compare a reprocessed or repositioned frame before saving it as a timeline replacement, or draw the
//! pose between two frames and insert it. Port of `core/frame_repair.py` (`prepare`, `prepare_reposition`,
//! `fill_between`, with `generate.bridge`'s video path).
//!
//! Reprocess redoes one frame from its retained full-size master with the clip's recorded recipe (the
//! smooth scale, or the pixel grid and palette) and placement, so a frame someone spoiled by hand can be
//! made again without reprocessing the whole action. Reposition moves a frame by whole pixels, by hand
//! or so its feet line up with another frame's. Nothing is saved here: `timeline_edit::update` applies a
//! draft only when its fingerprint still matches, so what was compared is what gets saved.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_frames::layout::{foot_point, place_any, Placement};
use sw_frames::smooth;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::grid::Grid;
use sw_pixel::pipeline::{self, Palette, Params};
use sw_pixel::Rgba;

use crate::clip::hex_sha256;
use crate::timeline::Frame;
use crate::timeline_edit::{encode_png, frame_artwork, sha256_hex, Artwork};

pub const DESPILL_MODES: [&str; 3] = ["profile", "all", "edge"];
pub const STALE: &str = "The comparison inputs changed. Please compare again before applying the frame.";
pub const RECIPE_ERROR: &str = "The processed frame has no usable grid, scale, or placement record.";

/// A candidate frame and what it was made from.
pub struct Draft {
    /// The frame as the timeline shows it now.
    pub current: Rgba,
    /// The candidate's pixels and its PNG.
    pub result: Rgba,
    pub candidate: Vec<u8>,
    /// sha256 of the receipt: what was read, the settings, and the candidate.
    pub fingerprint: String,
    pub source_digest: String,
    /// Per pixel, whether the candidate differs from the current frame.
    pub changed: Vec<bool>,
    /// Every file read, with its sha256 then.
    pub inputs: Vec<(PathBuf, String)>,
    pub details: Map<String, Value>,
    /// The receipt the fingerprint hashes, the candidate's digest included.
    pub receipt: Value,
}

impl Draft {
    pub fn changed_pixels(&self) -> usize {
        self.changed.iter().filter(|c| **c).count()
    }

    /// Refuse when any input changed after the comparison.
    pub fn require_current_inputs(&self) -> Result<(), String> {
        if self.inputs.iter().all(|(path, digest)| hex_sha256(path).as_deref() == Some(digest.as_str())) {
            return Ok(());
        }
        Err(STALE.into())
    }

    /// Python's `Draft.view` without the pictures.
    pub fn view(&self) -> Map<String, Value> {
        let mut view = Map::from_iter([
            ("fingerprint".to_string(), json!(self.fingerprint)), ("width".into(), json!(self.current.w)),
            ("height".into(), json!(self.current.h)), ("changed_pixels".into(), json!(self.changed_pixels())),
        ]);
        view.extend(self.details.clone());
        view
    }

    /// White where the candidate differs, clear elsewhere.
    pub fn change_mask(&self) -> Rgba {
        Rgba { w: self.current.w, h: self.current.h, px: self.changed.iter().flat_map(|c| [255, 255, 255, if *c { 255 } else { 0 }]).collect() }
    }
}

/// `json.dumps(v, sort_keys=True)`'s order: every object's keys sorted.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn add_input(inputs: &mut Vec<(PathBuf, String)>, path: PathBuf, digest: String) {
    match inputs.iter_mut().find(|(p, _)| *p == path) {
        Some(slot) => slot.1 = digest,
        None => inputs.push((path, digest)),
    }
}

fn artwork_inputs(frame: &Frame, source_digest: &str) -> Vec<(PathBuf, String)> {
    let mut inputs = vec![(frame.source.clone(), source_digest.to_string())];
    if frame.replaced() {
        let stem = frame.image.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        add_input(&mut inputs, frame.image.clone(), stem);
    }
    inputs
}

fn draft(root: &Path, current: Rgba, result: Rgba, source_digest: String, inputs: Vec<(PathBuf, String)>, details: Map<String, Value>, provenance: Value) -> Draft {
    let changed: Vec<bool> = current.px.chunks_exact(4).zip(result.px.chunks_exact(4)).map(|(a, b)| a != b).collect();
    let candidate = encode_png(&result);
    let receipt = json!({
        "inputs": Map::from_iter(inputs.iter().map(|(p, d)| (rel(root, p), json!(d)))),
        "details": details, "provenance": provenance, "candidate": sha256_hex(&candidate),
    });
    let fingerprint = sha256_hex(sw_job::pyjson::dumps(&sorted(&receipt), None).as_bytes());
    Draft { current, result, candidate, fingerprint, source_digest, changed, inputs, details, receipt }
}

/// A JSON whole number as Python's `type(v) is int` sees it.
fn whole(v: &Value) -> Option<i64> {
    v.as_i64().filter(|_| v.is_i64() || v.is_u64())
}

/// Python's `int(v)` of a JSON number (floats truncate).
fn int_of(v: &Value) -> Option<i64> {
    whole(v).or_else(|| v.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64))
}

fn placement(record: &Value) -> Option<Placement> {
    let scale = record.get("scale")?.as_f64()?;
    let ints = |k: &str, n: usize| -> Option<Vec<i64>> {
        let list = record.get(k)?.as_array()?;
        (list.len() == n).then_some(())?;
        list.iter().map(whole).collect()
    };
    let (crop, paste) = (ints("crop", 4)?, ints("paste", 2)?);
    if !scale.is_finite() || scale <= 0.0 || crop[2].min(crop[3]) <= 0 {
        return None;
    }
    Some(Placement { scale, crop: (crop[0], crop[1], crop[2], crop[3]), paste: (paste[0], paste[1]), pivot: None })
}

/// Python's `_repair_art`: one master made again with the clip's recorded recipe and placement.
pub fn repair_art(master: &Rgba, recipe: &Value, size: (usize, usize), despill: &str, green_gaps: bool) -> Result<Rgba, String> {
    let cell = recipe.get("cell").and_then(Value::as_f64);
    if cell != Some(size.0 as f64) || cell != Some(size.1 as f64) {
        return Err("The recorded cell differs from this processed frame.".into());
    }
    let place = recipe.get("placement").and_then(placement).ok_or(RECIPE_ERROR)?;
    let art = if recipe.get("method").and_then(Value::as_str) == Some("smooth") {
        let scale = recipe.get("scale").and_then(Value::as_f64).filter(|s| s.is_finite() && *s > 0.0).ok_or(RECIPE_ERROR)?;
        smooth::scale_frame(&smooth::key_frame(master, despill == "all", green_gaps, smooth::SPECK_PX), scale)
    } else {
        let grid = recipe.get("grid").filter(|g| g.is_object()).ok_or(RECIPE_ERROR)?;
        let size = grid.get("size").and_then(int_of).ok_or(RECIPE_ERROR)?;
        let ox = grid.get("ox").map_or(Some(0), int_of).ok_or(RECIPE_ERROR)?;
        let oy = grid.get("oy").map_or(Some(0), int_of).ok_or(RECIPE_ERROR)?;
        let scale = grid.get("resample").map_or(Some(1.0), Value::as_f64).ok_or(RECIPE_ERROR)?;
        let palette: Vec<String> = recipe.get("palette").and_then(Value::as_array).map(|l| l.iter().filter_map(|c| c.as_str().map(str::to_string)).collect()).unwrap_or_default();
        if size < 1 || !scale.is_finite() || scale <= 0.0 || palette.is_empty() {
            return Err(RECIPE_ERROR.into());
        }
        // grid.downscale uses the phase modulo the size, as Python's `ox % s`
        let lattice = Grid { size: size as usize, ox: ox.rem_euclid(size) as usize, oy: oy.rem_euclid(size) as usize, confident: true, score: 0.0, source: "override" };
        let params = Params {
            palette: Palette::Fixed(pipeline::colours(&palette).map_err(|_| RECIPE_ERROR)?),
            outline: recipe.get("outline").and_then(Value::as_str).unwrap_or("none").to_string(),
            despill_all: despill == "all",
            green_gaps,
            locked_grid: Some((lattice, scale)),
            ..Params::default()
        };
        pipeline::pixelize(std::slice::from_ref(master), &params)?.rgba(0)
    };
    place_any(&art, &place, size).ok_or_else(|| RECIPE_ERROR.into())
}

/// A master PNG as Python reads it: `convert("RGBA")` when the file is RGBA, else `convert("RGB")` (alpha 255).
fn decode_master(bytes: &[u8]) -> Result<Rgba, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| format!("cannot identify image file: {e}"))?;
    let keep_alpha = reader.info().color_type == png::ColorType::Rgba;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("the master PNG is too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("the master PNG is damaged: {e}"))?;
    buf.truncate(info.buffer_size());
    let px: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], if keep_alpha { p[3] } else { 255 }]).collect(),
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], 255]).collect(),
        png::ColorType::Indexed => return Err("palette not expanded".into()),
    };
    Ok(Rgba { w: info.width as usize, h: info.height as usize, px })
}

/// Python's `str()` of a JSON value in a message.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        other => other.to_string(),
    }
}

fn set_parts(root: &Path, frame_set: &Path) -> Result<(String, String, String), String> {
    let parts: Vec<String> = frame_set.strip_prefix(root.join("04_pixel")).map_err(|_| "The frame set must be inside this job.")?
        .components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    match parts.as_slice() {
        [f, a, s] => Ok((f.clone(), a.clone(), s.clone())),
        _ => Err("The frame set must be inside this job.".into()),
    }
}

/// Python's `prepare`: the frame made again from its retained master. `despill` is profile, all or edge.
pub fn prepare(root: &Path, frame_set: &Path, frame: &str, despill: &Value, profiles_dir: &Path) -> Result<Draft, String> {
    let despill = despill.as_str().filter(|d| DESPILL_MODES.contains(d)).ok_or("Choose profile, all, or edge for green spill cleanup.")?;
    let Artwork { frame: selected, image: current, source_digest, fingerprint: artwork } = frame_artwork(root, frame_set, frame)?;
    if selected.inserted() {
        return Err("An inserted frame has no retained animation master. Edit or replace its pixels instead.".into());
    }
    let (facing, action, set_name) = set_parts(root, frame_set)?;
    let count = set_name.trim_end_matches('f').to_string();
    let source_stem = selected.source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let slot: usize = source_stem.parse().map_err(|_| format!("invalid literal for int() with base 10: {}", crate::timeline::py_repr(&source_stem)))?;
    let job_root = root.canonicalize().map_err(|e| format!("cannot open the job {}: {e}", root.display()))?;
    let mut inputs = artwork_inputs(&selected, &source_digest);
    let mut read = |path: &Path, missing: &str| -> Result<Vec<u8>, String> {
        if let Ok(real) = path.canonicalize() {
            if !real.starts_with(&job_root) {
                return Err("The reprocessing inputs must be inside this job.".into());
            }
        }
        let contents = std::fs::read(path).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { missing.to_string() } else { format!("cannot read {}: {e}", path.display()) })?;
        add_input(&mut inputs, path.to_path_buf(), sha256_hex(&contents));
        Ok(contents)
    };

    let report_path = frame_set.parent().expect("an action folder").join("pixel_report.json");
    let report: Value = serde_json::from_slice(&read(&report_path, "The recorded pixel report is missing.")?).map_err(|e| e.to_string())?;
    if !report.is_object() {
        return Err("The recorded pixel report must be a JSON object.".into());
    }
    let method = report.get("method").unwrap_or(&Value::Null);
    if !(method.is_null() || ["render", "pixelize", "smooth"].iter().any(|m| method == m)) {
        return Err(format!("Single-frame reprocessing is unavailable for {} clips. Reprocess the action instead.", py_str(method)));
    }
    let source_index = report.get("sets").and_then(|s| s.get(&count)).and_then(|s| s.get("sources")).and_then(Value::as_array)
        .and_then(|l| l.get(slot)).ok_or("The pixel report has no recorded master for this frame.")?;
    let source_index = whole(source_index).filter(|i| *i >= 0).ok_or("The pixel report has no valid master index for this frame.")?;
    let places: Value = serde_json::from_slice(&read(&frame_set.join("placements.json"), "The recorded placement is missing.")?).map_err(|e| e.to_string())?;
    let place = places.as_array().and_then(|l| l.get(slot)).cloned().ok_or("The processed frame has no recorded placement.")?;

    let master = root.join("03_actions").join(&facing).join(&action).join(format!("selected_{count}f")).join(format!("{slot:03}_src{source_index:05}.png"));
    let source_name = crate::timeline::name(&selected.source);
    let master_bytes = read(&master, &format!("The retained master PNG is missing for frame {source_name}. Select the source frames again."))?;
    let original = decode_master(&master_bytes)?;
    let job = Job::open(root)?;
    let profile = crate::camera::job_profile(&job, profiles_dir);
    let recipe = crate::manifest::downscale_record(&report, place, &profile);
    let cleanup = if despill == "profile" { recipe["despill"].as_str().unwrap_or("edge").to_string() } else { despill.to_string() };
    let result = repair_art(&original, &recipe, (current.w, current.h), &cleanup, report.get("green_gaps") == Some(&json!(true)))?;
    if !result.px.chunks_exact(4).any(|p| p[3] != 0) {
        return Err("Reprocessing produced an empty frame. Check the retained master and crop.".into());
    }
    let details = Map::from_iter([("source".to_string(), json!(rel(root, &master))), ("despill".into(), json!(despill)), ("applied_despill".into(), json!(cleanup))]);
    let provenance = json!({"operation": "reprocess", "frame": frame, "artwork": artwork, "recipe": recipe});
    Ok(draft(root, current, result, source_digest, inputs, details, provenance))
}

/// The opaque box of a frame: (left, top, right, bottom), right and bottom exclusive.
fn alpha_box(f: &Rgba) -> Option<(i64, i64, i64, i64)> {
    let (mut l, mut t, mut r, mut b) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..f.h {
        for x in 0..f.w {
            if f.px[(y * f.w + x) * 4 + 3] != 0 {
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
            }
        }
    }
    (r > 0).then_some((l as i64, t as i64, r as i64, b as i64))
}

/// Python's `prepare_reposition`: the frame moved by whole pixels, or so its feet meet `reference`'s
/// (both axes, or only up and down).
pub fn prepare_reposition(root: &Path, frame_set: &Path, frame: &str, dx: &Value, dy: &Value, reference: &Value, axes: &Value) -> Result<Draft, String> {
    let (Some(mut dx), Some(mut dy)) = (whole(dx), whole(dy)) else { return Err("Use whole-pixel offsets for frame repositioning.".into()) };
    let axes = axes.as_str().filter(|a| *a == "vertical" || *a == "both").ok_or("Choose vertical or both axes for foot alignment.")?;
    if !reference.is_null() {
        if reference.as_str().is_none_or(|r| r.is_empty() || r == frame) {
            return Err("Choose a different reference frame in this set.".into());
        }
        if dx != 0 || dy != 0 {
            return Err("Choose manual offsets or a reference frame.".into());
        }
    }
    let Artwork { frame: selected, image: current, source_digest, fingerprint: artwork } = frame_artwork(root, frame_set, frame)?;
    let foot = foot_point(&current).ok_or("The selected frame has no visible artwork to reposition.")?;
    let mut inputs = artwork_inputs(&selected, &source_digest);
    let mut provenance = json!({"operation": "reposition", "frame": frame, "artwork": artwork});
    let mut target = Value::Null;
    if let Some(r) = reference.as_str() {
        let other = frame_artwork(root, frame_set, r)?;
        if (other.image.w, other.image.h) != (current.w, current.h) {
            return Err("The reference frame has a different cell size.".into());
        }
        let t = foot_point(&other.image).ok_or("The reference frame has no visible artwork to align to.")?;
        for (p, d) in artwork_inputs(&other.frame, &other.source_digest) {
            add_input(&mut inputs, p, d);
        }
        provenance["reference_artwork"] = json!(other.fingerprint);
        dx = if axes == "both" { (t[0] - foot[0]).round_ties_even() as i64 } else { 0 };
        dy = (t[1] - foot[1]).round_ties_even() as i64;
        target = json!(t);
    }
    let (left, top, right, bottom) = alpha_box(&current).expect("a foot point means artwork");
    let (w, h) = (current.w as i64, current.h as i64);
    if left + dx < 0 || top + dy < 0 || right + dx > w || bottom + dy > h {
        return Err("This offset would clip visible pixels. Choose a smaller offset or another reference frame.".into());
    }
    let mut result = Rgba { w: current.w, h: current.h, px: vec![0; current.px.len()] };
    for y in 0..h {
        for x in 0..w {
            let (tx, ty) = (x + dx, y + dy);
            if (0..w).contains(&tx) && (0..h).contains(&ty) {
                let (s, d) = (((y * w + x) * 4) as usize, ((ty * w + tx) * 4) as usize);
                result.px[d..d + 4].copy_from_slice(&current.px[s..s + 4]);
            }
        }
    }
    let details = Map::from_iter([
        ("dx".to_string(), json!(dx)), ("dy".into(), json!(dy)), ("axes".into(), json!(axes)), ("reference".into(), reference.clone()),
        ("foot_before".into(), json!(foot)), ("foot_after".into(), json!([foot[0] + dx as f64, foot[1] + dy as f64])), ("foot_reference".into(), target),
    ]);
    Ok(draft(root, current, result, source_digest, inputs, details, provenance))
}


// ---- fill between: one GPU clip from a frame's master to the next one's, its middle frame inserted ----

/// The ComfyUI slot and length of the in-between clip (Python's `generate.bridge`, method "video").
pub const BRIDGE_SLOT: &str = "h3_action_fl2va";
const BRIDGE_SECONDS: f64 = 1.0;

/// Python's `_master`: the retained master of a processed frame, its downscale recipe and the pixel report.
fn fill_master(root: &Path, frame_set: &Path, selected: &Frame, profiles_dir: &Path) -> Result<(PathBuf, Value, Value), String> {
    if selected.inserted() {
        return Err("An inserted frame has no retained animation master. Choose frames that came from the clip.".into());
    }
    let (facing, action, set_name) = set_parts(root, frame_set)?;
    let count = set_name.trim_end_matches('f').to_string();
    let source_stem = selected.source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let slot: usize = source_stem.parse().map_err(|_| format!("invalid literal for int() with base 10: {}", crate::timeline::py_repr(&source_stem)))?;
    let unrecorded = || "The pixel report has no recorded master or placement for this frame.".to_string();
    let read = |path: &Path| -> Result<Value, String> {
        serde_json::from_slice(&std::fs::read(path).map_err(|_| unrecorded())?).map_err(|_| unrecorded())
    };
    let report = read(&frame_set.parent().expect("an action folder").join("pixel_report.json"))?;
    let places = read(&frame_set.join("placements.json"))?;
    let source_index = report.get("sets").and_then(|s| s.get(&count)).and_then(|s| s.get("sources")).and_then(Value::as_array)
        .and_then(|l| l.get(slot)).cloned().ok_or_else(unrecorded)?;
    let place = places.as_array().and_then(|l| l.get(slot)).cloned().ok_or_else(unrecorded)?;
    let method = report.get("method").unwrap_or(&Value::Null);
    if !(method.is_null() || ["render", "pixelize", "smooth"].iter().any(|m| method == m)) {
        return Err(format!("Fill between is unavailable for {} clips.", py_str(method)));
    }
    // Python's f"{source_index:05d}": a bool is a number, anything else that is not a whole number is refused
    let source_index = match &source_index {
        Value::Bool(b) => *b as i64,
        Value::String(_) => return Err("Unknown format code 'd' for object of type 'str'".into()),
        Value::Number(n) if !(n.is_i64() || n.is_u64()) => return Err("Unknown format code 'd' for object of type 'float'".into()),
        Value::Number(n) => n.as_i64().ok_or_else(unrecorded)?,
        other => return Err(format!("unsupported format string passed to {}.__format__", match other { Value::Array(_) => "list", Value::Object(_) => "dict", _ => "NoneType" })),
    };
    let master = root.join("03_actions").join(&facing).join(&action).join(format!("selected_{count}f")).join(format!("{slot:03}_src{source_index:05}.png"));
    if !master.is_file() {
        return Err(format!("The retained master PNG is missing for frame {}. Select the source frames again.", crate::timeline::name(&selected.source)));
    }
    let job = Job::open(root)?;
    let recipe = crate::manifest::downscale_record(&report, place, &crate::camera::job_profile(&job, profiles_dir));
    Ok((master, recipe, report))
}

/// Python's `generate.bridge` (video): an FL2VA clip from `a` to `b` on ComfyUI, its middle frame put on exact
/// #00FF00 and saved as `dest`; the clip is kept next to it as `.mp4`.
pub fn bridge(job: &Job, render: &mut dyn crate::still::Render, a: &Path, b: &Path, dest: &Path, seed: Option<u64>) -> Result<(), Failed> {
    let style = crate::still::text(job.inputs().get("style")).unwrap_or("pixel");
    let prompt = crate::prompt::bridge_video(BRIDGE_SECONDS, style).map_err(Failed::for_good)?;
    let folder = dest.parent().expect("a bridge has a folder");
    std::fs::create_dir_all(folder).map_err(|e| Failed::for_good(format!("cannot make {}: {e}", folder.display())))?;
    let clip = dest.with_extension("mp4");
    let values = Map::from_iter([
        ("prompt".to_string(), json!(prompt)),
        ("first_frame".into(), json!(a.display().to_string())),
        ("last_frame".into(), json!(b.display().to_string())),
        ("frames".into(), json!((BRIDGE_SECONDS * 24.0).round() as i64)),
        ("seed".into(), json!(seed.unwrap_or_else(crate::still::seed))),
    ]);
    let clip_rel = crate::still::run_video(job, render, BRIDGE_SLOT, values, &clip)?;

    let mut frames = Vec::new();
    let count = crate::video::frames(&clip, |f| {
        frames.push(f);
        Ok(())
    }).map_err(Failed::for_good)?;
    // Python's IndexError on a clip with no frames (not one of its final errors: tried again)
    let middle = frames.get(count / 2).ok_or_else(|| Failed::this_time("list index out of range"))?;
    let flat = sw_pixel::chroma::flatten_background(&middle.px, middle.w, middle.h);
    crate::still::write_rgb(dest, middle.w, middle.h, &flat).map_err(Failed::for_good)?;
    let info = Map::from_iter([("bridge_clip".to_string(), json!(clip_rel)), ("frame".into(), json!(count / 2)), ("of".into(), json!(count))]);
    write::log_provenance(&job.root, &crate::still::py_rel(&job.root, dest), info).map_err(Failed::for_good)
}

pub const BRIDGE_FRAME_SLOT: &str = "bridge_frame";

/// The queue's `bridge` task (Python's `_stages` bridge with `generate.bridge`): the in-between pose of two stills
/// `a` and `b` (paths) kept as `03_actions/<facing>/<action>/bridges/<name>.png` (name "bridge" by default). `method`
/// "image" asks the image edit (`bridge_frame`) for it; anything else draws a short clip and keeps its middle frame.
/// Gives the picture's path. A facing, action or name that is not a single name is refused before anything is made
/// (Python writes wherever it points).
pub fn bridge_task(job: &Job, profiles_dir: &Path, render: &mut dyn crate::still::Render, args: &Map<String, Value>) -> Result<Value, Failed> {
    let falsy = |v: Option<&Value>| v.is_none_or(|v| matches!(v, Value::Null | Value::Bool(false)) || v == "" || v.as_f64() == Some(0.0)
                                                       || v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(Map::is_empty));
    let missing: Vec<String> = ["facing", "action", "a", "b"].iter().filter(|k| falsy(args.get(**k))).map(|k| format!("'{k}'")).collect();
    if !missing.is_empty() {
        return Err(Failed::for_good(format!("missing args [{}]", missing.join(", "))));
    }
    let text = |k: &str| args[k].as_str().ok_or_else(|| Failed::for_good(format!("{k} must be text")));
    let (facing, action, a, b) = (text("facing")?, text("action")?, text("a")?, text("b")?);
    let name = match args.get("name") {
        None => "bridge",
        Some(v) => v.as_str().ok_or_else(|| Failed::for_good("name must be text"))?,
    };
    if !sw_job::plain(facing) || !sw_job::plain(action) {
        return Err(Failed::for_good("Facing and action must each be a single name."));
    }
    if !sw_job::plain(&format!("{name}.png")) {
        return Err(Failed::for_good("A bridge name must be a single name."));
    }
    let seed = args.get("seed").and_then(Value::as_u64);
    // Python's `job.action_dir`: made before anything else is checked
    let clip_dir = job.root.join("03_actions").join(facing).join(action);
    std::fs::create_dir_all(&clip_dir).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", clip_dir.display())))?;
    let dest = clip_dir.join("bridges").join(format!("{name}.png"));
    if args.get("method").and_then(Value::as_str) == Some("image") {
        let style = crate::still::text(job.inputs().get("style")).unwrap_or("pixel");
        let prompt = crate::prompt::bridge(style).map_err(Failed::for_good)?;
        let folder = dest.parent().expect("a bridge has a folder");
        std::fs::create_dir_all(folder).map_err(|e| Failed::for_good(format!("cannot make {}: {e}", folder.display())))?;
        let values = Map::from_iter([("prompt".to_string(), json!(prompt)), ("ref_images".into(), json!([a, b])),
                                     ("seed".into(), json!(seed.unwrap_or_else(crate::still::seed)))]);
        crate::still::run(job, profiles_dir, render, BRIDGE_FRAME_SLOT, values, &format!("03_actions/{facing}/{action}/bridges/{name}.png"))?;
    } else {
        bridge(job, render, Path::new(a), Path::new(b), &dest, seed)?;
    }
    Ok(json!(dest.display().to_string()))
}

/// Python's `fill_between`: draw the pose between `frame` and the frame after it (the first after the last, so
/// a loop can be closed), make it with the first frame's recorded recipe and insert it after that frame. Nothing
/// existing changes: the new frame is a timeline insertion, so Undo order takes it out.
#[allow(clippy::too_many_arguments)]
pub fn fill_between(job: &Job, profiles_dir: &Path, render: &mut dyn crate::still::Render, facing: &str, action: &str, frame_set: &str, frame: &str, seed: Option<u64>) -> Result<Value, Failed> {
    let root = &job.root;
    let directory = crate::timeline_edit::directory(root, facing, action, frame_set).map_err(Failed::for_good)?;
    let state = crate::timeline::state(&crate::timeline_edit::state_path(root, &directory)).map_err(Failed::for_good)?;
    let (items, _) = crate::timeline::frames(root, &directory, &crate::timeline::colour_frames(&directory.join("frames")), &state);
    let Some(at) = items.iter().position(|f| f.id == frame) else { return Err(Failed::for_good("Choose a frame in this timeline.")) };
    if items.len() < 2 {
        return Err(Failed::for_good("Fill between needs two frames."));
    }
    let (first, second) = (&items[at], &items[(at + 1) % items.len()]);
    let (master_a, recipe, report) = fill_master(root, &directory, first, profiles_dir).map_err(Failed::for_good)?;
    let master_b = fill_master(root, &directory, second, profiles_dir).map_err(Failed::for_good)?.0;
    if master_a == master_b {
        return Err(Failed::for_good("These two frames come from the same source frame, so there is no pose between them."));
    }
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dest = root.join("03_actions").join(facing).join(action).join("bridges").join(format!("fill_{}_{}.png", stem(&master_a), stem(&master_b)));
    bridge(job, render, &master_a, &master_b, &dest, seed)?;

    let reference = decode_master(&std::fs::read(&master_a).map_err(|e| Failed::for_good(format!("cannot read {}: {e}", master_a.display())))?).map_err(Failed::for_good)?;
    let (w, h, rgb) = crate::still::read_rgb(&dest).map_err(Failed::for_good)?;
    let mut picture = Rgba { w, h, px: rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
    if (w, h) != (reference.w, reference.h) {
        picture = crate::sway::resize_lanczos(&picture, reference.w, reference.h);
    }
    let current = crate::timeline_edit::decode_rgba(&std::fs::read(&first.image).map_err(|e| Failed::for_good(format!("cannot read {}: {e}", first.image.display())))?)
        .map_err(Failed::for_good)?;
    let despill = recipe["despill"].as_str().unwrap_or("edge").to_string();
    let result = repair_art(&picture, &recipe, (current.w, current.h), &despill, report.get("green_gaps") == Some(&json!(true))).map_err(Failed::for_good)?;
    if !result.px.chunks_exact(4).any(|p| p[3] != 0) {
        return Err(Failed::for_good("The generated in-between came out empty after pixelizing. Try again."));
    }
    let inserted = crate::timeline_edit::update(root, &directory, &json!(first.id), "insert", &Value::Null, Some(&encode_png(&result)), profiles_dir)
        .map_err(Failed::for_good)?;
    let bridge_rel = rel(root, &dest);
    let info = Map::from_iter([("fill_between".to_string(), json!(bridge_rel)), ("after".into(), json!(first.id)), ("before".into(), json!(second.id)), ("inserted".into(), inserted.clone())]);
    write::log_provenance(root, &format!("04_pixel/{facing}/{action}/{frame_set}"), info).map_err(Failed::for_good)?;
    Ok(json!({"inserted": inserted, "after": first.id, "before": second.id, "bridge": bridge_rel}))
}
