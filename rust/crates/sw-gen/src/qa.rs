//! The `qa` stage: check each pixelized set as the timeline plays it, and write `05_qa/<facing>/<action>/<set>/report.json`
//! (port of `core/stages.qa` and `qa/checks.run`). Errors fail the set; warnings say what to look at; nothing
//! here approves or changes anything.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::{np, Rgba};

use crate::clip::facing_action;
use crate::profile::Profile;
use crate::timeline::{self, py_repr};

// qa/checks.Thresholds
const POP_RATIO: f64 = 3.0;
const POP_MIN: f64 = 0.15;
const MAX_DUPLICATES: usize = 1;
const SIZE_CV: f64 = 0.12;
const STRAY_PX: usize = 3;
const LOOP_SEAM: f64 = 0.35;
const LOOP_SEAM_RATIO: f64 = 2.5;

fn thresholds() -> Value {
    json!({"pop_ratio": POP_RATIO, "pop_min": POP_MIN, "dup_eps": 0.0, "max_duplicates": MAX_DUPLICATES, "size_cv": SIZE_CV,
           "stray_px": STRAY_PX, "loop_seam": LOOP_SEAM, "loop_seam_ratio": LOOP_SEAM_RATIO})
}

type Mask = Vec<bool>;

fn bbox(a: &Mask, w: usize, h: usize) -> Option<[usize; 4]> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if a[y * w + x] {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    (x0 != usize::MAX).then(|| [x0, y0, x1 - x0 + 1, y1 - y0 + 1])
}

/// 1 - IoU of two silhouettes.
fn iou_dist(a: &Mask, b: &Mask) -> f64 {
    let union = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    let inter = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    if union == 0 { 0.0 } else { 1.0 - inter as f64 / union as f64 }
}

/// Opaque pixels with no opaque 4-neighbour.
fn stray(a: &Mask, w: usize, h: usize) -> usize {
    (0..w * h).filter(|&i| {
        let (x, y) = (i % w, i / w);
        a[i] && !((y > 0 && a[i - w]) || (y + 1 < h && a[i + w]) || (x > 0 && a[i - 1]) || (x + 1 < w && a[i + 1]))
    }).count()
}

fn abrupt_seam(distance: f64, median_step: f64) -> bool {
    distance > LOOP_SEAM && distance > LOOP_SEAM_RATIO * median_step.max(1e-6)
}

fn py_list(v: &[usize]) -> String {
    format!("[{}]", v.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", "))
}

