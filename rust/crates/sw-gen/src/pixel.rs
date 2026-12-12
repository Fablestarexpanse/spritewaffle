//! The `pixelize` stage (port of `core/stages.pixel` and `_write_pixel_sets`, with the parts of
//! `core/job_palette.py`, `core/processing.py` and `export/receipt.py` it needs). Pixel style: the union of a
//! clip's selected sets is pixelized as ONE batch (one palette, temporal order). Painted styles (hand-painted,
//! anime, comic): keyed and scaled by one factor for the clip, full colour (`sw_frames::smooth`). Then every
//! set is laid out in its cell and written to `04_pixel/<facing>/<action>/<n>f/`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_frames::layout::{self, Placement};
use sw_frames::smooth;
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::pipeline::{self, Palette, Params};
use sw_pixel::{chroma, np, Rgba};

use crate::clip::{facing_action, hex_sha256, require_extracted};
use crate::profile::Profile;

const FACINGS: [&str; 8] = ["S", "SE", "E", "NE", "N", "NW", "W", "SW"];
const MAX_COLOURS: usize = 256;

pub(crate) fn this_time(e: impl std::fmt::Display) -> Failed {
    Failed::this_time(e.to_string())
}

/// The job's style (`inputs.style`, "pixel" when unset).
pub fn style(job: &Job) -> String {
    job.inputs().get("style").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("pixel").to_string()
}

/// A style's post-processing (`prompts/styles.py`): "pixel", or "smooth" for the painted styles. None: unknown.
pub(crate) fn style_post(name: &str) -> Option<&'static str> {
    match name {
        "pixel" => Some("pixel"),
        "painted" | "anime" | "comic" => Some("smooth"),
        _ => None,
    }
}

/// The painted styles are laid out at this many times the profile's sizes (`styles.STYLES[...]["scale"]`).
const SMOOTH_SCALE: usize = 4;

/// A PNG as Pillow's `convert("RGBA" if mode == "RGBA" else "RGB")` gives it (`frames.video.load`): alpha
/// is kept only from an RGBA file; any other picture is opaque.
pub fn read_png(path: &Path) -> Result<Rgba, String> {
    let bad = |e: &dyn std::fmt::Display| format!("cannot read the picture {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
    let keep_alpha = reader.info().color_type == png::ColorType::Rgba;
    let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
    let info = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
    buf.truncate(info.buffer_size());
    let px: Vec<u8> = match info.color_type {
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Rgba => buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], if keep_alpha { p[3] } else { 255 }]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], 255]).collect(),
        png::ColorType::Indexed => return Err(bad(&"palette not expanded")),
    };
    Ok(Rgba { w: info.width as usize, h: info.height as usize, px })
}

pub fn write_png(path: &Path, img: &Rgba) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.w as u32, img.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    w.write_image_data(&img.px).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

pub(crate) fn hex(c: &[u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", path.display()))
}

// ---- the job palette (core/job_palette.py) ----

pub(crate) fn palette_path(job: &Job) -> PathBuf {
    job.root.join("04_pixel").join("palette.json")
}

/// `#rrggbb` only, lower case, each once, at most 256.
fn clean_colours(colours: &[String]) -> Result<Vec<String>, String> {
    if colours.iter().any(|c| c.len() != 7 || !c.starts_with('#') || !c[1..].chars().all(|d| d.is_ascii_hexdigit())) {
        return Err("Provide an array of colours in #RRGGBB format".into());
    }
    let mut out: Vec<String> = Vec::new();
    for c in colours.iter().map(|c| c.to_lowercase()) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    if out.is_empty() {
        return Err("palette is empty".into());
    }
    if out.len() > MAX_COLOURS {
        return Err(format!("palette has {} colours; the limit is {MAX_COLOURS}", out.len()));
    }
    Ok(out)
}

pub(crate) fn save_palette(job: &Job, colours: &[String], source: &str) -> Result<Vec<String>, String> {
    let colours = clean_colours(colours)?;
    let path = palette_path(job);
    std::fs::create_dir_all(path.parent().expect("inside the job")).map_err(|e| e.to_string())?;
    write::replace(&path, &dumps(&json!({"colours": colours, "source": source}), Some(2)))?;
    let info = Map::from_iter([("method".to_string(), json!("job palette")), ("source".to_string(), json!(source)), ("colours".to_string(), json!(colours.len()))]);
    write::log_provenance(&job.root, "04_pixel/palette.json", info)?;
    Ok(colours)
}

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array().map(|l| l.iter().map(|c| c.as_str().unwrap_or_default().to_string()).collect())
}

