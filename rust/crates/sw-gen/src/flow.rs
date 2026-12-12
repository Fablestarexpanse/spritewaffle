//! Pixel-exact motion transfer (port of `stages.flow_transfer`, experimental): the approved facing, pixelized
//! once at the profile's sprite height, is warped by the optical flow of an approved library motion. Every
//! output pixel is copied from the facing's art, so palette and identity are exactly the facing's. Writes the
//! 04_pixel layout of `pixelize` (method `flow`), so qa and export run unchanged; left in review.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_frames::contact::contact_sheet;
use sw_frames::cv::Img;
use sw_frames::{flowtransfer as ft, picker};
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::{chroma, Rgba};

use crate::clip::{facing_action, selection_report, CYCLIC};
use crate::export::{require_current, status};
use crate::mirror::write_text;
use crate::pixel::{current, effective_palette, hex, read_png, resolve, style, this_time, write_sets};
use crate::profile::Profile;
use crate::{motion, receipt, video};

/// `processing.flow_snapshot`: what flow frames depend on, the facing and the motion's clip, the palette and
/// style, and whether the facings and the motion are approved. `palette` None: the job's palette now.
pub(crate) fn snapshot(job: &Job, profile: &Profile, facing: &str, guide: &Value, palette: Option<&Value>) -> Result<Value, String> {
    let palette = match palette {
        Some(p) => p.clone(),
        None => current(job, profile)?.map(|c| json!(c)).unwrap_or(json!(profile.palette_size())),
    };
    let settings = json!({"palette": effective_palette(&palette), "style": style(job),
                          "motion_approved": guide["status"] == "approved",
                          "facing_approved": job.meta["stages"]["facings"]["status"] == "approved"});
    let clip = PathBuf::from(guide["clip"].as_str().unwrap_or_default());
    Ok(receipt::snapshot(&job.root, &[job.root.join("02_facings").join(format!("{facing}.png")), clip], settings))
}

/// The library the job's motions come from: `<jobs>`, two folders up from the job.
fn base(job: &Job) -> &Path {
    job.root.parent().and_then(Path::parent).unwrap_or(&job.root)
}