/// `qa.checks.run` for the preserve-canvas layout.
pub fn run(cells: &[Rgba], placements: &[Value], palette_size: i64, looped: bool, playback_range: Option<(usize, usize)>, tags: &[Value]) -> Map<String, Value> {
    let n = cells.len();
    let (w, h) = (cells[0].w, cells[0].h);
    let alpha: Vec<Mask> = cells.iter().map(|c| c.px.chunks_exact(4).map(|p| p[3] > 0).collect()).collect();
    let (mut errors, mut warnings, mut reroll) = (Vec::<String>::new(), Vec::<String>::new(), std::collections::BTreeSet::<&str>::new());

    let bboxes: Vec<Option<[usize; 4]>> = alpha.iter().map(|a| bbox(a, w, h)).collect();
    let empty: Vec<usize> = (0..n).filter(|&i| bboxes[i].is_none()).collect();
    if !empty.is_empty() {
        errors.push(format!("empty frames: {}", py_list(&empty)));
        reroll.insert("select");
    }
    let adj: Vec<f64> = (0..n.saturating_sub(1)).map(|i| iou_dist(&alpha[i], &alpha[i + 1])).collect();
    let med = if adj.is_empty() { 0.0 } else { np::median(&adj) };
    let pops: Vec<usize> = adj.iter().enumerate().filter(|(_, d)| **d > POP_MIN && **d > POP_RATIO * med.max(1e-6)).map(|(i, _)| i).collect();
    if !pops.is_empty() {
        warnings.push(format!("motion pops between frames [{}]", pops.iter().map(|i| format!("({i}, {})", i + 1)).collect::<Vec<_>>().join(", ")));
        reroll.insert("select");
    }
    let dups: Vec<usize> = (0..n.saturating_sub(1)).filter(|&i| cells[i].px == cells[i + 1].px).collect();
    if dups.len() > MAX_DUPLICATES {
        warnings.push(format!("{} consecutive duplicate frames {}", dups.len(), py_list(&dups)));
        reroll.insert("select");
    }
    let edge: Vec<usize> = (0..n).filter(|&f| {
        let a = &alpha[f];
        (0..w).any(|x| a[x] || a[(h - 1) * w + x]) || (0..h).any(|y| a[y * w] || a[y * w + w - 1])
    }).collect();
    if !edge.is_empty() {
        errors.push(format!("sprite touches cell border in frames {}", py_list(&edge)));
        reroll.insert("layout/profile cell_size");
    }
    let heights: Vec<f64> = bboxes.iter().flatten().map(|b| b[3] as f64).collect();
    let cv = if heights.is_empty() {
        0.0
    } else {
        let k = heights.len() as f64;
        let mean = np::sum(&heights) / k;
        let sq: Vec<f64> = heights.iter().map(|x| (x - mean) * (x - mean)).collect();
        (np::sum(&sq) / k).sqrt() / mean
    };
    if cv > SIZE_CV {
        warnings.push(format!("sprite height varies (CV {cv:.2})"));
        reroll.insert("action video");
    }
    let mut colours = std::collections::HashSet::new();
    for (c, a) in cells.iter().zip(&alpha) {
        for (p, on) in c.px.chunks_exact(4).zip(a) {
            if *on {
                colours.insert([p[0], p[1], p[2]]);
            }
        }
    }
    if colours.len() as i64 > palette_size {
        errors.push(format!("{} colours used > palette {palette_size}", colours.len()));
        reroll.insert("pixelize");
    }
    let strays: Vec<usize> = alpha.iter().map(|a| stray(a, w, h)).collect();
    let most = strays.iter().copied().max().unwrap_or(0);
    if most > STRAY_PX {
        warnings.push(format!("stray pixels per frame up to {most}"));
        reroll.insert("pixelize");
    }
    let identical = placements.iter().all(|p| p == &placements[0]);
    if !identical {
        errors.push("preserve-canvas placements differ between frames (fake camera motion)".into());
        reroll.insert("layout");
    }
    let (start, end) = playback_range.unwrap_or((0, n - 1));
    let seam = if end > start { iou_dist(&alpha[end], &alpha[start]) } else { 0.0 };
    let loop_med = match playback_range {
        Some(_) if end > start => np::median(&adj[start..end]),
        Some(_) => 0.0,
        None => med,
    };
    if looped && abrupt_seam(seam, loop_med) {
        warnings.push(format!("loop seam {seam:.2} vs median step {loop_med:.2}"));
        reroll.insert("select (loop point)");
    }
    let mut tag_seams = Vec::new();
    for tag in tags {
        let (first, last) = (tag["start"].as_u64().unwrap_or(0) as usize, tag["end"].as_u64().unwrap_or(0) as usize);
        if tag["loop"] != true || first == last {
            continue;
        }
        let distance = iou_dist(&alpha[last], &alpha[first]);
        let step = np::median(&adj[first.min(last)..last.max(first)]);
        let warn = abrupt_seam(distance, step);
        let name = tag["name"].as_str().unwrap_or_default();
        if warn {
            warnings.push(format!("Animation tag {} loop seam {distance:.2} vs median step {step:.2}", py_repr(name)));
            reroll.insert("adjust animation tag endpoints");
        }
        tag_seams.push(json!({"name": name, "start": first, "end": last, "loop_seam_diff": np::py_round(distance, 4), "warning": warn}));
    }

    let mut r = Map::new();
    r.insert("status".into(), json!(if errors.is_empty() { "pass" } else { "fail" }));
    r.insert("errors".into(), json!(errors));
    r.insert("warnings".into(), json!(warnings));
    r.insert("reroll".into(), json!(reroll.into_iter().collect::<Vec<_>>()));
    r.insert("frame_count".into(), json!(n));
    r.insert("cell_size".into(), json!([w, h]));
    r.insert("sheet_size".into(), json!([w * n, h]));
    r.insert("layout".into(), json!("preserve-canvas"));
    r.insert("placements".into(), json!(placements));
    r.insert("placements_identical".into(), json!(identical));
    r.insert("bbox_per_frame".into(), json!(bboxes));
    r.insert("adjacent_silhouette_diff".into(), json!(adj.iter().map(|d| np::py_round(*d, 4)).collect::<Vec<_>>()));
    r.insert("duplicate_frames".into(), json!(dups));
    r.insert("motion_pops".into(), json!(pops));
    r.insert("edge_contact_frames".into(), json!(edge));
    r.insert("height_cv".into(), json!(np::py_round(cv, 4)));
    r.insert("palette_used".into(), json!(colours.len()));
    r.insert("palette_size".into(), json!(palette_size));
    r.insert("stray_pixels".into(), json!(strays));
    r.insert("loop".into(), json!(looped));
    r.insert("loop_seam_diff".into(), json!(np::py_round(seam, 4)));
    if let Some((s, e)) = playback_range {
        r.insert("playback_range".into(), json!([s, e]));
    }
    if !tag_seams.is_empty() {
        r.insert("tag_seams".into(), json!(tag_seams));
    }
    r.insert("thresholds".into(), thresholds());
    r
}