/// The fixed palette in force, without fitting or writing anything: the profile's locked one, the job's
/// `palette.json`, else the project palette captured when the job was made.
pub(crate) fn current(job: &Job, profile: &Profile) -> Result<Option<Vec<String>>, String> {
    if let Some(locked) = profile.locked_palette() {
        return Ok(Some(locked));
    }
    let path = palette_path(job);
    if path.exists() {
        return Ok(strings(&read_json(&path)?["colours"]));
    }
    Ok(job.inputs().get("project_palette").and_then(strings).filter(|l| !l.is_empty()))
}

/// The anchor and every facing still there is, opaque (as Pillow's `convert("RGB")`).
fn stills(job: &Job) -> Result<Vec<Rgba>, String> {
    let files = std::iter::once(job.root.join("01_anchor/anchor.png")).chain(FACINGS.iter().map(|f| job.root.join(format!("02_facings/{f}.png"))));
    files.filter(|p| p.exists()).map(|p| read_png(&p).map(|mut img| {
        img.px.chunks_exact_mut(4).for_each(|c| c[3] = 255);
        img
    })).collect()
}

/// (colours, "character/job") of the base job's palette when this job is a variant.
fn family_base(job: &Job, profile: &Profile) -> Result<Option<(Vec<String>, String)>, String> {
    let Some(base) = job.inputs().get("base_job").and_then(Value::as_str).filter(|b| !b.is_empty()) else { return Ok(None) };
    let base = Path::new(base);
    if !base.join("job.json").exists() {
        return Ok(None);
    }
    let base = Job::open(base)?;
    let colours = match current(&base, profile)? {
        Some(c) => Some(c),
        None => from_stills(&base, profile)?,
    };
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(colours.map(|c| (c, format!("{}/{}", base.root.parent().map(name).unwrap_or_default(), name(&base.root)))))
}

/// Fit `palette_size` colours on the anchor and all facings at the profile's sprite height; a variant
/// keeps its base's colours and adds what is new. None when the job has no stills.
fn from_stills(job: &Job, profile: &Profile) -> Result<Option<Vec<String>>, String> {
    let imgs = stills(job)?;
    let Some(first) = imgs.first() else { return Ok(None) };
    let rgb: Vec<u8> = first.px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
    let keyed = chroma::key(&rgb, first.w, first.h, false);
    let rows: Vec<usize> = (0..first.h).filter(|y| (0..first.w).any(|x| keyed[(y * first.w + x) * 4 + 3] > 0)).collect();
    let (Some(top), Some(bottom)) = (rows.first(), rows.last()) else { return Ok(None) };
    let size = match profile.pixel_size {
        Some(s) if s != 0 => s as usize,
        _ => ((((bottom - top + 1) as f64) / profile.sprite_height_px as f64).round_ties_even() as usize).max(1),
    };
    let fam = family_base(job, profile)?;
    let p = Params {
        palette: Palette::Size(profile.palette_size()),
        pixel_size: Some(size),
        outline: profile.outline.clone(),
        despill_all: profile.despill == "all",
        base_palette: fam.map(|(c, _)| pipeline::colours(&c)).transpose()?,
        ..Params::default()
    };
    let res = pipeline::pixelize(&imgs, &p)?;
    Ok(Some(res.palette.iter().map(hex).collect()))
}

/// The palette for this clip: a fixed list, or how many colours to fit (then the caller locks the result).
pub(crate) fn resolve(job: &Job, profile: &Profile) -> Result<Value, String> {
    if let Some(have) = current(job, profile)? {
        return Ok(json!(have));
    }
    if let Some(built) = from_stills(job, profile)? {
        let n = stills(job)?.len();
        let mut source = format!("anchor + facings ({n} stills)");
        if let Some((base, name)) = family_base(job, profile)? {
            source += &format!(", family: {} colours from {name} + {} new", base.len(), built.len() as i64 - base.len() as i64);
        }
        return Ok(json!(save_palette(job, &built, &source)?));
    }
    Ok(json!(profile.palette_size()))
}

