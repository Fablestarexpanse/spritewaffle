//! The per-asset manifest, `manifest.json` (port of `core/manifest.py` `build` / `write` / `refresh`): every
//! frame's angle, foot point, colour / depth / normal / shadow / master files and the downscale that made it,
//! plus the camera profile and mirror policy. Derived from the files a job has; nothing here writes frames,
//! only manifest.json and the footpoints.json caches.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_frames::layout;
use sw_job::pyjson::dumps;
use sw_job::{write, Job};

use crate::profile::Profile;
use crate::timeline::{self, colour_frames, truthy};
use crate::{camera, receipt};

const SCHEMA_VERSION: i64 = 1;
const CYCLIC: [&str; 3] = ["idle", "walk", "run"];
const LEGACY: [(&str, f64); 8] = [("S", 0.0), ("SW", 45.0), ("W", 90.0), ("NW", 135.0), ("N", 180.0), ("NE", 225.0), ("E", 270.0), ("SE", 315.0)];
const LAYER_KINDS: [&str; 3] = ["depth", "normal", "shadow"];

// core/angles
fn norm(yaw: f64) -> f64 {
    let y = yaw.rem_euclid(360.0);
    if (y - 360.0).abs() < 1e-9 { 0.0 } else { sw_pixel::np::py_round(y, 6) }
}

fn views(n: i64) -> Vec<f64> {
    (0..n).map(|i| norm(i as f64 * 360.0 / n as f64)).collect()
}

fn view_index(yaw: f64, n: i64) -> i64 {
    ((norm(yaw) / (360.0 / n as f64)).round_ties_even() as i64).rem_euclid(n)
}

fn yaw_of(label: &str) -> Option<f64> {
    LEGACY.iter().find(|(l, _)| *l == label).map(|(_, y)| *y)
}

fn label(yaw: f64) -> String {
    let y = norm(yaw);
    LEGACY.iter().find(|(_, v)| *v == y).map_or_else(|| format!("{}°", camera::g(y)), |(l, _)| l.to_string())
}

fn mirror_of(yaw: f64) -> f64 {
    norm(360.0 - norm(yaw))
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(std::fs::read_to_string(path).ok()?.trim_start_matches('\u{feff}')).ok()
}

