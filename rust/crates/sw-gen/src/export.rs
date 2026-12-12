//! The `export` stage: write one action's game files, every set as its timeline plays it, to
//! `06_export/<facing>/<action>/<set>/`, with a receipt per format beside the folder (port of `core/stages.export`,
//! `export_status`'s snapshot, `core/processing.status` for pixelized and mirrored clips, and `core/attach.event`).
//! Refuses frames that are out of date; nothing here approves or changes the frames.

use std::fs::File;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::Rgba;

use crate::clip::{facing_action, require_extracted};
use crate::profile::Profile;
use crate::qa::{action_sets, read_rgba};
use crate::receipt;
use crate::sheet::{self, Sheet};
use crate::timeline::{self, truthy, Clip, Frame};

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{} is not JSON: {e}", path.display()))
}

fn plain(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '\0'])
}

// ---- processing.status: are the processed frames still what their inputs make? ----

/// `processing.pixel_report`: Ok(None) when there is none yet, Err when it cannot be read as an object.
pub(crate) fn pixel_report(job: &Job, facing: &Value, action: &str) -> Result<Option<Value>, ()> {
    let facing = facing.as_str().filter(|f| plain(f)).ok_or(())?;
    let path = job.root.join("04_pixel").join(facing).join(action).join("pixel_report.json");
    if !path.exists() {
        return Ok(None);
    }
    read_json(&path).ok().filter(Value::is_object).map(Some).ok_or(())
}

fn is_one(v: &Value) -> bool {
    v.as_f64() == Some(1.0) || v == &json!(true)
}

/// How a clip's frames were made: Python's `method`, pixelize unless it says mirror, flow or sway.
fn step(report: &Value) -> &str {
    match report["method"].as_str() {
        Some(m @ ("mirror" | "flow" | "sway")) => m,
        _ => "pixelize",
    }
}

/// Whether this app can check the clip's frames: they and any mirror source were pixelized, mirrored or swayed,
/// not made by flow (that stays with the Python app).
pub fn checkable(job: &Job, facing: &str, action: &str) -> bool {
    let mut seen = vec![];
    let mut facing = json!(facing);
    loop {
        let Ok(Some(report)) = pixel_report(job, &facing, action) else { return true };
        match step(&report) {
            "flow" => return false,
            "mirror" if !seen.contains(&facing) => {
                seen.push(facing);
                facing = report["source"].clone();
            }
            _ => return true,
        }
    }
}

/// Whether the app's worker takes an export task: its clip resolves, and `checkable` says yes.
pub fn mine(job: &Job, args: &Map<String, Value>) -> bool {
    facing_action(job, args).is_ok_and(|(facing, action)| checkable(job, &facing, &action))
}

fn style_post(name: &str) -> Option<&'static str> {
    match name {
        "pixel" => Some("pixel"),
        "painted" | "anime" | "comic" => Some("smooth"),
        _ => None,
    }
}

/// `processing.mirror_inputs`: the snapshot of the mirror source's settings and frames, each set's frame files,
/// and the source's selection report.
pub(crate) fn mirror_frames(job: &Job, source: &Value, action: &str) -> Result<(Value, Vec<(String, Vec<PathBuf>)>, PathBuf), ()> {
    let report = pixel_report(job, source, action)?.ok_or(())?;
    let sets = report["sets"].as_object().ok_or(())?;
    if !sets.keys().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
        return Err(());
    }
    let source = source.as_str().ok_or(())?;
    let dir = job.root.join("04_pixel").join(source).join(action);
    let selection = job.root.join("03_actions").join(source).join(action).join("selection_report.json");
    let mut files = vec![selection.clone()];
    let mut sources = Map::new();
    let mut frames = vec![];
    for (n, info) in sets {
        let paths = timeline::colour_frames(&dir.join(format!("{n}f")).join("frames"));
        files.extend(paths.iter().cloned());
        frames.push((n.clone(), paths));
        sources.insert(n.clone(), info.get("sources").cloned().ok_or(())?);
    }
    let palette = report.get("palette").cloned().ok_or(())?;
    let settings = json!({"sources": sources, "palette": palette, "cell": report["cell"], "style": report["style"], "grid": report["grid"]});
    Ok((receipt::snapshot(&job.root, &files, settings), frames, selection))
}

fn mirror_inputs(job: &Job, source: &Value, action: &str) -> Result<Value, ()> {
    mirror_frames(job, source, action).map(|(snapshot, _, _)| snapshot)
}