/// A PNG as Pillow's `convert("RGBA")` gives it (transparency kept from any kind of PNG).
pub(crate) fn read_rgba(path: &Path) -> Result<Rgba, String> {
    let bad = |e: &dyn std::fmt::Display| format!("cannot read the picture {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
    let info = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
    buf.truncate(info.buffer_size());
    let px: Vec<u8> = match info.color_type {
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Rgba => buf,
        png::ColorType::Grayscale => buf.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err(bad(&"palette not expanded")),
    };
    Ok(Rgba { w: info.width as usize, h: info.height as usize, px })
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", path.display()))
}

/// The numbered sets of a pixelized clip, only those of its last complete run when it records them.
pub fn action_sets(pdir: &Path) -> Vec<PathBuf> {
    let active: Option<Vec<String>> = read_json(&pdir.join("pixel_report.json")).ok().and_then(|r| {
        let p = &r["processing"];
        (p.is_object() && p["version"] == 1 && !timeline::truthy(&p["incomplete"]) && r["sets"].is_object())
            .then(|| r["sets"].as_object().unwrap().keys().filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map(|n| format!("{n}f")).collect())
    });
    let mut sets: Vec<PathBuf> = std::fs::read_dir(pdir).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
    sets.retain(|p| {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let digits = name.trim_end_matches('f');
        p.is_dir() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && active.as_ref().is_none_or(|a| a.contains(&name))
    });
    sets.sort();
    sets
}

/// The `qa` stage for one clip: every set it has, as its timeline plays it.
pub fn qa(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    let (facing, action) = facing_action(job, args)?;
    let pdir = job.root.join("04_pixel").join(&facing).join(&action);
    let prep = read_json(&pdir.join("pixel_report.json")).map_err(Failed::for_good)?;
    let pal_n = prep["palette"].as_array().map_or(0, Vec::len) as i64;
    let cap = match crate::pixel::current(job, profile).map_err(Failed::for_good)? {
        Some(c) => c.len() as i64,
        None => profile.palette_size() as i64,
    };
    let mut clips = Vec::new();
    for sd in action_sets(&pdir) {
        let clip = timeline::read_clip(&job.root, &sd).map_err(Failed::for_good)?;
        clip.require_valid().map_err(Failed::for_good)?;
        clips.push((sd, clip));
    }
    let mut results = Map::new();
    for (sd, clip) in clips {
        let cells: Vec<Rgba> = clip.items.iter().map(|f| read_rgba(&f.image)).collect::<Result<_, _>>().map_err(Failed::for_good)?;
        if cells.is_empty() {
            return Err(Failed::for_good("need at least one array to stack"));
        }
        if cells.iter().any(|c| (c.w, c.h) != (cells[0].w, cells[0].h)) {
            return Err(Failed::for_good("all input arrays must have the same shape"));
        }
        let mut places: Vec<Value> = read_json(&sd.join("placements.json")).map_err(Failed::for_good)?.as_array().cloned().unwrap_or_default();
        if places.len() == clip.sources.len() && !places.is_empty() {
            let by_source = |p: &Path| clip.sources.iter().position(|s| s == p);
            places = clip.items.iter().map(|f| by_source(&f.source).map_or(places[0].clone(), |i| places[i].clone())).collect();
        }
        let limit = if pal_n > 0 { pal_n.min(cap) } else { 1 << 30 };
        let tags = clip.describe_tags();
        let mut r = run(&cells, &places, limit, clip.playback.looped, clip.playback.frame_range(), &tags);
        r.insert("frame_files".into(), json!(clip.items.iter().map(|f| f.source_id()).collect::<Vec<_>>()));
        let signature = clip.playback.signature();
        if !signature.is_empty() {
            r.insert("timeline_playback".into(), Value::Object(signature));
        }
        if !tags.is_empty() {
            r.insert("timeline_tags".into(), json!(tags));
        }
        let alternates = timeline::alternate_images(&clip.items);
        if !alternates.is_empty() {
            r.insert("timeline_replacements".into(), Value::Object(alternates));
        }
        let order = clip.order();
        if !order.is_empty() {
            r.insert("timeline_order".into(), json!(order));
        }
        if let (Some(Value::Array(w)), Some(more)) = (r.get_mut("warnings"), prep["warnings"].as_array()) {
            w.extend(more.iter().cloned());
        }
        let set_name = sd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let out = job.root.join("05_qa").join(&facing).join(&action).join(&set_name);
        std::fs::create_dir_all(&out).map_err(|e| Failed::this_time(format!("cannot make {}: {e}", out.display())))?;
        write::replace(&out.join("report.json"), &dumps(&Value::Object(r.clone()), Some(2))).map_err(Failed::this_time)?;
        results.insert(set_name, r["status"].clone());
    }
    let status = if results.values().any(|s| s == "fail") { "fail" } else { "pass" };
    write::set_stage(&job.root, &format!("qa:{facing}/{action}"), status, Map::from_iter([("sets".to_string(), Value::Object(results.clone()))])).map_err(Failed::this_time)?;
    Ok(Value::Object(results))
}