// ---- inputs and freshness (core/processing.py, export/receipt.py) ----

/// The selected sets in report order, whether the clip loops, and every source frame the sets use.
pub(crate) fn selection(dir: &Path) -> Result<(Map<String, Value>, bool, BTreeMap<usize, PathBuf>), String> {
    let report = read_json(&dir.join("selection_report.json"))?;
    let mut sets = Map::new();
    for (n, rows) in report["sets"].as_object().ok_or("the selection report has no sets")? {
        let sources: Vec<Value> = rows.as_array().ok_or("a set is not a list")?.iter().map(|r| r["source"].clone()).collect();
        sets.insert(n.clone(), Value::Array(sources));
    }
    let mut frames: Vec<PathBuf> = std::fs::read_dir(dir.join("extracted")).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
    frames.retain(|p| p.extension().is_some_and(|e| e == "png"));
    frames.sort();
    let mut paths = BTreeMap::new();
    for i in sets.values().flat_map(|l| l.as_array().into_iter().flatten()).filter_map(Value::as_u64) {
        let i = i as usize;
        paths.insert(i, frames.get(i).cloned().ok_or_else(|| format!("frame {i} is not among the extracted frames"))?);
    }
    Ok((sets, report["loop"].as_bool().unwrap_or(false), paths))
}

/// The saved clip the frames came from, when its record is one Python reads.
pub(crate) fn extracted_source(dir: &Path) -> Option<PathBuf> {
    let report = read_json(&dir.join("extracted/extraction_report.json")).ok()?;
    let source = &report["clip_source"];
    let name = source["name"].as_str()?;
    let named = name.strip_prefix("raw.").is_some_and(|ext| !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()));
    let digest = source["sha256"].as_str().is_some_and(|d| d.len() == 64 && d.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    (named && (source["incomplete"] == true || digest)).then(|| dir.join(name))
}

pub(crate) fn effective_palette(palette: &Value) -> Value {
    match palette {
        Value::Array(l) => Value::Array(l.iter().map(|c| json!(c.as_str().unwrap_or_default().to_lowercase())).collect()),
        other => other.clone(),
    }
}

/// `receipt.snapshot` of the clip's inputs: the settings and each input file's sha256 by its path in the job.
/// `palette` is None for the painted styles, which keep no palette.
pub(crate) fn snapshot(job: &Job, dir: &Path, sets: &Map<String, Value>, looped: bool, paths: &BTreeMap<usize, PathBuf>, style: &str, palette: Option<&Value>) -> Value {
    let mut settings = json!({"selection": sets, "loop": looped, "style": style});
    if let Some(palette) = palette {
        settings["palette"] = effective_palette(palette);
    }
    let mut files = Map::new();
    for p in paths.values().cloned().chain(extracted_source(dir)) {
        if let Some(digest) = hex_sha256(&p) {
            let rel = p.strip_prefix(&job.root).unwrap_or(&p).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            files.insert(rel, json!(digest));
        }
    }
    json!({"settings": settings, "files": files})
}

/// Python's `processing.status(...)` for a clip just pixelized, then `require_current`: refuse when an input
/// or setting changed while it ran.
fn require_current(job: &Job, profile: &Profile, dir: &Path, out: &Path, clip: &str, override_: &Value) -> Result<(), Failed> {
    let stale = || Failed::for_good(format!("Processed frames for {clip} need updating. Re-process frames from the saved clip before exporting."));
    let check = || -> Result<bool, String> {
        let report = read_json(&out.join("pixel_report.json"))?;
        let record = &report["processing"];
        if record["version"] != 1 {
            return Ok(true); // untracked: Python lets it through
        }
        if record["incomplete"].as_bool().unwrap_or(false) {
            return Ok(false);
        }
        if require_extracted(dir).is_err() {
            return Ok(false);
        }
        let style = style(job);
        // The painted styles keep no palette, so Python never reads it for them.
        let palette = match style_post(&style).ok_or_else(|| format!("unknown style '{style}'"))? {
            "pixel" if !override_.is_null() && override_ != &json!(0) && override_ != &json!(false) => Some(override_.clone()),
            "pixel" => Some(current(job, profile)?.map(|c| json!(c)).unwrap_or(json!(profile.palette_size()))),
            _ => None,
        };
        let (sets, looped, paths) = selection(dir)?;
        let now = snapshot(job, dir, &sets, looped, &paths, &style, palette.as_ref());
        let before = &record["inputs"];
        Ok(before["files"] == now["files"] && before["settings"] == now["settings"])
    };
    match check() {
        Ok(true) => Ok(()),
        _ => Err(stale()),
    }
}