/// `processing.status` for a clip: current, stale (with what changed), incomplete or untracked.
pub(crate) fn status(job: &Job, profile: &Profile, facing: &Value, action: &str, seen: &[Value]) -> Value {
    let report = match pixel_report(job, facing, action) {
        Err(()) => return json!({"status": "incomplete", "step": "pixelize"}),
        Ok(r) => r.unwrap_or_else(|| json!({})),
    };
    let record = &report["processing"];
    if !record.is_object() || !is_one(&record["version"]) {
        return json!({"status": "untracked"});
    }
    let step = step(&report);
    let mut result = json!({"step": step});
    if step == "mirror" {
        result["source_facing"] = report["source"].clone();
    }
    let with = |status: &str, more: Value| {
        let mut out = json!({"status": status});
        out.as_object_mut().unwrap().extend(result.as_object().unwrap().clone());
        out.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        out
    };
    if truthy(&record["incomplete"]) || seen.contains(facing) {
        return with("incomplete", json!({}));
    }
    let Some(f) = facing.as_str() else { return with("incomplete", json!({})) };
    let dir = job.root.join("03_actions").join(f).join(action);
    let current = (|| -> Result<Result<Value, Value>, ()> {
        let previous = record.get("inputs").ok_or(())?;
        let current = match step {
            "mirror" => {
                let source = &result["source_facing"];
                let current = mirror_inputs(job, source, action)?;
                let mut seen = seen.to_vec();
                seen.push(facing.clone());
                if matches!(status(job, profile, source, action, &seen)["status"].as_str(), Some("stale" | "incomplete")) {
                    return Ok(Err(json!({"source_needs_processing": true})));
                }
                current
            }
            "sway" => {
                let palette = previous.get("settings").and_then(|s| s.get("palette")).cloned().unwrap_or(Value::Null);
                crate::sway::snapshot(job, f, &crate::sway::saved_settings(job), &palette)
            }
            "flow" => return Err(()), // not checked here: `checkable` keeps it with Python
            _ => {
                if require_extracted(&dir).is_err() {
                    let raw = crate::pixel::extracted_source(&dir).ok_or(())?;
                    let rel = raw.strip_prefix(&job.root).unwrap_or(&raw).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                    return Ok(Err(json!({"step": "extract", "changed_inputs": [rel], "settings_changed": []})));
                }
                let style = crate::pixel::style(job);
                let post = style_post(&style).ok_or(())?;
                let (sets, looped, paths) = crate::pixel::selection(&dir).map_err(|_| ())?;
                let palette = (post == "pixel").then(|| {
                    let over = record["palette_override"].clone();
                    if truthy(&over) {
                        Ok(over)
                    } else {
                        crate::pixel::current(job, profile).map(|c| c.map(|c| json!(c)).unwrap_or(json!(profile.palette_size())))
                    }
                }).transpose().map_err(|_| ())?;
                crate::pixel::snapshot(job, &dir, &sets, looped, &paths, &style, palette.as_ref())
            }
        };
        if !previous["files"].is_object() || !previous["settings"].is_object() {
            return Err(());
        }
        Ok(Ok(current))
    })();
    match current {
        Err(()) => with("incomplete", json!({})),
        Ok(Err(stale)) => {
            let mut out = with("stale", json!({}));
            out.as_object_mut().unwrap().extend(stale.as_object().cloned().unwrap_or_default());
            out
        }
        Ok(Ok(current)) => {
            let (files, settings) = receipt::input_changes(&record["inputs"], &current);
            if files.is_empty() && settings.is_empty() {
                json!({"status": "current"})
            } else {
                with("stale", json!({"changed_inputs": files, "settings_changed": settings}))
            }
        }
    }
}

/// `processing.require_current`.
pub(crate) fn require_current(result: &Value, clip: &str) -> Result<(), Failed> {
    if !matches!(result["status"].as_str(), Some("stale" | "incomplete")) {
        return Ok(());
    }
    let message = match (result["step"].as_str(), result["source_facing"].as_str()) {
        (Some("mirror"), Some(source)) if !source.is_empty() => {
            let source = format!("{source}/{}", clip.split_once('/').map_or("", |(_, a)| a));
            format!("Re-process {clip} from its mirrored source {source}. Update {source} first if needed.")
        }
        (Some("sway"), _) => format!("Make the wind sway for {clip} again: its facing or settings changed."),
        (Some("flow"), _) => format!("Re-process {clip} using its approved facing and motion-library clip before exporting."),
        _ => format!("Processed frames for {clip} need updating. Re-process frames from the saved clip before exporting."),
    };
    Err(Failed::for_good(message))
}