fn rel(job: &Job, p: &Path) -> Value {
    if !p.exists() {
        return Value::Null;
    }
    json!(p.strip_prefix(&job.root).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
}

fn map_path(frame: &Path, kind: &str) -> PathBuf {
    let stem = frame.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    frame.with_file_name(format!("{stem}_{kind}.png"))
}

fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn view_count(job: &Job, profile: &Profile) -> i64 {
    let inputs = job.inputs();
    let given = &inputs["view_count"];
    if truthy(given) {
        return given.as_i64().or_else(|| given.as_f64().map(|f| f as i64)).or_else(|| given.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(1);
    }
    match job.asset_type() {
        "item" => 2,
        "effect" | "prop" | "tileset" | "texture" => 1,
        _ => profile.directions,
    }
}

/// facing -> the facing it was flipped from (the facings stage records both forms).
fn facing_mirrors(job: &Job) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(rep) = read_json(&job.root.join("02_facings/facings_report.json")) {
        for (f, v) in rep["mirrored"].as_object().into_iter().flatten() {
            let from = v["from"].as_str().filter(|s| !s.is_empty()).map(str::to_string)
                .or_else(|| yaw_of(f).map(|y| label(mirror_of(y))));
            if let Some(from) = from {
                out.push((f.clone(), from));
            }
        }
    }
    for f in job.stages()["facings"]["mirrored"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !out.iter().any(|(k, _)| k == f) {
            if let Some(y) = yaw_of(f) {
                out.push((f.to_string(), label(mirror_of(y))));
            }
        }
    }
    out
}

pub(crate) fn downscale_record(rep: &Value, placement: Value, profile: &Profile) -> Value {
    let style = rep.get("style").filter(|s| truthy(s));
    let method = rep.get("method").filter(|m| truthy(m)).cloned().unwrap_or_else(|| {
        json!(if style.is_some_and(|s| s != "pixel") && !rep.get("grid").is_some_and(truthy) { "smooth" } else { "pixelize" })
    });
    let get = |k: &str| rep.get(k).cloned().unwrap_or(Value::Null);
    json!({"method": method, "flip": false, "grid": get("grid"), "scale": get("scale"), "style": style.cloned().unwrap_or(json!("pixel")),
           "palette": rep.get("palette").filter(|p| truthy(p)).cloned().unwrap_or(json!([])), "cell": get("cell"),
           "placement": placement, "outline": profile.outline, "despill": profile.despill, "target_height": profile.sprite_height_px,
           "alpha_threshold": 0.5})
}

fn mirror_record(source: Value, placement: Value, cell: Value) -> Value {
    let palette = source.get("palette").filter(|p| truthy(p)).cloned().unwrap_or(json!([]));
    json!({"method": "mirror", "flip": true, "source": source, "placement": placement, "cell": cell, "palette": palette})
}

/// Cached per frame set in footpoints.json; measured (and cached) when missing or the frame count changed.
fn footpoints(folder: &Path, frames: &[PathBuf]) -> Result<Vec<Value>, String> {
    let cache = folder.join("footpoints.json");
    if let Some(Value::Array(pts)) = read_json(&cache) {
        if pts.len() == frames.len() {
            return Ok(pts);
        }
    }
    let pts: Vec<Value> = frames.iter().map(|f| crate::qa::read_rgba(f).map(|c| json!(layout::foot_point(&c)))).collect::<Result<_, _>>()?;
    std::fs::write(&cache, dumps(&json!(pts), None)).map_err(|e| format!("cannot write {}: {e}", cache.display()))?;
    Ok(pts)
}

// core/alignment
fn aligned_frames(directory: &Path, originals: &[PathBuf]) -> Vec<PathBuf> {
    let aligned = colour_frames(&directory.join("frames_aligned"));
    if aligned.iter().map(|p| name(p)).eq(originals.iter().map(|p| name(p))) { aligned } else { vec![] }
}

fn alignment_metadata(directory: &Path) -> Value {
    read_json(&directory.join("frames_aligned/alignment.json")).filter(|r| r.is_object() && r["version"] == 1).unwrap_or(json!({}))
}

fn alignment_status(root: &Path, directory: &Path, border: &Value) -> &'static str {
    let path = directory.join(".alignment.receipt");
    let Some(record) = receipt::load(&path) else { return if path.exists() { "incomplete" } else { "untracked" } };
    if record["incomplete"] == true {
        return "incomplete";
    }
    let out = directory.join("frames_aligned");
    let frames = colour_frames(&directory.join("frames"));
    let files: Vec<PathBuf> = frames.iter().cloned().chain(frames.iter().flat_map(|f| LAYER_KINDS.map(|k| map_path(f, k)))).collect();
    let inputs = receipt::snapshot(root, &files, json!({"canvas_border_px": border}));
    let result = receipt::compare(&record, &out, &inputs);
    let mut derived: Vec<String> = colour_frames(&out).iter().map(|p| name(p)).collect();
    for e in std::fs::read_dir(&out).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.len() > 4 && n[..3].chars().all(|c| c.is_ascii_digit()) && LAYER_KINDS.iter().any(|k| n[3..] == format!("_{k}.png")) {
            derived.push(n);
        }
    }
    derived.push("alignment.json".into());
    let recorded = record["outputs"].as_object().cloned().unwrap_or_default();
    if derived.iter().any(|n| !recorded.contains_key(n)) || result["status"] == "stale" { "stale" } else { "current" }
}

struct Ctx<'a> {
    job: &'a Job,
    profile: &'a Profile,
    vc: i64,
    elev: Value,
}

