//! The sprite-stack build (port of `stack.stage.build` and `set_front`, the queue's `stack` task, with the parts of
//! `stack/carve.py` it uses): voxels from the 3D model (`02_ortho/model.glb`, see `mesh3d`) or carved from the
//! four orthographic views, then `06_export/stack/<name>_slices.png` + `.json`, `_top.png`, `_turntable.gif`,
//! `_rotations.png` + `.json`, and for a prop a character stands inside, `_rotations_back.png` and
//! `_rotations_front.png`. Each slice is turned with OpenCV's nearest-neighbour warp, so every picture is Python's.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_frames::cv::{self, Img};
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::pipeline::{self, Palette, Params};
use sw_pixel::{chroma, Rgba};

use crate::mesh3d::{self, Grid};
use crate::pixel::{hex, read_png, style_post, write_png};
use crate::profile::Profile;
use crate::timeline::{py_repr, truthy};
use crate::{prompt, still};

const VIEWS: [&str; 4] = ["front", "back", "right", "top"];
const STEPS: usize = 16;

fn py_path(root: &Path, rel: &str) -> String {
    format!("{}\\{}", root.display().to_string().replace('/', "\\"), rel.replace('/', "\\"))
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

/// Python's `float(v)`.
fn py_float(v: &Value) -> Result<f64, Failed> {
    match v {
        Value::Bool(b) => Ok(*b as u8 as f64),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|_| !s.contains('_'))
            .ok_or_else(|| Failed::for_good(format!("could not convert string to float: {}", py_repr(s)))),
        _ => Err(Failed::this_time(format!("float() argument must be a string or a real number, not '{}'", type_name(v)))),
    }
}

/// The task's `front` (`stack.stage.set_front`): where a character stands inside the prop, as fractions of the
/// top view, or nothing to switch the walk-through layers off.
fn set_front(job: &Job, front: &Value) -> Result<(), Failed> {
    let f = if truthy(front) { front.as_object().ok_or_else(|| Failed::this_time(format!("'{}' object has no attribute 'get'", type_name(front))))? } else { &Map::new() };
    let (x, z) = (f.get("x").unwrap_or(&Value::Null), f.get("z").unwrap_or(&Value::Null));
    if x.is_null() || z.is_null() {
        return write::mutate(&job.root, |meta| {
            if let Some(i) = meta.get_mut("inputs").and_then(Value::as_object_mut) {
                i.shift_remove("stack_front");
            }
        }).map_err(Failed::this_time);
    }
    let (x, z) = (py_float(x)?, py_float(z)?);
    if !((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&z)) {
        return Err(Failed::for_good("stand point must be 0..1 across and in depth"));
    }
    let stand = json!({"x": sw_pixel::np::py_round(x, 3), "z": sw_pixel::np::py_round(z, 3)});
    write::mutate(&job.root, |meta| {
        if let Some(i) = meta.get_mut("inputs").and_then(Value::as_object_mut) {
            i.insert("stack_front".into(), stand);
        }
    }).map_err(Failed::this_time)
}

fn whole(args: &Map<String, Value>, key: &str, default: u64, least: u64) -> Result<usize, Failed> {
    match args.get(key) {
        None => Ok(default as usize),
        Some(v) => v.as_u64().filter(|n| *n >= least).map(|n| n as usize)
            .ok_or_else(|| Failed::for_good(format!("{key} must be a whole number, {least} or more; got {v}"))),
    }
}

/// The queue's `stack` task: `front` (the stand point, when given), `height` (layers, 24), `layer_px` (1) and
/// `method` ("3d", the default, or "carve").
pub fn task(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    if let Some(front) = args.get("front") {
        set_front(job, front)?;
    }
    let job = &Job::open(&job.root).map_err(Failed::this_time)?;
    let style = still::text(job.inputs().get("style")).unwrap_or("pixel");
    prompt::style(style).map_err(Failed::for_good)?;
    if style_post(style) != Some("pixel") {
        return Err(Failed::this_time(format!("sprite stacking is pixel art only; this job's style is '{style}'")));
    }
    let height = whole(args, "height", 24, 1)?;
    let layer_px = whole(args, "layer_px", 1, 0)?;
    let method = args.get("method").cloned().unwrap_or(json!("3d"));
    match method.as_str() {
        Some("3d") => from_model(job, profile, height, layer_px),
        Some("carve") => carved(job, profile, height, layer_px),
        _ => Err(Failed::for_good("method must be '3d' or 'carve'")),
    }
}