// ---- attached effects (core/attach.py) ----

/// Python's `round(x, 3)`.
fn round3(x: f64) -> f64 {
    format!("{x:.3}").parse().unwrap_or(x)
}

/// `attach.for_timeline`: the attachment at its frame's place in the timeline, None when that frame is gone.
fn for_timeline(att: &Value, clip: &Clip) -> Option<Value> {
    let source_name = match att["source_frame"].as_str() {
        Some(s) => s.to_string(),
        None => {
            if clip.order().is_empty() {
                return Some(att.clone());
            }
            let frame = att["frame"].as_i64()?;
            name(clip.sources.get(usize::try_from(frame).ok()?)?)
        }
    };
    let position = clip.items.iter().position(|f| f.id == source_name)?;
    let mut att = att.clone();
    att["frame"] = json!(position);
    Some(att)
}

/// `stages._events`: the clip's attached effect as export events (none when the effect is not exported yet).
fn events(job: &Job, facing: &str, action: &str, clip: Option<&Clip>) -> Result<Vec<Value>, String> {
    let meta = read_json(&job.root.join("job.json"))?;
    let att = &meta["inputs"]["attachments"][format!("{action}_{facing}")];
    if !truthy(att) {
        return Ok(vec![]);
    }
    let att = match clip {
        Some(clip) => match for_timeline(att, clip) {
            Some(a) => a,
            None => return Ok(vec![]),
        },
        None => att.clone(),
    };
    let effect_job = att["effect_job"].as_str().ok_or("an attachment has no effect job")?;
    let base = job.root.parent().and_then(Path::parent).unwrap_or(&job.root).join(effect_job).join("06_export").join("effect");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&base).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
    dirs.sort_by_key(|p| name(p).to_lowercase());
    let Some(dir) = dirs.into_iter().find(|p| p.is_dir()) else { return Ok(vec![]) };
    let meta_path = dir.join(format!("{}.json", name(&dir)));
    if !meta_path.exists() {
        return Ok(vec![]);
    }
    let fps = read_json(&meta_path)?.get("fps").cloned().ok_or("the effect's export has no fps")?;
    let mut event = json!({"frame": att["frame"], "name": format!("spawn_{}", att["effect"].as_str().unwrap_or_default()), "effect": att["effect"],
                           "point": att["point"], "layer": att["layer"], "kind": att["kind"]});
    if att["kind"] == "projectile" {
        let speed = att["speed"].as_f64().ok_or("an attachment has no speed")?;
        let d = |i: usize| att["direction"][i].as_f64().map(|v| round3(v * speed)).ok_or("an attachment has no direction");
        event["velocity_px_per_frame"] = json!([d(0)?, d(1)?]);
    }
    event["effect_fps"] = fps;
    Ok(vec![event])
}

// ---- the export's inputs (stages._action_snapshot) ----

fn export_settings(items: &[Frame]) -> Map<String, Value> {
    items.iter().filter(|f| f.duration_ms.is_some() || f.replaced()).map(|f| {
        let stem = f.image.file_stem().map(|s| s.to_string_lossy().into_owned());
        (f.id.clone(), json!({"duration_ms": f.duration_ms, "replacement": if f.replaced() { stem } else { None }}))
    }).collect()
}

fn pose_markers(items: &[Frame]) -> Vec<Value> {
    items.iter().enumerate().filter(|(_, f)| !f.pose_markers.is_empty())
        .map(|(i, f)| json!({"frame": i, "frame_id": f.id, "markers": f.pose_markers})).collect()
}

fn entry<'a>(settings: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    settings.entry(key).or_insert_with(|| json!({})).as_object_mut().expect("made as an object")
}

