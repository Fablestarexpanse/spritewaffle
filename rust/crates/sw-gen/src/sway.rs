//! Wind sway for props (port of `core/sway.py`): the approved facing (for a prop with no facings, the approved
//! anchor as S) is pixelized once at the profile's sprite height, then each frame shifts every row sideways by
//! `amp * u^2 * sin(phase - lag * u)`, u = 0 at the stiff base .. 1 at the top. Pixel art moves whole pixels;
//! the painted styles move smoothly (OpenCV's linear remap, after a Pillow Lanczos resize, both written out
//! here so the pixels are theirs). Writes the 04_pixel layout of any action, method `sway`, left in review.

use std::path::PathBuf;

use serde_json::{json, Map, Value};
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::pipeline::{self, Palette, Params};
use sw_pixel::{chroma, Rgba};

use crate::mirror::write_text;
use crate::pixel::{hex, palette_path, read_png, resolve, save_palette, style, this_time, write_sets};
use crate::profile::Profile;
use crate::receipt;

pub const ACTION: &str = "sway";
const DEFAULTS: [(&str, f64); 2] = [("strength", 0.5), ("stiffness", 0.3)];
const FACINGS: [&str; 8] = ["S", "SW", "W", "NW", "N", "NE", "E", "SE"];

/// `sway.frames`: n looping frames of `img` swaying. strength 0-1 (the top moves up to 8% of the sprite's
/// height), stiffness 0-0.9 (the bottom part that does not move, a trunk).
pub fn frames(img: &Rgba, n: usize, strength: f64, stiffness: f64, pixel: bool) -> Vec<Rgba> {
    let lag = 0.9;
    let rows: Vec<usize> = (0..img.h).filter(|y| (0..img.w).any(|x| img.px[(y * img.w + x) * 4 + 3] > 0)).collect();
    if rows.is_empty() || n < 1 {
        return vec![img.clone(); n];
    }
    let (top, base) = (rows[0] as f64, (rows[rows.len() - 1] + 1) as f64);
    let hgt = (base - top).max(1.0);
    let amp = strength * 0.08 * hgt;
    let u: Vec<f64> = (0..img.h).map(|y| {
        let u = ((base - 0.5 - y as f64) / hgt).clamp(0.0, 1.0);
        ((u - stiffness) / (1.0 - stiffness).max(1e-6)).clamp(0.0, 1.0)
    }).collect();
    let row = img.w * 4;
    (0..n).map(|i| {
        let ph = 2.0 * std::f64::consts::PI * i as f64 / n as f64;
        let dx: Vec<f64> = u.iter().map(|u| amp * (u * u) * (ph - lag * u).sin()).collect();
        if !pixel {
            return remap_rows(img, &dx);
        }
        let mut out = vec![0u8; img.px.len()];
        for &r in &rows {
            let s = rint(dx[r]);
            let (src, dst) = (&img.px[r * row..(r + 1) * row], &mut out[r * row..(r + 1) * row]);
            // np.roll by s, then clear what wrapped round
            for x in 0..img.w as i64 {
                let to = x + s;
                if (0..img.w as i64).contains(&to) {
                    dst[to as usize * 4..to as usize * 4 + 4].copy_from_slice(&src[x as usize * 4..x as usize * 4 + 4]);
                }
            }
        }
        Rgba { w: img.w, h: img.h, px: out }
    }).collect()
}

/// `np.rint`: to the nearest whole number, a half to even.
fn rint(v: f64) -> i64 {
    let r = v.round();
    (if (v - v.trunc()).abs() == 0.5 { 2.0 * (v / 2.0).round() } else { r }) as i64
}