fn from_model(job: &Job, profile: &Profile, height: usize, layer_px: usize) -> Result<Value, Failed> {
    let glb = job.root.join("02_ortho/model.glb");
    if !glb.exists() {
        return Err(Failed::for_good("no 3D model yet: run the 3D model step first"));
    }
    let mesh = mesh3d::read_glb(&glb, &py_path(&job.root, "02_ortho/model.glb")).map_err(Failed::for_good)?;
    let mut g = mesh3d::voxelize(&mesh, height).map_err(|r| if r.1 { Failed::this_time(r.0) } else { Failed::for_good(r.0) })?;
    let trimmed = mesh3d::trim_strands(&mut g);
    let jp = job_palette(job)?;
    let fixed = match profile.locked_palette() {
        Some(list) => Some(list),
        None => colours(jp)?,
    };
    let pal = mesh3d::quantize(&mut g, profile.palette_size(), fixed.as_deref()).map_err(Failed::for_good)?;
    let mut out = export(job, &g, &pal, layer_px, "3d")?;
    out.insert("strands_trimmed".into(), json!(trimmed));
    Ok(Value::Object(out))
}

/// `job_palette.get(job)`: the job's palette file, if it has one.
fn job_palette(job: &Job) -> Result<Option<Value>, Failed> {
    let path = job.root.join("04_pixel/palette.json");
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(None) };
    serde_json::from_str(&text).map(Some).map_err(|e| Failed::for_good(format!("{}: {e}", path.display())))
}

/// `jp["colours"] if jp else None`.
fn colours(jp: Option<Value>) -> Result<Option<Vec<String>>, Failed> {
    let Some(jp) = jp.filter(truthy) else { return Ok(None) };
    let colours = jp.as_object().ok_or_else(|| Failed::this_time("the job palette is not an object"))?
        .get("colours").ok_or_else(|| Failed::for_good("'colours'"))?;
    let list = colours.as_array().and_then(|l| l.iter().map(|c| c.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
        .ok_or_else(|| Failed::for_good("the job palette's colours are not a list of #rrggbb"))?;
    Ok(Some(list))
}

fn carved(job: &Job, profile: &Profile, height: usize, layer_px: usize) -> Result<Value, Failed> {
    let src = job.root.join("02_ortho");
    let missing: Vec<String> = VIEWS.iter().filter(|v| !src.join(format!("{v}.png")).exists()).map(|v| format!("'{v}'")).collect();
    if !missing.is_empty() {
        return Err(Failed::for_good(format!("orthographic views missing: [{}]", missing.join(", "))));
    }
    let imgs: Vec<Rgba> = VIEWS.iter().map(|v| read_png(&src.join(format!("{v}.png"))).map(|mut im| {
        im.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);              // convert("RGB")
        im
    })).collect::<Result<_, _>>().map_err(Failed::for_good)?;
    let f = &imgs[0];
    let rgb: Vec<u8> = f.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    let keyed = chroma::key(&rgb, f.w, f.h, false);
    let rows: Vec<usize> = (0..f.h).filter(|y| (0..f.w).any(|x| keyed[(y * f.w + x) * 4 + 3] > 0)).collect();
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Err(Failed::this_time("index -1 is out of bounds for axis 0 with size 0"));
    };
    let size = (((last - first + 1) as f64 / height as f64).round_ties_even() as usize).max(1);
    if imgs.iter().any(|im| (im.w, im.h) != (f.w, f.h)) {
        return Err(Failed::for_good("all input arrays must have the same shape"));
    }
    let params = Params {
        palette: match profile.locked_palette() {
            Some(list) => Palette::Fixed(pipeline::colours(&list).map_err(Failed::for_good)?),
            None => Palette::Size(profile.palette_size()),
        },
        pixel_size: Some(size),
        despill_all: profile.despill == "all",
        outline: "none".into(),
        ..Params::default()
    };
    let res = pipeline::pixelize(&imgs, &params).map_err(Failed::this_time)?;
    let g = carve(&res.rgba(0), &res.rgba(2), &res.rgba(3), Some(&res.rgba(1))).map_err(Failed::for_good)?;
    Ok(Value::Object(export(job, &g, &res.palette, layer_px, "carve")?))
}