/// What one format of the export is made from: settings, and the sha256 of every input file.
fn snapshot(job: &Job, profile: &Profile, facing: &str, action: &str, pdir: &Path, fmt: &str) -> Result<Value, String> {
    let sel = job.root.join("03_actions").join(facing).join(action).join("selection_report.json");
    let sets = action_sets(pdir);
    let indices: Vec<PathBuf> = sets.iter().map(|sd| sd.join("indices.npy")).filter(|p| p.is_file()).collect();
    let mut files: Vec<PathBuf> = sets.iter().map(|sd| sd.join("placements.json")).collect();
    let looped = if sel.is_file() { read_json(&sel)?.get("loop").cloned().ok_or("the selection report has no loop")? } else { Value::Null };
    let mut settings = Map::new();
    settings.insert("fps".into(), json!(profile.fps(action)));
    settings.insert("sets".into(), json!(sets.iter().map(|p| name(p)).collect::<Vec<_>>()));
    settings.insert("loop".into(), looped);
    settings.insert("indexed_sets".into(), json!(indices.iter().map(|p| name(p.parent().unwrap())).collect::<Vec<_>>()));
    let all_events = if fmt == "png" { events(job, facing, action, None)? } else { vec![] };
    if fmt == "png" {
        settings.insert("events".into(), json!(all_events));
    } else if !indices.is_empty() {
        let report = pdir.join("pixel_report.json");
        let palette = if report.is_file() { read_json(&report)?.get("palette").cloned().ok_or("the pixel report has no palette")? } else { Value::Null };
        settings.insert("palette".into(), palette);
        files.extend(indices);
    }
    for sd in &sets {
        let set = name(sd);
        let clip = timeline::read_clip(&job.root, sd)?;
        files.extend(clip.items.iter().map(|f| f.image.clone()));
        if !clip.unavailable.is_empty() {
            entry(&mut settings, "timeline_unavailable").insert(set.clone(), json!(Map::from_iter(clip.unavailable.iter().map(|(k, v)| (k.clone(), json!(v))))));
        }
        let saved = clip.playback.signature();
        if !saved.is_empty() {
            entry(&mut settings, "timeline_playback").insert(set.clone(), Value::Object(saved));
        }
        if !clip.tags.is_empty() {
            entry(&mut settings, "timeline_tags").insert(set.clone(), json!(clip.describe_tags()));
        }
        let edits = export_settings(&clip.items);
        if !edits.is_empty() {
            entry(&mut settings, "timeline").insert(set.clone(), Value::Object(edits));
        }
        let order = clip.order();
        if !order.is_empty() {
            entry(&mut settings, "timeline_order").insert(set.clone(), json!(order));
        }
        if fmt == "png" {
            let here = events(job, facing, action, Some(&clip))?;
            if here != all_events {
                entry(&mut settings, "events_by_set").insert(set.clone(), json!(here));
            }
            let markers = pose_markers(&clip.items);
            if !markers.is_empty() {
                entry(&mut settings, "pose_markers").insert(set.clone(), json!(markers));
            }
        }
    }
    Ok(receipt::snapshot(&job.root, &files, Value::Object(settings)))
}

fn receipt_path(out: &Path, fmt: &str) -> PathBuf {
    out.with_file_name(format!(".{}.{fmt}.receipt", name(out)))
}

// ---- the stage ----

fn for_good(e: impl std::fmt::Display) -> Failed {
    Failed::for_good(e.to_string())
}

/// Hold the bundle's lock file (`.<action>.export.lock`, the one Python locks) until dropped.
fn lock(out: &Path) -> Result<File, Failed> {
    let path = out.with_file_name(format!(".{}.export.lock", name(out)));
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(|e| Failed::this_time(format!("cannot open {}: {e}", path.display())))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(Failed::this_time("An export is already running for this bundle. Retry when it finishes.")),
        Err(std::fs::TryLockError::Error(e)) => Err(Failed::this_time(format!("cannot lock {}: {e}", path.display()))),
    }
}

const DISAGREE: &str = "indexed pixels disagree with the PNG frames. Pixelize again before exporting Aseprite.";