/// `cv2.remap(img, x - dx[y], y, INTER_LINEAR, BORDER_CONSTANT, 0)`: OpenCV rounds each map value to 1/32 of a
/// pixel and blends the four neighbours with 15-bit weights; neighbours outside the picture are clear.
fn remap_rows(img: &Rgba, dx: &[f64]) -> Rgba {
    let (w, h) = (img.w as i64, img.h as i64);
    let mut out = vec![0u8; img.px.len()];
    let at = |x: i64, y: i64, c: usize| -> i64 {
        if (0..w).contains(&x) && (0..h).contains(&y) { img.px[((y * w + x) * 4) as usize + c] as i64 } else { 0 }
    };
    for y in 0..h {
        for x in 0..w {
            let mx = (x as f64 - dx[y as usize]) as f32;
            let sx = rint((mx * 32.0) as f64); // cvRound
            let sy = y * 32;
            let (fx, fy) = (sx & 31, sy & 31);
            let (x0, y0) = (sx >> 5, sy >> 5);
            let o = ((y * w + x) * 4) as usize;
            if x0 >= w || x0 + 1 < 0 || y0 >= h || y0 + 1 < 0 {
                continue; // all four outside: the border value
            }
            let wt = [(32 - fy) * (32 - fx) * 32, (32 - fy) * fx * 32, fy * (32 - fx) * 32, fy * fx * 32];
            for c in 0..4 {
                let v = at(x0, y0, c) * wt[0] + at(x0 + 1, y0, c) * wt[1] + at(x0, y0 + 1, c) * wt[2] + at(x0 + 1, y0 + 1, c) * wt[3];
                out[o + c] = ((v + (1 << 14)) >> 15).clamp(0, 255) as u8;
            }
        }
    }
    Rgba { w: img.w, h: img.h, px: out }
}

/// Pillow's resampling weights for one axis (`precompute_coeffs` + `normalize_coeffs_8bpc`), Lanczos (a = 3).
fn lanczos_coeffs(in_size: usize, out_size: usize) -> Vec<(usize, Vec<i64>)> {
    let sinc = |x: f64| if x == 0.0 { 1.0 } else { (x * std::f64::consts::PI).sin() / (x * std::f64::consts::PI) };
    let filter = |x: f64| if (-3.0..3.0).contains(&x) { sinc(x) * sinc(x / 3.0) } else { 0.0 };
    let scale = in_size as f64 / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = 3.0 * filterscale;
    (0..out_size).map(|xx| {
        let center = (xx as f64 + 0.5) * scale;
        let ss = 1.0 / filterscale;
        let xmin = ((center - support + 0.5) as i64).max(0) as usize;
        let xmax = ((center + support + 0.5) as i64).min(in_size as i64) as usize - xmin;
        let k: Vec<f64> = (0..xmax).map(|x| filter(((x + xmin) as f64 - center + 0.5) * ss)).collect();
        let ww: f64 = k.iter().sum();
        (xmin, k.iter().map(|v| {
            let v = if ww != 0.0 { v / ww } else { *v };
            (if v < 0.0 { -0.5 + v * (1u64 << 22) as f64 } else { 0.5 + v * (1u64 << 22) as f64 }) as i64
        }).collect())
    }).collect()
}

/// Pillow's `Image.resize(size, LANCZOS)` of an RGBA picture: premultiply alpha, across then down in fixed point,
/// un-premultiply. The same size is a copy.
pub fn resize_lanczos(img: &Rgba, ow: usize, oh: usize) -> Rgba {
    if (ow, oh) == (img.w, img.h) {
        return img.clone();
    }
    let clip = |v: i64| (v >> 22).clamp(0, 255) as u8;
    let mut cur: Vec<u8> = img.px.chunks_exact(4).flat_map(|p| {
        let m = |c: u8| { let t = c as u32 * p[3] as u32 + 128; (((t >> 8) + t) >> 8) as u8 };
        [m(p[0]), m(p[1]), m(p[2]), p[3]]
    }).collect();
    let (mut w, h) = (img.w, img.h);
    if ow != w {
        let k = lanczos_coeffs(w, ow);
        let mut next = vec![0u8; ow * h * 4];
        for y in 0..h {
            for (x, (first, ks)) in k.iter().enumerate() {
                for c in 0..4 {
                    let sum: i64 = ks.iter().enumerate().map(|(i, kv)| cur[(y * w + first + i) * 4 + c] as i64 * kv).sum();
                    next[(y * ow + x) * 4 + c] = clip(sum + (1 << 21));
                }
            }
        }
        (cur, w) = (next, ow);
    }
    if oh != h {
        let k = lanczos_coeffs(h, oh);
        let mut next = vec![0u8; w * oh * 4];
        for (y, (first, ks)) in k.iter().enumerate() {
            for x in 0..w {
                for c in 0..4 {
                    let sum: i64 = ks.iter().enumerate().map(|(i, kv)| cur[((first + i) * w + x) * 4 + c] as i64 * kv).sum();
                    next[(y * w + x) * 4 + c] = clip(sum + (1 << 21));
                }
            }
        }
        cur = next;
    }
    for p in cur.chunks_exact_mut(4) {
        if p[3] != 0 && p[3] != 255 {
            for c in 0..3 {
                p[c] = (255 * p[c] as u32 / p[3] as u32).min(255) as u8;
            }
        }
    }
    Rgba { w: ow, h: oh, px: cur }
}