// ---- carve.py ----

fn crop(img: &Rgba) -> Result<Rgba, String> {
    let on = |x: usize, y: usize| img.px[(y * img.w + x) * 4 + 3] > 0;
    let ys: Vec<usize> = (0..img.h).filter(|y| (0..img.w).any(|x| on(x, *y))).collect();
    let xs: Vec<usize> = (0..img.w).filter(|x| (0..img.h).any(|y| on(*x, y))).collect();
    let (Some(&y0), Some(&y1), Some(&x0), Some(&x1)) = (ys.first(), ys.last(), xs.first(), xs.last()) else { return Err("empty view".into()) };
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    let px = (y0..=y1).flat_map(|y| img.px[(y * img.w + x0) * 4..(y * img.w + x1 + 1) * 4].to_vec()).collect();
    Ok(Rgba { w, h, px })
}

fn fit(img: Rgba, w: usize, h: usize) -> Rgba {
    if (img.w, img.h) == (w, h) { img } else { pipeline::resize_nearest(&img, w, h) }
}

/// `carve.carve(Views(front, right, top, back))`: the visual hull of the three outlines (each cropped, the side
/// and top scaled to the front), each voxel coloured by the view that sees it first: top, front, back, right,
/// left (the right mirrored), else the front.
pub fn carve(front: &Rgba, right: &Rgba, top: &Rgba, back: Option<&Rgba>) -> Result<Grid, String> {
    let (f, r, t) = (crop(front)?, crop(right)?, crop(top)?);
    let (h, w) = (f.h, f.w);
    let d = ((r.w * h) as f64 / r.h as f64).round_ties_even().max(1.0) as usize;
    let (r, t) = (fit(r, d, h), fit(t, w, d));
    let b = match back {
        Some(b) => Some(fit(crop(b)?, w, h)),
        None => None,
    };
    let px = |im: &Rgba, row: usize, col: usize| -> [u8; 4] { let i = (row * im.w + col) * 4; [im.px[i], im.px[i + 1], im.px[i + 2], im.px[i + 3]] };
    let mut g = Grid { h, d, w, occ: vec![false; h * d * w], col: vec![[0; 3]; h * d * w] };
    for z in 0..h {
        for y in 0..d {
            for x in 0..w {
                let i = g.at(z, y, x);
                g.occ[i] = px(&f, h - 1 - z, x)[3] > 0 && px(&r, h - 1 - z, y)[3] > 0 && px(&t, d - 1 - y, x)[3] > 0;
            }
        }
    }
    let rgb = |p: [u8; 4]| [p[0], p[1], p[2]];
    let front_c = |z: usize, x: usize| rgb(px(&f, h - 1 - z, x));
    let back_c = |z: usize, x: usize| match &b { Some(b) => rgb(px(b, h - 1 - z, w - 1 - x)), None => front_c(z, x) };
    let side_c = |z: usize, y: usize| rgb(px(&r, h - 1 - z, y));
    let mut have = vec![false; h * d * w];
    let mut paint = |g: &mut Grid, i: usize, c: [u8; 3]| {
        if g.occ[i] && !have[i] {
            g.col[i] = c;
            have[i] = true;
        }
    };
    for y in 0..d {                                                     // the top voxel of each column
        for x in 0..w {
            if let Some(z) = (0..h).rev().find(|z| g.occ[g.at(*z, y, x)]) {
                let (i, c) = (g.at(z, y, x), rgb(px(&t, d - 1 - y, x)));
                paint(&mut g, i, c);
            }
        }
    }
    for z in 0..h {
        for x in 0..w {
            if let Some(y) = (0..d).find(|y| g.occ[g.at(z, *y, x)]) {
                let i = g.at(z, y, x);
                paint(&mut g, i, front_c(z, x));
            }
        }
    }
    for z in 0..h {
        for x in 0..w {
            if let Some(y) = (0..d).rev().find(|y| g.occ[g.at(z, *y, x)]) {
                let i = g.at(z, y, x);
                paint(&mut g, i, back_c(z, x));
            }
        }
    }
    for xs in [(0..w).rev().collect::<Vec<_>>(), (0..w).collect()] {      // from the right, then the left
        for z in 0..h {
            for y in 0..d {
                if let Some(&x) = xs.iter().find(|x| g.occ[g.at(z, y, **x)]) {
                    let i = g.at(z, y, x);
                    paint(&mut g, i, side_c(z, y));
                }
            }
        }
    }
    for z in 0..h {
        for y in 0..d {
            for x in 0..w {
                let i = g.at(z, y, x);
                paint(&mut g, i, front_c(z, x));
            }
        }
    }
    Ok(g)
}