/// The set's `indices.npy` in timeline order, checked against the frames: index+1 per pixel, 0 = transparent.
fn indexed_cels(sd: &Path, set: &str, clip: &Clip, cells: &[Rgba], pal: &[[u8; 3]]) -> Result<Vec<Vec<u8>>, Failed> {
    let disagree = || Failed::for_good(format!("{set} {DISAGREE}"));
    let (shape, values) = sheet::read_npy_ints(&sd.join("indices.npy")).map_err(for_good)?.ok_or_else(disagree)?;
    let (w, h) = (cells[0].w, cells[0].h);
    if shape != [clip.sources.len(), h, w] {
        return Err(disagree());
    }
    let mut cels = Vec::with_capacity(cells.len());
    for (frame, cell) in clip.items.iter().zip(cells) {
        let k = clip.sources.iter().position(|s| s == &frame.source).ok_or_else(disagree)?;
        let ind = &values[k * w * h..(k + 1) * w * h];
        let mut cel = Vec::with_capacity(w * h);
        for (i, &v) in ind.iter().enumerate() {
            let p = &cell.px[i * 4..i * 4 + 4];
            let opaque = p[3] > 0;
            if (v >= 0) != opaque || (opaque && (v as usize >= pal.len() || pal[v as usize] != [p[0], p[1], p[2]])) {
                return Err(disagree());
            }
            cel.push(if opaque { v as u8 + 1 } else { 0 });
        }
        cels.push(cel);
    }
    Ok(cels)
}

/// The `export` stage for one clip: `format` png, aseprite or both (the default).
pub fn export(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    let (facing, action) = facing_action(job, args)?;
    let fmt = args.get("format").and_then(Value::as_str).unwrap_or("both").to_string();
    let formats: Vec<&str> = match fmt.as_str() {
        "both" => vec!["png", "aseprite"],
        "png" | "aseprite" => vec![fmt.as_str()],
        _ => return Err(Failed::for_good("Export format must be png, aseprite, or both.")),
    };
    let pdir = job.root.join("04_pixel").join(&facing).join(&action);
    let out = job.root.join("06_export").join(&facing).join(&action);
    let parent = out.parent().expect("inside the job");
    std::fs::create_dir_all(parent).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", parent.display())))?;
    let _lock = lock(&out)?;
    let clip_name = format!("{facing}/{action}");
    let upstream = status(job, profile, &json!(facing), &action, &[]);
    require_current(&upstream, &clip_name)?;
    let previous_png = if formats.contains(&"png") { receipt::load(&receipt_path(&out, "png")) } else { None };
    let snap = |kind: &str| snapshot(job, profile, &facing, &action, &pdir, kind).map_err(for_good);
    let before: Vec<Value> = formats.iter().map(|k| snap(k)).collect::<Result<_, _>>()?;
    let sets: Vec<PathBuf> = before[0]["settings"]["sets"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|n| pdir.join(n)).collect();
    if sets.is_empty() {
        return Err(Failed::for_good(format!("No processed frame sets for {clip_name}. Pixelize the action first.")));
    }
    let (written, artifacts) = write_sets(job, profile, &facing, &action, &pdir, &out, &sets, &formats)?;
    let after: Vec<Value> = formats.iter().map(|k| snap(k)).collect::<Result<_, _>>()?;
    if before != after || upstream != status(job, profile, &json!(facing), &action, &[]) {
        return Err(Failed::this_time("Action export inputs changed during export. Wait for processing to finish, then export again."));
    }
    if let Some(previous) = &previous_png {
        receipt::prune_exported_frames(&out, previous, &artifacts[0]);
    }
    for (i, kind) in formats.iter().enumerate() {
        receipt::save(&receipt_path(&out, kind), &out, &before[i], &artifacts[i]).map_err(Failed::this_time)?;
    }
    write::set_stage(&job.root, &format!("export:{clip_name}"), "done", Map::from_iter([("formats".to_string(), json!(fmt))])).map_err(Failed::this_time)?;
    Ok(Value::Object(written))
}