fn frame_set(cx: &Ctx, facing: &str, action: &str, n: &str, rep: &Value, align: bool, source_loop: bool) -> Result<(Vec<Value>, timeline::Clip), String> {
    let job = cx.job;
    let sd = job.root.join("04_pixel").join(facing).join(action).join(format!("{n}f"));
    let frames = colour_frames(&sd.join("frames"));
    let clip = timeline::read_clip_from(&job.root, &sd, Some(source_loop))?;
    if clip.items.is_empty() {
        return Ok((vec![], clip));
    }
    let aligned = if align { aligned_frames(&sd, &frames) } else { vec![] };
    let use_aligned = !aligned.is_empty();
    let use_ = if use_aligned { &aligned } else { &frames };
    let offsets = if use_aligned { alignment_metadata(&sd)["offsets"].clone() } else { json!({}) };
    let reordered = !clip.order().is_empty();
    let pts = footpoints(&sd.join(if use_aligned { "frames_aligned" } else { "frames" }), use_)?;
    let places: Vec<Value> = read_json(&sd.join("placements.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let src_facing = if rep["method"] == "mirror" { rep["source"].as_str().filter(|s| !s.is_empty()) } else { None };
    let mut masters: Vec<PathBuf> = std::fs::read_dir(job.root.join("03_actions").join(src_facing.unwrap_or(facing)).join(action).join(format!("selected_{n}f")))
        .into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    masters.sort();
    let (mut src_rep, mut src_places) = (json!({}), vec![]);
    if let Some(sf) = src_facing {
        let sp = job.root.join("04_pixel").join(sf).join(action);
        src_rep = read_json(&sp.join("pixel_report.json")).unwrap_or(json!({}));
        src_places = read_json(&sp.join(format!("{n}f")).join("placements.json")).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    }
    let yaw = yaw_of(facing).ok_or_else(|| format!("unknown facing label {facing}"))?;
    let mut out = Vec::new();
    for (position, edit) in clip.items.iter().enumerate() {
        let k = frames.iter().position(|p| p == &edit.source);
        let f = k.map_or_else(|| edit.source.clone(), |k| use_[k].clone());
        let changed = edit.replaced() || edit.inserted();
        let mut foot = k.and_then(|k| pts.get(k).cloned()).unwrap_or(Value::Null);
        let mut maps = json!({"depth": null, "normal": null, "shadow": null});
        if changed {
            foot = json!(layout::foot_point(&crate::qa::read_rgba(&edit.image)?));
        } else if k.is_some() {
            maps = Value::Object(LAYER_KINDS.iter().map(|kind| (kind.to_string(), rel(job, &map_path(&f, kind)))).collect());
        }
        let offset = if changed { None } else { offsets.get(name(&f)).filter(|o| !o.is_null()).cloned() };
        let mirrored = src_facing.is_some() && !changed;
        let downscale = k.map_or(Value::Null, |k| {
            let place = places.get(k).cloned().unwrap_or(Value::Null);
            match src_facing {
                Some(_) => mirror_record(downscale_record(&src_rep, src_places.get(k).cloned().unwrap_or(Value::Null), cx.profile), place, rep.get("cell").cloned().unwrap_or(Value::Null)),
                None => downscale_record(rep, place, cx.profile),
            }
        });
        let mut m = Map::new();
        m.insert("view_index".into(), json!(view_index(yaw, cx.vc)));
        m.insert("frame".into(), json!(position));
        m.insert("yaw_degrees".into(), json!(yaw));
        if reordered || !edit.pose_markers.is_empty() {
            m.insert("frame_id".into(), json!(edit.id));
            m.insert("source_frame".into(), json!(edit.source_id()));
        }
        if !edit.pose_markers.is_empty() {
            m.insert("pose_markers".into(), json!(edit.pose_markers));
        }
        if edit.inserted() {
            m.insert("inserted".into(), json!(true));
        }
        m.insert("camera_elevation_degrees".into(), cx.elev.clone());
        m.insert("view_count".into(), json!(cx.vc));
        m.insert("mirrored".into(), json!(mirrored));
        m.insert("source_view_index".into(), if mirrored { json!(view_index(yaw_of(src_facing.unwrap()).unwrap_or(0.0), cx.vc)) } else { Value::Null });
        m.insert("foot_point".into(), foot);
        m.insert("color".into(), rel(job, if edit.replaced() { &edit.image } else { &f }));
        m.insert("color_unaligned".into(), match k {
            Some(k) if use_aligned && !edit.replaced() => rel(job, &frames[k]),
            _ => Value::Null,
        });
        if let Some(o) = offset {
            m.insert("alignment_offset".into(), o);
        }
        m.extend(maps.as_object().cloned().unwrap_or_default());
        if let Some(d) = edit.duration_ms {
            m.insert("duration_ms".into(), json!(d));
        }
        if edit.replaced() {
            m.insert("color_source".into(), rel(job, &f));
        }
        m.insert("master".into(), k.and_then(|k| masters.get(k)).map_or(Value::Null, |p| rel(job, p)));
        m.insert("downscale".into(), downscale);
        out.push(Value::Object(m));
    }
    Ok((out, clip))
}

/// Python 3.11 sorts Windows paths part by part, case folded.
fn sorted_reports(pix: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for facing in std::fs::read_dir(pix).into_iter().flatten().flatten() {
        for action in std::fs::read_dir(facing.path()).into_iter().flatten().flatten() {
            let rp = action.path().join("pixel_report.json");
            if rp.is_file() {
                out.push(rp);
            }
        }
    }
    out.sort_by_key(|p| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>());
    out
}

/// The manifest as Python's `manifest.build` makes it.
pub fn build(job: &Job, profile: &Profile) -> Result<Value, String> {
    let meta = &job.meta;
    let inputs = job.inputs();
    let base = job.root.parent().and_then(Path::parent).ok_or("a job sits two folders inside the jobs folder")?;
    let cam = camera::snapshot(job, profile)?;
    let vc = view_count(job, profile);
    if vc < 1 {
        return Err("view count must be at least 1".into());
    }
    let cx = Ctx { job, profile, vc, elev: cam["camera_elevation_degrees"].clone() };
    let policy = inputs.get("mirror_policy").filter(|p| truthy(p)).cloned().unwrap_or(json!("legacy"));
    let mirrors = facing_mirrors(job);
    let extra = job.root.join("02_facings/views");
    let extra_rep = if extra.join("views_report.json").exists() {
        read_json(&extra.join("views_report.json")).ok_or("views_report.json cannot be read")?["views"].clone()
    } else {
        json!({})
    };
    let mut views_out = Vec::new();
    for (i, yaw) in views(vc).into_iter().enumerate() {
        let lab = label(yaw);
        let (img, src_yaw) = if yaw_of(&lab).is_some() {
            let src = mirrors.iter().find(|(f, _)| *f == lab).map(|(_, s)| s.clone());
            (job.root.join("02_facings").join(format!("{lab}.png")), src.as_deref().and_then(yaw_of))
        } else {
            let key = camera::g(yaw);
            (extra.join(format!("{key}.png")), extra_rep.get(&key).and_then(|v| v.get("mirrored_from")).and_then(Value::as_f64))
        };
        views_out.push(json!({"view_index": i, "yaw_degrees": yaw, "label": lab, "facing_image": rel(job, &img),
                              "mirrored": src_yaw.is_some(), "source_view_index": src_yaw.map(|y| view_index(y, vc))}));
    }
    let mut anims: Vec<((String, String), Map<String, Value>)> = Vec::new();
    for rp in sorted_reports(&job.root.join("04_pixel")) {
        let action_dir = rp.parent().unwrap();
        let (facing, action) = (name(action_dir.parent().unwrap()), name(action_dir));
        if yaw_of(&facing).is_none() {
            continue;
        }
        let rep = read_json(&rp).ok_or_else(|| format!("{} cannot be read", rp.display()))?;
        let sel = job.root.join("03_actions").join(&facing).join(&action).join("selection_report.json");
        let looped = if sel.exists() {
            truthy(read_json(&sel).ok_or("selection_report.json cannot be read")?.get("loop").unwrap_or(&Value::Null))
        } else {
            CYCLIC.contains(&action.as_str())
        };
        let mut sets: Vec<(i64, String)> = rep["sets"].as_object().into_iter().flatten()
            .map(|(k, _)| k.trim().parse::<i64>().map(|v| (v, k.clone())).map_err(|_| format!("invalid literal for int() with base 10: '{k}'")))
            .collect::<Result<_, _>>()?;
        sets.sort_by_key(|(v, _)| *v);
        for (_, n) in sets {
            let key = (action.clone(), format!("{n}f"));
            let at = match anims.iter().position(|(k, _)| *k == key) {
                Some(i) => i,
                None => {
                    let a = json!({"action": action, "frame_set": key.1, "fps": profile.fps(&action), "loop": looped, "frames": []});
                    anims.push((key.clone(), a.as_object().cloned().unwrap()));
                    anims.len() - 1
                }
            };
            let view = view_index(yaw_of(&facing).unwrap(), vc).to_string();
            let mut align = truthy(&inputs["align_feet"]);
            if align {
                let status = alignment_status(&job.root, &action_dir.join(format!("{n}f")), &cam["canvas_border_px"]);
                if status == "stale" || status == "incomplete" {
                    let a = &mut anims[at].1;
                    a.entry("alignment_by_view").or_insert(json!({}))[&view] = json!(status);
                    align = false;
                }
            }
            let (frames, clip) = frame_set(&cx, &facing, &action, &n, &rep, align, looped)?;
            let a = &mut anims[at].1;
            a["frames"].as_array_mut().unwrap().extend(frames);
            let saved = clip.playback.signature();
            if !saved.is_empty() {
                a.entry("playback_by_view").or_insert(json!({}))[&view] = Value::Object(saved);
            }
            if !clip.unavailable.is_empty() {
                a.entry("unavailable_frames_by_view").or_insert(json!({}))[&view] =
                    Value::Object(clip.unavailable.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
            }
            if !clip.tags.is_empty() {
                a.entry("tags_by_view").or_insert(json!({}))[&view] = json!(clip.describe_tags());
            }
        }
    }
    for (_, a) in anims.iter_mut() {
        let frames = a["frames"].as_array_mut().unwrap();
        frames.sort_by(|x, y| {
            let key = |f: &Value| (f["yaw_degrees"].as_f64().unwrap_or(0.0), f["frame"].as_i64().unwrap_or(0));
            key(x).partial_cmp(&key(y)).unwrap()
        });
        let mut v: Vec<i64> = frames.iter().filter_map(|f| f["view_index"].as_i64()).collect();
        v.sort();
        v.dedup();
        a.insert("views".into(), json!(v));
    }
    let cell = anims.iter().flat_map(|(_, a)| a["frames"].as_array().cloned().unwrap_or_default())
        .find_map(|f| f["downscale"].get("cell").filter(|c| truthy(c)).cloned())
        .unwrap_or(json!(profile.cell_size));
    let project_id = read_json(&base.join("project.json")).and_then(|p| p.get("id").filter(|i| truthy(i)).cloned())
        .unwrap_or_else(|| json!(std::fs::canonicalize(base).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| name(base))));
    let mut out = Map::new();
    out.insert("schema_version".into(), json!(SCHEMA_VERSION));
    out.insert("asset_id".into(), json!(format!("{}/{}", py_str(&meta["character"]), py_str(&meta["job_id"]))));
    out.insert("project_id".into(), project_id);
    out.insert("asset_type".into(), json!(job.asset_type()));
    out.insert("style".into(), inputs.get("style").filter(|s| truthy(s)).cloned().unwrap_or(json!("pixel")));
    for k in ["style_guide", "project_palette", "project_reference_id", "project_reference_ids"] {
        if let Some(v) = inputs.get(k).filter(|v| truthy(v)) {
            out.insert(k.into(), v.clone());
        }
    }
    if inputs["asset_type"] == "tileset" && job.root.join("01_tileset/tileset.json").is_file() {
        out.insert("tileset".into(), json!("01_tileset/tileset.json"));
    }
    out.insert("profile".into(), json!(profile.name));
    out.insert("camera".into(), cam);
    out.insert("mirror_policy".into(), policy);
    out.insert("mirror_map".into(), inputs.get("mirror_map").cloned().unwrap_or(Value::Null));
    out.insert("view_count".into(), json!(vc));
    out.insert("canvas".into(), json!([cell, cell]));
    out.insert("align_feet".into(), json!(truthy(&inputs["align_feet"])));
    out.insert("base_job".into(), inputs.get("base_job").filter(|b| truthy(b)).and_then(Value::as_str)
        .map_or(Value::Null, |b| json!(b.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(""))));
    out.insert("views".into(), json!(views_out));
    let mut anims: Vec<Map<String, Value>> = anims.into_iter().map(|(_, a)| a).collect();
    anims.sort_by(|x, y| (x["action"].as_str(), x["frame_set"].as_str()).cmp(&(y["action"].as_str(), y["frame_set"].as_str())));
    out.insert("animations".into(), json!(anims));
    Ok(Value::Object(out))
}

/// Python's `str()` of a JSON value used inside a string.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// Rebuild manifest.json after a stage finishes, as the Python worker does. Never fails the stage: a
/// failure is logged in the job's provenance, not raised.
pub fn refresh(root: &Path, profiles_dir: &Path) -> Option<PathBuf> {
    let made = Job::open(root).and_then(|job| {
        let profile = camera::job_profile(&job, profiles_dir);
        let m = build(&job, &profile)?;
        let path = root.join("manifest.json");
        write::replace(&path, &dumps(&m, Some(1)))?;
        Ok(path)
    });
    match made {
        Ok(p) => Some(p),
        Err(e) => {
            let _ = write::log_provenance(root, "manifest", Map::from_iter([("error".to_string(), json!(e))]));
            None
        }
    }
}