/// `carve.slices`: one top-down picture a layer, bottom first; rows back to front, so the front is at the bottom.
fn slices(g: &Grid) -> Vec<Img> {
    (0..g.h).map(|z| {
        let px = (0..g.d).rev().flat_map(|y| (0..g.w).map(move |x| (y, x))).flat_map(|(y, x)| {
            let i = g.at(z, y, x);
            let c = g.col[i];
            [c[0], c[1], c[2], if g.occ[i] { 255 } else { 0 }]
        }).collect();
        Img::new(g.w, g.d, 4, px)
    }).collect()
}

struct Stage {
    d: usize,
    w: usize,
    side: usize,
    canvas_h: usize,
}

impl Stage {
    fn new(sl: &[Img], layer_px: usize) -> Stage {
        let (d, w) = (sl[0].h, sl[0].w);
        let side = (d as f64).hypot(w as f64).ceil() as usize + 2;
        Stage { d, w, side, canvas_h: side + sl.len() * layer_px + 2 }
    }

    fn matrix(&self, angle: f64) -> [f64; 6] {
        let (w, d, side) = (self.w as f64, self.d as f64, self.side as f64);
        let mut m = cv::rotation_matrix(w / 2.0, d / 2.0, angle);
        m[2] += side / 2.0 - w / 2.0;
        m[5] += side / 2.0 - d / 2.0;
        m
    }

    /// Where the stand point lands after the turn: numpy's `M @ [x, y, 1]` (its BLAS adds y's product, then x's
    /// fused, then the offset; measured).
    fn stand(&self, m: &[f64; 6], stand: (f64, f64)) -> (f64, f64) {
        let (x, y) = (stand.0 * self.w as f64, stand.1 * self.d as f64);
        (m[0].mul_add(x, m[1] * y) + m[2], m[3].mul_add(x, m[4] * y) + m[5])
    }

    fn blank(&self) -> Img {
        Img::new(self.side, self.canvas_h, 4, vec![0; self.side * self.canvas_h * 4])
    }

    /// `carve.render` (and with a stand point, `render_split`'s back and front layers): each slice turned and
    /// drawn `layer_px` higher than the one below.
    fn render(&self, sl: &[Img], angle: f64, layer_px: usize, stand: Option<(f64, f64)>) -> (Img, Img) {
        let m = self.matrix(angle);
        let sy = stand.map(|s| self.stand(&m, s).1);
        let (mut back, mut front) = (self.blank(), self.blank());
        for (z, s) in sl.iter().enumerate() {
            let rot = cv::warp_affine_nearest(s, &m, self.side, self.side);
            let y0 = self.canvas_h - self.side - z * layer_px - 1;
            for r in 0..self.side {
                let near_row = sy.is_some_and(|sy| r as f64 > sy);
                for c in 0..self.side {
                    let i = (r * self.side + c) * 4;
                    if rot.px[i + 3] == 0 {
                        continue;
                    }
                    let o = ((y0 + r) * self.side + c) * 4;
                    if near_row {
                        front.px[o..o + 4].copy_from_slice(&rot.px[i..i + 4]);
                        back.px[o..o + 4].fill(0);
                    } else {
                        back.px[o..o + 4].copy_from_slice(&rot.px[i..i + 4]);
                    }
                }
            }
        }
        (back, front)
    }