/// `sway.settings`: the defaults, with the job's saved ones over them.
fn settings(job: &Job) -> Map<String, Value> {
    let saved = &job.inputs()["sway"];
    DEFAULTS.iter().map(|(k, d)| {
        let v = saved.get(*k).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))).unwrap_or(*d);
        (k.to_string(), json!(v))
    }).collect()
}

fn stage_status(job: &Job, stage: &str) -> Option<String> {
    job.meta["stages"][stage]["status"].as_str().map(str::to_string)
}

/// `sway.source`: the facing when there is one, else the approved anchor stands in for S.
fn source(job: &Job, facing: &str) -> Option<PathBuf> {
    let face = job.root.join("02_facings").join(format!("{facing}.png"));
    if face.exists() {
        return Some(face);
    }
    let anchor = job.root.join("01_anchor").join("anchor.png");
    (facing == "S" && anchor.exists() && stage_status(job, "anchor").as_deref() == Some("approved")).then_some(anchor)
}

/// `sway.facings`: every facing that can sway.
pub fn facings(job: &Job) -> Vec<String> {
    let mut have: Vec<String> = std::fs::read_dir(job.root.join("02_facings")).map(|d| d.filter_map(|e| {
        let p = e.ok()?.path();
        let stem = p.file_stem()?.to_string_lossy().into_owned();
        (p.extension().is_some_and(|x| x == "png") && FACINGS.contains(&stem.as_str())).then_some(stem)
    }).collect()).unwrap_or_default();
    have.sort();
    if have.is_empty() && source(job, "S").is_some() {
        have.push("S".into());
    }
    have
}

/// `sway.snapshot`: what the sway frames depend on, the source picture and the settings.
pub(crate) fn snapshot(job: &Job, facing: &str, s: &Map<String, Value>, palette: &Value) -> Value {
    let src = source(job, facing).unwrap_or_else(|| job.root.join("02_facings").join(format!("{facing}.png")));
    let sway: Map<String, Value> = DEFAULTS.iter().map(|(k, _)| (k.to_string(), s[*k].clone())).collect();
    receipt::snapshot(&job.root, &[src], json!({"sway": sway, "style": style(job), "palette": palette}))
}

/// The saved settings, for the freshness check.
pub(crate) fn saved_settings(job: &Job) -> Map<String, Value> {
    settings(job)
}

fn number(v: Option<&Value>) -> Result<Option<f64>, Failed> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(Some)
            .ok_or_else(|| Failed::for_good(format!("could not convert {v} to a number"))),
    }
}