/// The approved facing has no green of its own, so wide dark-green gaps in its clips may be keyed.
fn green_gaps(job: &Job, facing: &str) -> Result<bool, String> {
    let path = job.root.join("02_facings").join(format!("{facing}.png"));
    if !path.exists() {
        return Ok(false);
    }
    let img = read_png(&path)?;
    let keyed = if img.px.chunks_exact(4).any(|c| c[3] == 0) {
        img
    } else {
        let rgb: Vec<u8> = img.px.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
        Rgba { w: img.w, h: img.h, px: chroma::key(&rgb, img.w, img.h, false) }
    };
    Ok(!chroma::has_green(&keyed.px))
}

/// The sprite height to pixelize at: the camera's character scale when set for this asset or project and
/// it fits the cell, else the profile's sprite height.
fn character_height(job: &Job, profile: &Profile) -> Result<usize, String> {
    let (cam, source) = crate::camera::effective(job, profile)?;
    let scale = cam.get("character_scale").and_then(Value::as_f64).unwrap_or(0.0) as i64;
    Ok(if source != "implied" && 4 <= scale && scale <= profile.cell_size as i64 - 2 { scale as usize } else { profile.sprite_height_px as usize })
}

// ---- writing the sets (stages._write_pixel_sets) ----

/// Does the action fit the cell with the feet centred? (`stages._fit_warnings`)
fn fit_warnings(pl: &Placement, cell: i64, profile_cell: i64) -> Vec<String> {
    let Some((pivot_x, _)) = pl.pivot else { return vec![] };
    let (w, h) = (pl.crop.2, pl.crop.3);
    let feet = pivot_x - pl.paste.0 as f64;
    let need = (2.0 * feet.max(w as f64 - feet) + 2.0).max((h + 2) as f64);
    let mult = (cell / profile_cell).max(1);
    let ceil = (need / mult as f64).ceil() as i64;
    let fit = ((ceil + 7).div_euclid(8) * 8).max(profile_cell + 8);
    let mut out = vec![];
    let off = pivot_x - cell as f64 / 2.0;
    if off != 0.0 {
        out.push(format!("pivot: the action is too wide for the {cell}px cell, so the feet sit {:.0}px {} of centre in this clip (a {fit}px profile cell would fit it: Sizes…)",
                         off.abs(), if off < 0.0 { "left" } else { "right" }));
    }
    if pl.paste.0 < 0 || pl.paste.0 + w > cell {
        let cut = (-pl.paste.0).max(0) + (pl.paste.0 + w - cell).max(0);
        out.push(format!("cut off: {cut}px of the sides don't fit in the {cell}px cell (the sprite is {w}px wide; a {fit}px profile cell would fit it: Sizes…)"));
    }
    if pl.paste.1 < 0 {
        out.push(format!("cut off: the top {}px of the action don't fit in the {cell}px cell (a {fit}px profile cell would fit it: Sizes…)", -pl.paste.1));
    }
    out
}

/// Each cell's palette index, -1 where clear (`stages._rgba_to_index`: a colour listed twice gets its last place).
fn to_indices(cell: &Rgba, palette: &[[u8; 3]]) -> Vec<i64> {
    let mut lut = std::collections::HashMap::new();
    for (i, c) in palette.iter().enumerate() {
        lut.insert(*c, i as i64);
    }
    cell.px.chunks_exact(4).map(|c| if c[3] > 0 { lut[&[c[0], c[1], c[2]]] } else { -1 }).collect()
}