/// The queue's `flow` task: facing, action and motion (a library name); `counts` (default 12 and 24) and
/// `loop` (default: whether the action is one that loops) as in Python.
pub fn flow(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    let (facing, action) = facing_action(job, args)?;
    let Some(name) = args.get("motion").and_then(Value::as_str).filter(|m| !m.is_empty()) else {
        return Err(Failed::for_good("missing args ['motion']"));
    };
    let facings = job.meta["stages"]["facings"]["status"].as_str().map(str::to_string);
    if facings.as_deref() != Some("approved") {
        return Err(Failed::for_good(format!("stage 'facings' is {}; approve it first", facings.unwrap_or_else(|| "not run yet".into()))));
    }
    if style(job) != "pixel" {
        return Err(Failed::for_good(format!("pixel-exact flow transfer works on pixel art only; this job's style is '{}' (use an H3 render)", style(job))));
    }
    let guide = motion::get(name, base(job)).map_err(Failed::for_good)?;
    if guide["status"] != "approved" {
        let st = guide["status"].as_str().map_or_else(|| guide["status"].to_string(), str::to_string);
        return Err(Failed::for_good(format!("motion '{name}' is {st}; approve it first")));
    }
    let face = job.root.join("02_facings").join(format!("{facing}.png"));
    if !face.exists() {
        return Err(Failed::for_good(format!("facing {facing} not generated")));
    }
    let pal = resolve(job, profile).map_err(Failed::for_good)?;
    let looped = match args.get("loop") {
        None | Some(Value::Null) => CYCLIC.contains(&action.as_str()),
        Some(v) => crate::timeline::truthy(v),
    };
    let counts: Vec<usize> = match args.get("counts") {
        None | Some(Value::Null) => vec![12, 24],
        Some(Value::Array(list)) => list.iter().map(|n| n.as_u64().filter(|n| *n > 0).map(|n| n as usize)).collect::<Option<_>>()
            .ok_or_else(|| Failed::for_good("counts must be a list of frame counts"))?,
        Some(_) => return Err(Failed::for_good("counts must be a list of frame counts")),
    };
    let mut tracked = json!({"version": 1, "profile_palette": profile.locked_palette().is_some(), "counts": counts,
                             "loop": looped, "inputs": snapshot(job, profile, &facing, &guide, Some(&pal)).map_err(Failed::for_good)?});

    // 1. the facing, pixelized once at the profile's sprite height (the scale of rendered actions)
    let img = read_png(&face).map_err(Failed::for_good)?;
    let rgb: Vec<u8> = img.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let key = chroma::key(&rgb, img.w, img.h, false);
    let rows: Vec<usize> = (0..img.h).filter(|y| (0..img.w).any(|x| key[(y * img.w + x) * 4 + 3] > 0)).collect();
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Err(Failed::for_good(format!("facing {facing} is empty")));
    };
    let clip_name = format!("{facing}/{action}");
    let (art, palette, grid) = crate::sway::pixel_still(job, profile, &rgb, img.w, img.h, (last - first + 1) as f64, &pal, &format!("{clip_name} (flow)"))?;
    if !pal.is_array() {
        tracked["inputs"]["settings"]["palette"] = json!(palette.iter().map(hex).collect::<Vec<_>>());
    }
    let target = Img::new(art.w, art.h, 4, art.px);

    // 2. the driving clip, and the art moved by its flow
    let path = PathBuf::from(guide["clip"].as_str().unwrap_or_default());
    let mut clip = vec![];
    video::frames(&path, |f| {
        clip.push(f);
        Ok(())
    }).map_err(this_time)?;
    if clip.is_empty() {
        return Err(Failed::for_good(format!("no frames decoded from {}", path.display())));
    }
    let masks = ft::masks_of(&clip);
    let flows = ft::backward_flows(&clip, &masks).map_err(Failed::for_good)?;
    let frames = ft::warp(&target, &masks, &flows, None).map_err(Failed::for_good)?;

    // 3. the frames picked on the driving clip, by the rules of rendered actions
    let d = job.root.join("03_actions").join(&facing).join(&action);
    std::fs::create_dir_all(&d).map_err(|e| this_time(format!("cannot make {}: {e}", d.display())))?;
    let picked = picker::select(&picker::analyse(&clip), &counts, looped, None).map_err(Failed::for_good)?;
    let mut report = selection_report(&picked, looped);
    report["source"] = json!({"method": "flow", "motion": name});
    write_text(&d.join("selection_report.json"), &dumps(&report, Some(2)))?;
    contact_sheet(&clip).write(&d.join("contact_sheet.png")).map_err(this_time)?;

    // 4. the 04_pixel files every later stage reads
    let sets = picked.sets.iter().map(|(n, sel)| {
        let art = sel.indices.iter().map(|i| Rgba { w: frames[*i].w, h: frames[*i].h, px: frames[*i].px.clone() }).collect();
        (n.to_string(), art, sel.indices.iter().map(|i| json!(i)).collect())
    }).collect();
    let info = Map::from_iter([("grid".to_string(), grid), ("method".to_string(), json!("flow")),
                               ("motion".to_string(), json!(name)), ("processing".to_string(), tracked)]);
    let out = job.root.join("04_pixel").join(&facing).join(&action);
    let info = write_sets(&out, profile.cell_size as usize, profile.cell_size as usize, sets, Some(&palette), info)?;
    require_current(&status(job, profile, &json!(facing), &action, &[]), &clip_name)?;
    let note = json!({"experimental": true, "mode_used": "flow", "motion": name, "facing": facing, "action": action, "frames": frames.len()});
    write_text(&d.join("action_report.json"), &dumps(&note, Some(2)))?;
    let stage = Map::from_iter([("mode".to_string(), json!("flow")), ("motion".to_string(), json!(name))]);
    write::set_stage(&job.root, &format!("action:{clip_name}"), "review", stage).map_err(this_time)?;
    Ok(Value::Object(info))
}