/// `sway.make`: write the sway action for one facing. `strength`, `stiffness`: optional, saved with the job.
pub fn make(job: &Job, profile: &Profile, facing: &str, strength: Option<&Value>, stiffness: Option<&Value>) -> Result<Value, Failed> {
    let face = source(job, facing).ok_or_else(|| Failed::for_good(format!("facing {facing} not generated (and no approved anchor to sway)")))?;
    if face.parent().and_then(|p| p.file_name()).is_some_and(|n| n == "02_facings") {
        let st = stage_status(job, "facings");
        if st.as_deref() != Some("approved") {
            return Err(Failed::for_good(format!("stage 'facings' is {}; approve it first", st.unwrap_or_else(|| "not run yet".into()))));
        }
    }
    let mut s = settings(job);
    for (k, v, hi) in [("strength", strength, 1.0), ("stiffness", stiffness, 0.9)] {
        if let Some(v) = number(v)? {
            if !(0.0..=hi).contains(&v) {
                return Err(Failed::for_good(format!("{k} must be between 0.0 and {hi:?}")));
            }
            s.insert(k.into(), json!(v));
        }
    }
    write::mutate(&job.root, |meta| {
        if let Some(inputs) = meta.get_mut("inputs").and_then(Value::as_object_mut) {
            inputs.insert("sway".into(), Value::Object(s.clone()));
        }
    }).map_err(this_time)?;
    let job = &Job::open(&job.root).map_err(Failed::for_good)?;
    let img = read_png(&face).map_err(Failed::for_good)?;
    let rgb: Vec<u8> = img.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let key = Rgba { w: img.w, h: img.h, px: chroma::key(&rgb, img.w, img.h, false) };
    let rows: Vec<usize> = (0..key.h).filter(|y| (0..key.w).any(|x| key.px[(y * key.w + x) * 4 + 3] > 0)).collect();
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Err(Failed::for_good(format!("facing {facing} is empty")));
    };
    let tall = (last - first + 1) as f64;
    let pixel = style(job) == "pixel";
    let (art, palette, grid) = if pixel {
        let pal = resolve(job, profile).map_err(Failed::for_good)?;
        let (art, palette, grid) = pixel_still(job, profile, &rgb, img.w, img.h, tall, &pal, &format!("{facing}/{ACTION}"))?;
        (art, Some(palette), grid)
    } else {
        let k = profile.sprite_height_px as f64 / tall;
        let round = |v: f64| format!("{v:.0}").parse::<f64>().unwrap_or(1.0) as usize;
        let art = resize_lanczos(&key, round(key.w as f64 * k).max(1), round(key.h as f64 * k).max(1));
        (art, None, json!({"size": 1, "source": "resize", "resample": "lanczos"}))
    };
    let pal_hex = palette.as_ref().map_or(Value::Null, |p| json!(p.iter().map(hex).collect::<Vec<_>>()));
    let counts = [12usize, 24];
    let tracked = json!({"version": 1, "profile_palette": profile.locked_palette().is_some(), "counts": counts,
                         "loop": true, "inputs": snapshot(job, facing, &s, &pal_hex)});
    let (strength, stiffness) = (s["strength"].as_f64().unwrap_or(0.5), s["stiffness"].as_f64().unwrap_or(0.3));
    let sets = counts.iter().map(|n| (n.to_string(), frames(&art, *n, strength, stiffness, pixel), (0..*n).map(|i| json!(i)).collect())).collect();
    let info = Map::from_iter([("grid".to_string(), grid), ("method".to_string(), json!("sway")),
                               ("sway".to_string(), Value::Object(s.clone())), ("processing".to_string(), tracked)]);
    let out = job.root.join("04_pixel").join(facing).join(ACTION);
    let info = write_sets(&out, profile.cell_size as usize, profile.cell_size as usize, sets, palette.as_deref(), info)?;
    let d = job.root.join("03_actions").join(facing).join(ACTION);
    std::fs::create_dir_all(&d).map_err(|e| this_time(format!("cannot make {}: {e}", d.display())))?;
    let selection: Map<String, Value> = counts.iter().map(|n| (n.to_string(), json!({"indices": (0..*n).collect::<Vec<_>>()}))).collect();
    write_text(&d.join("selection_report.json"), &dumps(&json!({"loop": true, "sets": selection, "source": {"method": "sway"}}), Some(2)))?;
    write_text(&d.join("action_report.json"), &dumps(&json!({"mode_used": "sway", "facing": facing, "action": ACTION, "settings": s, "loop": true}), Some(2)))?;
    let mut stage = Map::from_iter([("mode".to_string(), json!("sway"))]);
    stage.extend(s.clone());
    write::set_stage(&job.root, &format!("action:{facing}/{ACTION}"), "review", stage).map_err(this_time)?;
    let made: Map<String, Value> = info["sets"].as_object().map(|m| m.iter().map(|(n, v)| (n.clone(), v["frames"].clone())).collect()).unwrap_or_default();
    Ok(json!({"facing": facing, "sets": made, "settings": s}))
}