fn make_dir(path: &Path) -> Result<(), Failed> {
    std::fs::create_dir_all(path).map_err(|e| this_time(format!("cannot make {}: {e}", path.display())))
}

/// The frame files a set has now (`000.png`...), by name, so a frame whose pixels come out the same keeps its
/// file to the byte: timeline replacements pin the sha256 of the frame they replace, and this app's PNG bytes
/// differ from Pillow's.
fn same_pixels_store(frames: &Path) -> HashMap<String, Vec<u8>> {
    crate::timeline::colour_frames(frames).into_iter()
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), std::fs::read(&p).ok()?)))
        .collect()
}

/// An 8-bit RGBA PNG's pixels; None for any other kind (Pillow reads those as another mode, never equal).
fn decoded_rgba8(bytes: &[u8]) -> Option<Rgba> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    (info.color_type == png::ColorType::Rgba && info.bit_depth == png::BitDepth::Eight).then(|| {
        buf.truncate(info.buffer_size());
        Rgba { w: info.width as usize, h: info.height as usize, px: buf }
    })
}

/// Write `value` as JSON unless the file there already holds the same: Python writes these with Windows line
/// endings and this app without, and export receipts hash placements.json by its bytes, so rewriting the same
/// placements in the other app's bytes would make the export look out of date.
fn json_kept(path: &Path, value: &Value, indent: Option<usize>) -> Result<(), Failed> {
    let same = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .is_some_and(|old| &old == value);
    if same {
        return Ok(());
    }
    std::fs::write(path, dumps(value, indent)).map_err(|e| this_time(format!("cannot write {}: {e}", path.display())))
}

/// `stages._write_pixel_sets`: the 04_pixel layout every later stage reads. `palette` None: a full-colour style
/// (no indices.npy, the preview not upscaled).
pub(crate) fn write_sets(out: &Path, cell: usize, profile_cell: usize, sets: Vec<(String, Vec<Rgba>, Vec<Value>)>, palette: Option<&[[u8; 3]]>, mut info: Map<String, Value>) -> Result<Map<String, Value>, Failed> {
    info.insert("palette".into(), json!(palette.unwrap_or_default().iter().map(hex).collect::<Vec<_>>()));
    info.insert("cell".into(), json!(cell));
    info.insert("sets".into(), json!({}));
    let mut warnings: Vec<String> = info.get("warnings").and_then(strings).unwrap_or_default();
    info.insert("warnings".into(), json!(warnings));
    let report = out.join("pixel_report.json");
    make_dir(out)?;
    let mut first = info.clone();
    first["processing"]["incomplete"] = json!(true);
    write::replace(&report, &dumps(&Value::Object(first), None)).map_err(this_time)?;
    for (n, art, sources) in sets {
        let (cells, places) = layout::preserve_canvas(&art, (cell, cell));
        for w in fit_warnings(&places[0], cell as i64, profile_cell as i64) {
            let w = w.replace(" in this clip", "").replacen(" (a ", &format!(" in the {n}f frames (a "), 1);
            let head = |s: &str| s.split('(').next().unwrap_or_default().to_string();
            if !warnings.iter().any(|x| head(x) == head(&w)) {
                warnings.push(w);
            }
        }
        let sd = out.join(format!("{n}f"));
        let frames = sd.join("frames");
        let before = same_pixels_store(&frames);
        if frames.exists() {
            std::fs::remove_dir_all(&frames).map_err(|e| this_time(format!("cannot clear {}: {e}", frames.display())))?;
        }
        make_dir(&frames)?;
        for (k, c) in cells.iter().enumerate() {
            let name = format!("{k:03}.png");
            match before.get(&name).filter(|old| decoded_rgba8(old).as_ref() == Some(c)) {
                Some(old) => std::fs::write(frames.join(&name), old).map_err(|e| this_time(format!("cannot write {name}: {e}")))?,
                None => write_png(&frames.join(&name), c).map_err(this_time)?,
            }
        }
        let npy = sd.join("indices.npy");
        match palette {
            Some(palette) => {
                let idx: Vec<i64> = cells.iter().flat_map(|c| to_indices(c, palette)).collect();
                std::fs::write(&npy, layout::npy_i64(&[cells.len(), cell, cell], &idx)).map_err(this_time)?;
            }
            None if npy.exists() => std::fs::remove_file(&npy).map_err(|e| this_time(format!("cannot remove {}: {e}", npy.display())))?,
            None => {}
        }
        json_kept(&sd.join("placements.json"), &json!(places.iter().map(Placement::as_json).collect::<Vec<_>>()), Some(2))?;
        json_kept(&sd.join("footpoints.json"), &json!(cells.iter().map(layout::foot_point).collect::<Vec<_>>()), None)?;
        let (k, pw) = (if palette.is_some() { 4 } else { 1 }, cell * cells.len());
        let mut prev = Rgba { w: pw * k, h: cell * k, px: vec![0; pw * k * cell * k * 4] };
        for y in 0..cell * k {
            for x in 0..pw * k {
                let (c, sx, sy) = ((x / k) / cell, (x / k) % cell, y / k);
                let s = (sy * cell + sx) * 4;
                let d = (y * pw * k + x) * 4;
                prev.px[d..d + 4].copy_from_slice(&cells[c].px[s..s + 4]);
            }
        }
        write_png(&sd.join("preview_4x.png"), &prev).map_err(this_time)?;
        info["sets"][&n] = json!({"frames": cells.len(), "sources": sources});
    }
    info.insert("warnings".into(), json!(warnings));
    write::replace(&report, &dumps(&Value::Object(info.clone()), Some(2))).map_err(this_time)?;
    Ok(info)
}

