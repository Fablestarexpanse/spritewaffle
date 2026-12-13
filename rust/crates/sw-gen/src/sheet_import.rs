//! Your own character sheet (several views side by side, any background) as the job's anchor and facings
//! (port of `core/sheet_import.py`, the queue's `sheet` task). SAM 3 (ComfyUI, `sam3_mask`) cuts the figures
//! out; they are taken left to right, scaled by one factor and put on exact #00FF00 2048 x 2048 canvases on a
//! common foot line. W, SW and NW can be mirrored from E, SE and NE. Both stages are left for a person to
//! approve. Only PNG sheets are read here; `mine` leaves other pictures to the Python worker.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_frames::cv::{self, Img};
use sw_job::worker::Failed;
use sw_job::{pyjson, write, Job};

use crate::still::Render;
use crate::timeline::{py_repr, truthy};

pub const SLOT: &str = "sam3_mask";
const CANVAS: usize = 2048;
/// `builder.VIEW`'s facings, in its order.
const VIEW: [&str; 8] = ["S", "N", "E", "W", "NE", "NW", "SE", "SW"];
/// The facings that can be mirrored, and from which (`MIRROR`'s order).
const MIRROR: [(&str, &str); 3] = [("W", "E"), ("SW", "SE"), ("NW", "NE")];

/// Python's `repr` of a JSON value.
fn repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => py_repr(s),
        Value::Number(n) if n.is_f64() => pyjson::float(n.as_f64().unwrap_or_default()),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, v)| format!("{}: {}", py_repr(k), repr(v))).collect::<Vec<_>>().join(", ")),
    }
}