    /// `carve.stand_px`: the stand point's floor in the canvas at a turn.
    fn feet(&self, angle: f64, stand: (f64, f64)) -> [i64; 2] {
        let (x, y) = self.stand(&self.matrix(angle), stand);
        [x.round_ties_even() as i64, (((self.canvas_h - self.side) as i64 - 1) as f64 + y).round_ties_even() as i64]
    }
}

/// `carve.top_view`: the stack from above; what stands on the ground (the lowest quarter of layers) solid, what
/// is only higher up faded (alpha 90).
fn top_view(sl: &[Img]) -> Img {
    let (d, w) = (sl[0].h, sl[0].w);
    let low = ((sl.len() as f64 * 0.25).round_ties_even() as usize).max(1);
    let mut out = vec![0u8; d * w * 4];
    for s in sl {
        for i in 0..d * w {
            if s.px[i * 4 + 3] > 0 {
                out[i * 4..i * 4 + 4].copy_from_slice(&s.px[i * 4..i * 4 + 4]);
            }
        }
    }
    for i in 0..d * w {
        out[i * 4 + 3] = if out[i * 4 + 3] > 0 { 90 } else { 0 };
    }
    let mut foot = vec![false; d * w];
    for s in sl.iter().take(low) {
        for i in 0..d * w {
            if s.px[i * 4 + 3] > 0 {
                out[i * 4..i * 4 + 4].copy_from_slice(&s.px[i * 4..i * 4 + 4]);
                foot[i] = true;
            }
        }
    }
    for i in 0..d * w {
        if foot[i] {
            out[i * 4 + 3] = 255;
        }
    }
    Img::new(w, d, 4, out)
}

fn rgba(img: Img) -> Rgba {
    Rgba { w: img.w, h: img.h, px: img.px }
}

/// Pictures side by side.
fn side_by_side(imgs: &[Img]) -> Rgba {
    let (w, h) = (imgs[0].w, imgs[0].h);
    let mut px = Vec::with_capacity(w * h * 4 * imgs.len());
    for y in 0..h {
        for im in imgs {
            px.extend_from_slice(&im.px[y * w * 4..(y + 1) * w * 4]);
        }
    }
    Rgba { w: w * imgs.len(), h, px }
}

fn bigger(img: &Img, k: usize) -> Rgba {
    let (w, h) = (img.w * k, img.h * k);
    let px = (0..h).flat_map(|y| (0..w).flat_map(move |x| { let i = ((y / k) * img.w + x / k) * 4; [i, i + 1, i + 2, i + 3] })).map(|i| img.px[i]).collect();
    Rgba { w, h, px }
}

fn put(path: &Path, text: &str) -> Result<(), Failed> {
    std::fs::write(path, text).map_err(|e| Failed::this_time(format!("cannot write {}: {e}", path.display())))
}