/// The `pixelize` stage. `palette` in the arguments (pixel style): fit this many colours for this clip instead
/// of the job's palette.
pub fn pixelize(job: &Job, profile: &Profile, args: &Map<String, Value>) -> Result<Value, Failed> {
    let (facing, action) = facing_action(job, args)?;
    let clip = format!("{facing}/{action}");
    let dir = job.root.join("03_actions").join(&facing).join(&action);
    require_extracted(&dir)?;
    let (sets, looped, paths) = selection(&dir).map_err(Failed::for_good)?;
    let style = style(job);
    let post = style_post(&style).ok_or_else(|| Failed::for_good(format!("unknown style '{style}'; known: pixel, painted, anime, comic")))?;
    let override_ = args.get("palette").cloned().unwrap_or(Value::Null);
    if post == "smooth" {
        return painted(job, profile, &facing, &clip, &dir, (sets, looped, paths), &style, override_);
    }
    let overridden = override_.as_u64().is_some_and(|n| n != 0);
    let pal = if overridden { override_.clone() } else { resolve(job, profile).map_err(Failed::for_good)? };
    let mut tracked = json!({"version": 1, "palette_override": override_, "profile_palette": profile.locked_palette().is_some(),
                             "inputs": snapshot(job, &dir, &sets, looped, &paths, "pixel", Some(&pal))});
    let frames: Vec<Rgba> = paths.values().map(|p| read_png(p)).collect::<Result<_, _>>().map_err(Failed::for_good)?;
    let pos: BTreeMap<usize, usize> = paths.keys().enumerate().map(|(n, s)| (*s, n)).collect();
    let gaps = green_gaps(job, &facing).map_err(Failed::for_good)?;
    let params = Params {
        palette: match &pal {
            Value::Array(_) => Palette::Fixed(pipeline::colours(&strings(&pal).unwrap_or_default()).map_err(Failed::for_good)?),
            n => Palette::Size(n.as_u64().unwrap_or(16) as usize),
        },
        pixel_size: profile.pixel_size.filter(|s| *s != 0).map(|s| s as usize),
        target_height: Some(character_height(job, profile).map_err(Failed::for_good)?),
        looped,
        outline: profile.outline.clone(),
        despill_all: profile.despill == "all",
        green_gaps: gaps,
        base_palette: None,
        locked_grid: None,
    };
    let res = pipeline::pixelize(&frames, &params).map_err(Failed::for_good)?;
    if !overridden && !pal.is_array() {
        if !palette_path(job).exists() {
            save_palette(job, &res.palette.iter().map(hex).collect::<Vec<_>>(), &format!("first pixelized clip ({clip})")).map_err(this_time)?;
        }
        tracked["inputs"]["settings"]["palette"] = json!(res.palette.iter().map(hex).collect::<Vec<_>>());
    }
    let grid = json!({"size": res.grid.size, "ox": res.grid.ox, "oy": res.grid.oy, "source": res.grid.source,
                      "score": np::py_round(res.grid.score, 3), "resample": res.resample});
    let art: Vec<(String, Vec<Rgba>, Vec<Value>)> = sets.iter().map(|(n, sources)| {
        let sources = sources.as_array().cloned().unwrap_or_default();
        let frames = sources.iter().filter_map(Value::as_u64).map(|s| res.rgba(pos[&(s as usize)])).collect();
        (n.clone(), frames, sources)
    }).collect();
    let out = job.root.join("04_pixel").join(&facing).join(&action);
    let info = Map::from_iter([("grid".to_string(), grid.clone()), ("processing".to_string(), tracked), ("green_gaps".to_string(), json!(gaps))]);
    let info = write_sets(&out, profile.cell_size as usize, profile.cell_size as usize, art, Some(&res.palette), info)?;
    require_current(job, profile, &dir, &out, &clip, &override_)?;
    let entry = Map::from_iter([("grid".to_string(), grid), ("palette_size".to_string(), json!(res.palette.len()))]);
    write::set_stage(&job.root, &format!("pixelize:{clip}"), "done", entry).map_err(this_time)?;
    Ok(Value::Object(info))
}