/// Python's `str` of a JSON value.
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => repr(other),
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `str(Path(s))` on Windows: either slash becomes `\`, empty and `.` parts go.
fn py_path(s: &str) -> String {
    let parts: Vec<&str> = s.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    let lead = if s.starts_with(['/', '\\']) { "\\" } else { "" };
    let joined = format!("{lead}{}", parts.join("\\"));
    if joined.is_empty() { ".".into() } else { joined }
}

/// Whether the Rust stage takes this task: a PNG sheet of 8 bits or fewer (or one that is not there, which it
/// refuses as Python does). Other pictures stay queued for the Python worker, which reads any format.
pub fn mine(args: &Map<String, Value>) -> bool {
    let Some(image) = args.get("image").and_then(Value::as_str) else { return true };
    let path = Path::new(image);
    if !path.exists() {
        return true;
    }
    let mut head = [0u8; 25];
    std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok()
        && head[..8] == *b"\x89PNG\r\n\x1a\n"
        && head[24] <= 8
}

/// Pillow's `convert("L")` of an RGB picture, then `> 127`.
fn mask_of(img: &Img) -> Vec<bool> {
    img.rgb().chunks_exact(3).map(|p| (u32::from(p[0]) * 19595 + u32::from(p[1]) * 38470 + u32::from(p[2]) * 7471 + 0x8000) >> 16 > 127).collect()
}

/// `split`: the `n` largest parts of the mask, left to right, as RGBA crops whose alpha is the blurred mask
/// (the part grown by one pixel).
fn split(rgb: &[u8], w: usize, h: usize, mask: &[bool], n: usize) -> Result<Vec<Img>, Failed> {
    let (labels, parts) = cv::components8(mask, w, h);
    if parts.len() < n {
        return Err(Failed::for_good(format!("found {} figures on the sheet, expected {n}", parts.len())));
    }
    let mut big: Vec<usize> = (0..parts.len()).collect();
    big.sort_by_key(|&i| std::cmp::Reverse(parts[i].area));
    big.truncate(n);
    big.sort_by(|a, b| parts[*a].centre.0.total_cmp(&parts[*b].centre.0));
    let alpha = cv::gaussian3_06(&mask.iter().map(|&m| f32::from(u8::from(m))).collect::<Vec<_>>(), w, h);
    Ok(big
        .into_iter()
        .map(|i| {
            let p = &parts[i];
            let own: Vec<bool> = (0..p.width * p.height).map(|k| labels[(p.top + k / p.width) * w + p.left + k % p.width] == i as u32 + 1).collect();
            let own = cv::dilate3(&own, p.width, p.height);
            let mut px = Vec::with_capacity(own.len() * 4);
            for (k, &o) in own.iter().enumerate() {
                let at = (p.top + k / p.width) * w + p.left + k % p.width;
                px.extend_from_slice(&rgb[at * 3..at * 3 + 3]);
                px.push(if o { (alpha[at] * 255.0) as u8 } else { 0 });
            }
            Img::new(p.width, p.height, 4, px)
        })
        .collect())
}

/// Python's slice length `[start:stop]` of a sequence of `len` items.
fn slice_len(start: isize, stop: isize, len: isize) -> isize {
    let fix = |i: isize| if i < 0 { (i + len).max(0) } else { i.min(len) };
    (fix(stop) - fix(start)).max(0)
}

/// `place_all`: one scale for every view (the tallest fills 45% of the canvas), each centred on the foot line
/// and laid over #00FF00 by its alpha. RGB canvases.
fn place_all(views: &[Img]) -> Result<Vec<Vec<u8>>, Failed> {
    let k = CANVAS as f64 * 0.45 / views.iter().map(|v| v.h).max().unwrap_or(1) as f64;
    let foot = (CANVAS as f64 * (0.5 + 0.45 / 2.0)) as isize;
    views
        .iter()
        .map(|v| {
            let (w, h) = (((v.w as f64 * k).round_ties_even() as usize).max(1), ((v.h as f64 * k).round_ties_even() as usize).max(1));
            let v = if k < 1.0 { cv::resize_area_to(v, w, h) } else { cv::resize_lanczos4(v, w, h) };
            let (x0, y0) = ((CANVAS as isize - w as isize).div_euclid(2), foot - h as isize);
            let cols = slice_len(x0, x0 + w as isize, CANVAS as isize);
            if cols != w as isize {
                // numpy's refusal for a view wider than the canvas
                return Err(Failed::for_good(if cols == 1 {
                    format!("could not broadcast input array from shape ({h},{w},3) into shape ({h},1,3)")
                } else {
                    format!("operands could not be broadcast together with shapes ({h},{cols},3) ({h},{w},1) ")
                }));
            }
            let mut canvas: Vec<u8> = [0u8, 255, 0].repeat(CANVAS * CANVAS);
            for y in 0..h {
                for x in 0..w {
                    let s = &v.px[(y * w + x) * 4..(y * w + x) * 4 + 4];
                    let a = f32::from(s[3]) / 255.0;
                    let at = ((y0 as usize + y) * CANVAS + x0 as usize + x) * 3;
                    for c in 0..3 {
                        let bg = f32::from(canvas[at + c]);
                        canvas[at + c] = (bg * (1.0 - a) + f32::from(s[c]) * a).clamp(0.0, 255.0) as u8;
                    }
                }
            }
            Ok(canvas)
        })
        .collect()
}

fn write_rgb(path: &Path, rgb: Vec<u8>, w: usize, h: usize) -> Result<(), Failed> {
    Img::new(w, h, 3, rgb).write(path).map_err(Failed::for_good)
}

/// The queue's `sheet` task: `image` (the sheet), `views` (the facing of each figure, left to right; one must be
/// S, which becomes the anchor), `subject` (what SAM 3 cuts out, "character"), `mirror` (true: W, SW and NW from
/// E, SE and NE when the sheet lacks them). Gives `{views, mirrored, missing, mask_coverage}`.
pub fn import(job: &Job, render: &mut dyn Render, args: &Map<String, Value>) -> Result<Value, Failed> {
    let missing_args: Vec<String> = ["image", "views"].iter().filter(|k| !args.get(**k).is_some_and(truthy)).map(|k| format!("'{k}'")).collect();
    if !missing_args.is_empty() {
        return Err(Failed::for_good(format!("missing args [{}]", missing_args.join(", "))));
    }
    let views_arg = &args["views"];
    let views: Vec<Value> = match views_arg {
        Value::Array(a) => a.clone(),
        Value::String(s) => s.chars().map(|c| json!(c.to_string())).collect(),
        other => return Err(Failed::for_good(format!("views must be a list of facings; got {}", repr(other)))),
    };
    let names: Vec<&str> = views.iter().filter_map(|v| v.as_str().filter(|s| VIEW.contains(s))).collect();
    let distinct = names.iter().collect::<std::collections::HashSet<_>>().len();
    if names.len() != views.len() || distinct != views.len() {
        let known = VIEW.iter().map(|v| py_repr(v)).collect::<Vec<_>>().join(", ");
        return Err(Failed::for_good(format!("views must be distinct facings from [{known}]; got {}", py_str(views_arg))));
    }
    if !names.contains(&"S") {
        return Err(Failed::for_good("one of the views must be the front (S): it becomes the anchor"));
    }
    let image = match &args["image"] {
        Value::String(s) => s.as_str(),
        other => return Err(Failed::this_time(format!("expected str, bytes or os.PathLike object, not {}", type_name(other)))),
    };
    let sheet = Path::new(image);
    if !sheet.exists() {
        return Err(Failed::for_good(py_path(image)));
    }
    let subject = py_str(args.get("subject").unwrap_or(&json!("character")));
    let mirror = args.get("mirror").is_none_or(truthy);

    let made = |e: std::io::Error, p: &Path| Failed::for_good(format!("cannot make {}: {e}", p.display()));
    let work = job.root.join("01_anchor").join("sheet");
    std::fs::create_dir_all(&work).map_err(|e| made(e, &work))?;
    let img = Img::read(sheet).map_err(Failed::this_time)?;
    let (w, h, rgb) = (img.w, img.h, img.rgb());
    let source = work.join("source.png");
    write_rgb(&source, rgb.clone(), w, h)?;

    let values = Map::from_iter([
        ("prompt".to_string(), json!(format!("{subject}:{}", views.len()))),
        ("ref_images".to_string(), json!([source.display().to_string()])),
    ]);
    let prov = render.run_template(SLOT, &values, &work.join("sam3")).map_err(Failed::this_time)?;
    let first = prov["files"].get(0).and_then(Value::as_str).ok_or_else(|| Failed::this_time("list index out of range"))?;
    let got = Img::read(Path::new(first)).map_err(Failed::this_time)?;
    if (got.w, got.h) != (w, h) {
        return Err(Failed::this_time(format!("SAM 3 gave a {} x {} mask for a {w} x {h} sheet", got.w, got.h)));
    }
    let mask = mask_of(&got);
    Img::new(w, h, 1, mask.iter().map(|&m| if m { 255 } else { 0 }).collect()).write(&work.join("mask.png")).map_err(Failed::for_good)?;

    let mut placed: Vec<(String, Vec<u8>)> = names.iter().map(|n| n.to_string()).zip(place_all(&split(&rgb, w, h, &mask, views.len())?)?).collect();
    if mirror {
        for (target, src) in MIRROR {
            if placed.iter().all(|(f, _)| f != target) {
                if let Some((_, from)) = placed.iter().find(|(f, _)| f == src) {
                    let flipped: Vec<u8> = from.chunks_exact(CANVAS * 3).flat_map(|row| row.chunks_exact(3).rev().flatten().copied().collect::<Vec<_>>()).collect();
                    placed.push((target.to_string(), flipped));
                }
            }
        }
    }
    let front = &placed.iter().find(|(f, _)| f == "S").expect("S is one of the views").1;
    write::stash(&job.root, "01_anchor/anchor.png").map_err(Failed::for_good)?;
    write_rgb(&job.root.join("01_anchor/anchor.png"), front.clone(), CANVAS, CANVAS)?;
    let fdir = job.root.join("02_facings");
    std::fs::create_dir_all(&fdir).map_err(|e| made(e, &fdir))?;
    for (f, im) in &placed {
        write::stash(&job.root, &format!("02_facings/{f}.png")).map_err(Failed::for_good)?;
        write_rgb(&fdir.join(format!("{f}.png")), im.clone(), CANVAS, CANVAS)?;
    }
    let mut mirrored: Vec<String> = placed.iter().map(|(f, _)| f.clone()).filter(|f| !names.contains(&f.as_str())).collect();
    mirrored.sort();
    let missing: Vec<&str> = VIEW.iter().copied().filter(|v| placed.iter().all(|(f, _)| f != v)).collect();
    let from: Map<String, Value> = mirrored.iter().map(|f| (f.clone(), json!({"from": MIRROR.iter().find(|(t, _)| t == f).map(|(_, s)| *s)}))).collect();
    let report = json!({"source": "sheet", "facings": {}, "mirrored": from, "warnings": [], "diagonals": "sheet"});
    write::replace(&fdir.join("facings_report.json"), &pyjson::dumps(&report, Some(2))).map_err(Failed::for_good)?;
    write::mutate(&job.root, |meta| {
        if let Some(inputs) = meta.get_mut("inputs").and_then(Value::as_object_mut) {
            inputs.insert("sheet".into(), json!(py_path(image)));
            inputs.insert("sheet_views".into(), views_arg.clone());
            inputs.shift_remove("project_reference_id");
        }
    })
    .map_err(Failed::for_good)?;
    let info = |pairs: Vec<(&str, Value)>| pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Map<_, _>>();
    write::log_provenance(&job.root, "01_anchor/anchor.png", info(vec![
        ("source", json!(py_path(image))), ("method", json!("sheet import (SAM 3)")), ("views", views_arg.clone()), ("mirrored", json!(mirrored)),
    ]))
    .map_err(Failed::for_good)?;
    write::set_stage(&job.root, "anchor", "review", info(vec![("source", json!("sheet"))])).map_err(Failed::for_good)?;
    write::set_stage(&job.root, "facings", "review", info(vec![
        ("source", json!("sheet")), ("from_sheet", views_arg.clone()), ("mirrored", json!(mirrored)), ("missing", json!(missing)),
    ]))
    .map_err(Failed::for_good)?;
    let coverage = sw_pixel::np::py_round(mask.iter().filter(|&&m| m).count() as f64 / mask.len() as f64, 3);
    Ok(json!({"views": views_arg, "mirrored": mirrored, "missing": missing, "mask_coverage": coverage}))
}