/// A facing pixelized once at the profile's sprite height (`tall`: its keyed height in pixels), as sway and flow
/// do: the palette `pal` (a list, or a number of colours), locked to the job when it is a number and the job has
/// none yet (`clip` names the clip in the lock's note). The art, its palette and the grid for the report.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pixel_still(job: &Job, profile: &Profile, rgb: &[u8], w: usize, h: usize, tall: f64, pal: &Value, clip: &str) -> Result<(Rgba, Vec<[u8; 3]>, Value), Failed> {
    let size = profile.pixel_size.filter(|s| *s != 0).map(|s| s as usize)
        .unwrap_or_else(|| (format!("{:.0}", tall / profile.sprite_height_px as f64).parse::<f64>().unwrap_or(1.0) as usize).max(1));
    let params = Params {
        palette: match pal {
            Value::Array(list) => Palette::Fixed(pipeline::colours(&list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>()).map_err(Failed::for_good)?),
            n => Palette::Size(n.as_u64().unwrap_or(16) as usize),
        },
        pixel_size: Some(size),
        target_height: None,
        looped: false,
        outline: profile.outline.clone(),
        despill_all: profile.despill == "all",
        green_gaps: false,
        base_palette: None,
        locked_grid: None,
    };
    // Python opens the facing as RGB: any alpha it has is dropped and the green keyed instead
    let opaque = Rgba { w, h, px: rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
    let res = pipeline::pixelize(&[opaque], &params).map_err(Failed::for_good)?;
    if !pal.is_array() && !palette_path(job).exists() {
        save_palette(job, &res.palette.iter().map(hex).collect::<Vec<_>>(), &format!("first pixelized clip ({clip})")).map_err(this_time)?;
    }
    let grid = json!({"size": res.grid.size, "source": res.grid.source, "resample": res.resample});
    Ok((res.rgba(0), res.palette.clone(), grid))
}

/// The queue's `sway` task: sway the given facing (else every facing that can), then check and export each,
/// as Python's worker does, so the export takes it at once.
pub fn task(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    let facings = match args.get("facing").and_then(Value::as_str).filter(|f| !f.is_empty()) {
        Some(f) => vec![f.to_string()],
        None => facings(job),
    };
    if facings.is_empty() {
        return Err(Failed::for_good("nothing to sway: approve the anchor (or generate facings) first"));
    }
    for f in &facings {
        if !sw_job::plain(f) {
            return Err(Failed::for_good("Facing and action must each be a single name."));
        }
        make(job, profile, f, args.get("strength"), args.get("stiffness"))?;
        let job = &Job::open(&job.root).map_err(Failed::for_good)?; // as make saved it: the settings export checks
        let clip = Map::from_iter([("facing".to_string(), json!(f)), ("action".to_string(), json!(ACTION))]);
        crate::qa::qa(job, profile, &clip)?;
        let mut both = clip.clone();
        both.insert("format".into(), json!("both"));
        crate::export::export(job, profile, &both)?;
    }
    Ok(json!({"facings": facings}))
}

#[cfg(test)]
mod tests {
    /// `np.rint` and `cvRound` take a half to the even neighbour (Rust's `round` takes it away from zero).
    #[test]
    fn halves_go_to_even() {
        assert_eq!([0.5, 1.5, 2.5, -0.5, -1.5, 0.49, 2.51].map(super::rint), [0, 2, 2, 0, -2, 0, 3]);
    }
}