/// `stages._write_action_export`: each set's files; and, per format, every file written.
#[allow(clippy::too_many_arguments)]
fn write_sets(job: &Job, profile: &Profile, facing: &str, action: &str, pdir: &Path, out_dir: &Path, sets: &[PathBuf], formats: &[&str]) -> Result<(Map<String, Value>, Vec<Vec<PathBuf>>), Failed> {
    let report = read_json(&pdir.join("pixel_report.json")).map_err(for_good)?;
    let pal: Vec<[u8; 3]> = report.get("palette").and_then(Value::as_array).ok_or_else(|| for_good("the pixel report has no palette"))?.iter().map(|h| {
        let h = h.as_str().unwrap_or_default();
        let byte = |i: usize| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok());
        Some([byte(1)?, byte(3)?, byte(5)?])
    }).collect::<Option<_>>().ok_or_else(|| for_good("the pixel report's palette is not #rrggbb colours"))?;
    let base_fps = profile.fps(action);
    let mut clips = Vec::new();
    for sd in sets {
        let clip = timeline::read_clip(&job.root, sd).map_err(for_good)?;
        clip.require_valid().map_err(for_good)?;
        clips.push((sd, clip));
    }
    let mut written = Map::new();
    let mut artifacts: Vec<Vec<PathBuf>> = formats.iter().map(|_| vec![]).collect();
    let animation = format!("{action}_{facing}");
    for (sd, clip) in clips {
        let set = name(sd);
        let count: i64 = set.trim_end_matches('f').parse().map_err(for_good)?;
        let fps = if count <= 12 { base_fps } else { base_fps * count / 12 };
        let cells: Vec<Rgba> = clip.items.iter().map(|f| read_rgba(&f.image)).collect::<Result<_, _>>().map_err(for_good)?;
        if cells.is_empty() {
            return Err(Failed::for_good("need at least one array to stack"));
        }
        if cells.iter().any(|c| (c.w, c.h) != (cells[0].w, cells[0].h)) {
            return Err(Failed::for_good("all input arrays must have the same shape"));
        }
        let places = read_json(&sd.join("placements.json")).map_err(for_good)?;
        let pivot = places.get(0).map(|p| p["pivot"].clone()).filter(|p| !p.is_null());
        let default_ms = (1000.0 / fps as f64).round_ties_even() as i64;
        let durations: Vec<i64> = clip.items.iter().map(|f| f.duration_ms.unwrap_or(default_ms)).collect();
        let file_name = format!("{action}_{facing}_{set}");
        let named: Vec<Value> = clip.tags.iter().map(|t| json!({"name": t.name, "start": t.start, "end": t.end, "loop": t.looped,
                                                                 "aseprite_tag": format!("{animation} [{}]", t.name)})).collect();
        let out = out_dir.join(&set);
        let mut files = Map::new();
        let original_indexed = sd.join("indices.npy").is_file();
        let indexed = original_indexed && timeline::alternate_images(&clip.items).is_empty();
        let cels = if formats.contains(&"aseprite") && indexed { Some(indexed_cels(sd, &set, &clip, &cells, &pal)?) } else { None };
        for (k, kind) in formats.iter().enumerate() {
            if artifacts[k].is_empty() {
                receipt::incomplete(&receipt_path(out_dir, kind)).map_err(Failed::this_time)?;
            }
            if *kind == "png" {
                let playback = &clip.playback;
                let s = Sheet {
                    fps, looped: playback.looped, events: events(job, facing, action, Some(&clip)).map_err(for_good)?,
                    preview_scale: if original_indexed { 4 } else { 1 }, pivot: pivot.clone(),
                    durations_ms: clip.items.iter().any(|f| f.duration_ms.is_some()).then(|| durations.clone()),
                    frame_ids: clip.order(), playback_range: playback.frame_range(),
                    preview_once: !playback.looped && !playback.signature().is_empty(), tags: named.clone(), pose_markers: pose_markers(&clip.items),
                };
                let png = sheet::export_png(&out, &file_name, &cells, &s).map_err(Failed::this_time)?;
                artifacts[k].extend(png.frames);
                for (key, path) in png.files {
                    files.insert(key.into(), json!(path.to_string_lossy()));
                    artifacts[k].push(path);
                }
            } else {
                let tags = sheet::animation_tags(&animation, clip.playback.start, clip.playback.end, clip.playback.looped, &named);
                let pv = match &pivot {
                    Some(p) => [p[0].as_f64().unwrap_or(0.0) as i64, p[1].as_f64().unwrap_or(0.0) as i64],
                    None => sheet::feet_pivot(&cells),
                };
                let (w, h) = (cells[0].w, cells[0].h);
                let path = out.join(format!("{file_name}.aseprite"));
                let p = match &cels {
                    Some(cels) => sheet::write_aseprite(&path, cels, w, h, Some(&pal), &durations, &tags, (pv[0], pv[1])),
                    None => {
                        let rgba: Vec<Vec<u8>> = cells.iter().map(|c| c.px.clone()).collect();
                        sheet::write_aseprite(&path, &rgba, w, h, None, &durations, &tags, (pv[0], pv[1]))
                    }
                }.map_err(Failed::this_time)?;
                files.insert("aseprite".into(), json!(p.to_string_lossy()));
                artifacts[k].push(p);
            }
        }
        written.insert(set, Value::Object(files));
    }
    Ok((written, artifacts))
}