/// The painted styles' branch of `stages.pixel`: no grid, no palette; the clip keyed and scaled so its median
/// sprite is the character height times the style's scale, laid out in a cell that much larger.
#[allow(clippy::too_many_arguments)]
fn painted(job: &Job, profile: &Profile, facing: &str, clip: &str, dir: &Path, picked: (Map<String, Value>, bool, BTreeMap<usize, PathBuf>), style: &str, override_: Value) -> Result<Value, Failed> {
    let (sets, looped, paths) = picked;
    let tracked = json!({"version": 1, "palette_override": override_, "profile_palette": profile.locked_palette().is_some(),
                         "inputs": snapshot(job, dir, &sets, looped, &paths, style, None)});
    let frames: Vec<Rgba> = paths.values().map(|p| read_png(p)).collect::<Result<_, _>>().map_err(Failed::for_good)?;
    let pos: BTreeMap<usize, usize> = paths.keys().enumerate().map(|(n, s)| (*s, n)).collect();
    let gaps = green_gaps(job, facing).map_err(Failed::for_good)?;
    let tall = character_height(job, profile).map_err(Failed::for_good)? * SMOOTH_SCALE;
    let (art, k) = smooth::process(&frames, tall, profile.despill == "all", gaps).map_err(Failed::for_good)?;
    let scale = np::py_round(k, 4);
    let picked: Vec<(String, Vec<Rgba>, Vec<Value>)> = sets.iter().map(|(n, sources)| {
        let sources = sources.as_array().cloned().unwrap_or_default();
        let frames = sources.iter().filter_map(Value::as_u64).map(|s| art[pos[&(s as usize)]].clone()).collect();
        (n.clone(), frames, sources)
    }).collect();
    let out = job.root.join("04_pixel").join(facing).join(clip.split_once('/').map_or(clip, |(_, a)| a));
    let info = Map::from_iter([("style".to_string(), json!(style)), ("scale".to_string(), json!(scale)),
                               ("processing".to_string(), tracked), ("green_gaps".to_string(), json!(gaps))]);
    let cell = profile.cell_size as usize;
    let info = write_sets(&out, cell * SMOOTH_SCALE, cell, picked, None, info)?;
    require_current(job, profile, dir, &out, clip, &override_)?;
    let entry = Map::from_iter([("style".to_string(), json!(style)), ("scale".to_string(), json!(scale))]);
    write::set_stage(&job.root, &format!("pixelize:{clip}"), "done", entry).map_err(this_time)?;
    Ok(Value::Object(info))
}

#[cfg(test)]
mod tests {
    /// Python's `f"{x:.0f}"` rounds a half to even; so must the warning text.
    #[test]
    fn half_pixels_round_as_python_rounds_them() {
        assert_eq!([0.5, 1.5, 2.5, 3.5].map(|x: f64| format!("{x:.0}")), ["0", "2", "2", "4"]);
    }
}