/// `stage._export`: the files, the stage done, and the result.
fn export(job: &Job, g: &Grid, palette: &[[u8; 3]], layer_px: usize, method: &str) -> Result<Map<String, Value>, Failed> {
    let name = job.meta["character"].as_str().ok_or_else(|| Failed::for_good("'character'"))?.to_string();
    let out = job.root.join("06_export/stack");
    std::fs::create_dir_all(&out).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", out.display())))?;
    let file = |suffix: &str| out.join(format!("{name}{suffix}"));
    let sl = slices(g);
    let (hh, dd, ww) = (g.h, g.d, g.w);
    let voxels = g.occ.iter().filter(|o| **o).count();
    let strip = side_by_side(&sl);
    write_png(&file("_slices.png"), &strip).map_err(Failed::this_time)?;
    put(&file("_slices.json"), &dumps(&json!({
        "name": name, "slices": hh, "slice_size": [ww, dd], "order": "bottom_to_top", "layer_px": layer_px,
        "front": "bottom edge of each slice", "voxels": voxels,
        "rects": (0..hh).map(|z| json!([z * ww, 0, ww, dd])).collect::<Vec<_>>(),
        "method": method, "palette": palette.iter().map(hex).collect::<Vec<_>>()}), Some(2)))?;
    write_png(&file("_top.png"), &rgba(top_view(&sl))).map_err(Failed::this_time)?;
    let st = Stage::new(&sl, layer_px);
    let frames: Vec<Rgba> = (0..STEPS).map(|i| bigger(&st.render(&sl, (360 * i) as f64 / STEPS as f64, layer_px, None).0, 4)).collect();
    crate::sheet::write_gif(&file("_turntable.gif"), &frames, &[90; STEPS], true).map_err(Failed::this_time)?;
    let angles: Vec<usize> = (0..360).step_by(45).collect();
    let rots: Vec<Img> = angles.iter().map(|a| st.render(&sl, *a as f64, layer_px, None).0).collect();
    write_png(&file("_rotations.png"), &side_by_side(&rots)).map_err(Failed::this_time)?;
    let (cw, ch) = (rots[0].w, rots[0].h);
    let mut meta = json!({"angles": angles, "cell": [cw, ch], "rects": (0..8).map(|i| json!([i * cw, 0, cw, ch])).collect::<Vec<_>>()});
    for suffix in ["_rotations_back.png", "_rotations_front.png"] {
        if file(suffix).exists() {
            std::fs::remove_file(file(suffix)).map_err(|e| Failed::this_time(format!("cannot remove {}: {e}", file(suffix).display())))?;
        }
    }
    let front = job.inputs().get("stack_front").cloned().unwrap_or(Value::Null);
    if truthy(&front) {
        let at = |k: &str| front.as_object().ok_or_else(|| Failed::this_time("the stand point is not an object"))?
            .get(k).ok_or_else(|| Failed::for_good(format!("'{k}'")))?.as_f64().ok_or_else(|| Failed::this_time("the stand point is not a number"));
        let stand = (at("x")?, at("z")?);
        let pairs: Vec<(Img, Img)> = angles.iter().map(|a| st.render(&sl, *a as f64, layer_px, Some(stand))).collect();
        let (backs, fronts): (Vec<Img>, Vec<Img>) = pairs.into_iter().unzip();
        write_png(&file("_rotations_back.png"), &side_by_side(&backs)).map_err(Failed::this_time)?;
        write_png(&file("_rotations_front.png"), &side_by_side(&fronts)).map_err(Failed::this_time)?;
        meta["walk_through"] = json!({"back": format!("{name}_rotations_back.png"), "front": format!("{name}_rotations_front.png"),
            "stand": front, "draw": "back, then the character standing there, then front",
            "feet_px": angles.iter().map(|a| st.feet(*a as f64, stand)).collect::<Vec<_>>()});
    }
    put(&file("_rotations.json"), &dumps(&meta, Some(2)))?;
    let info = Map::from_iter([("slices".to_string(), json!(hh)), ("size".to_string(), json!([ww, dd])),
                               ("voxels".to_string(), json!(voxels)), ("method".to_string(), json!(method))]);
    write::set_stage(&job.root, "stack", "done", info).map_err(Failed::this_time)?;
    Ok(Map::from_iter([("slices".to_string(), json!(hh)), ("slice_size".to_string(), json!([ww, dd])), ("voxels".to_string(), json!(voxels)),
                       ("dir".to_string(), json!(py_path(&job.root, "06_export/stack"))), ("method".to_string(), json!(method))]))
}
