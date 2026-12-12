//! One generated still, whatever stage asks for it (port of `generate._run`): a prompt a person
//! edited for this file replaces the built one, the camera sentence is added, the picture is drawn,
//! put on exact #00FF00 and saved; the file it replaces is kept as a take; provenance records it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::chroma;

use crate::camera;

/// What draws the picture: ComfyUI, or a stand-in in tests.
pub trait Render {
    /// Run the template `slot` with `values` and download its pictures into `out`.
    /// Gives `{slot, prompt_id, values, files}` as the Python client does.
    fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path) -> Result<Value, String>;
}

/// A running ComfyUI and the folder its templates are in.
pub struct Comfy {
    pub client: sw_comfy::Client,
    pub templates: PathBuf,
    pub timeout: Duration,
}

impl Render for Comfy {
    fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path) -> Result<Value, String> {
        self.client.run_template(slot, values, out, &self.templates, self.timeout)
    }
}

pub(crate) fn text(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// A seed for a picture nobody gave one for, below 2^31 as Python's.
pub(crate) fn seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default() as u64;
    let n = COUNT.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (nanos ^ nanos >> 29 ^ u64::from(std::process::id()) << 16 ^ n >> 20) % (1 << 31)
}

/// A PNG as 8-bit RGB (alpha dropped, as Pillow's `convert("RGB")`).
pub fn read_rgb(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
    let bad = |e: &dyn std::fmt::Display| format!("cannot read the picture {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
    let info = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
    buf.truncate(info.buffer_size());
    let rgb: Vec<u8> = match info.color_type {
        png::ColorType::Rgb => buf,
        png::ColorType::Rgba => buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|v| [*v; 3]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0]; 3]).collect(),
        png::ColorType::Indexed => return Err(bad(&"palette not expanded")),
    };
    Ok((info.width as usize, info.height as usize, rgb))
}

pub fn write_rgb(path: &Path, w: usize, h: usize, rgb: &[u8]) -> Result<(), String> {
    let bad = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| bad(&e))?;
    writer.write_image_data(rgb).map_err(|e| bad(&e))?;
    writer.finish().map_err(|e| bad(&e))?;
    std::fs::write(path, out).map_err(|e| bad(&e))
}

/// Draw one still into `rel` (inside the job, with `/`). `values` must hold `prompt`.
/// Nothing in the job changes unless the picture arrived and could be read.
pub fn run(job: &Job, profiles_dir: &Path, render: &mut dyn Render, slot: &str, mut values: Map<String, Value>, rel: &str) -> Result<(), Failed> {
    let custom = text(job.inputs().get("prompt_overrides").and_then(|o| o.get(rel))).filter(|_| values.get("prompt").is_some_and(Value::is_string));
    if let Some(words) = custom {
        values.insert("prompt".to_string(), json!(words));
    }
    let own = camera::job_profile(job, profiles_dir);
    let extra = camera::prompt_sentence(job, &own).map_err(Failed::for_good)?;
    if let Some(words) = values.get("prompt").and_then(Value::as_str).filter(|w| !extra.is_empty() && !w.contains(&extra)) {
        values.insert("prompt".to_string(), json!(format!("{} {extra}", words.trim_end())));
    }
    let snapshot = camera::snapshot(job, &own).map_err(Failed::for_good)?;

    let dest = rel.split('/').fold(job.root.clone(), |p, part| p.join(part));
    let folder = dest.parent().expect("a still has a folder");
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let tmp = folder.join(format!(".{stem}_tmp"));
    let picture = render.run_template(slot, &values, &tmp).map_err(Failed::this_time).and_then(|prov| {
        let first = prov["files"].get(0).and_then(Value::as_str).ok_or_else(|| Failed::this_time("ComfyUI gave no picture"))?;
        let (w, h, rgb) = read_rgb(Path::new(first)).map_err(Failed::this_time)?;
        Ok((prov, w, h, chroma::flatten_background(&rgb, w, h)))
    });
    let (prov, w, h, flat) = match picture {
        Ok(got) => got,
        Err(failed) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(failed);
        }
    };
    std::fs::create_dir_all(folder).map_err(|e| Failed::for_good(format!("cannot make {}: {e}", folder.display())))?;
    write::stash(&job.root, rel).map_err(Failed::for_good)?; // a re-roll keeps the take it replaces
    write_rgb(&dest, w, h, &flat).map_err(Failed::for_good)?;
    let _ = std::fs::remove_dir_all(&tmp);

    let mut info = Map::from_iter([
        ("slot".to_string(), json!(slot)),
        ("prompt_id".to_string(), prov["prompt_id"].clone()),
        ("values".to_string(), Value::Object(values)),
        ("files".to_string(), json!([rel])),
    ]);
    if custom.is_some() {
        info.insert("prompt_edited".to_string(), json!(true));
    }
    info.insert("camera".to_string(), snapshot);
    write::log_provenance(&job.root, rel, info).map_err(Failed::for_good)
}

/// A path inside the job as Python's `str(path.relative_to(job.root))` writes it: with this system's separator.
pub fn py_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>()
        .join(std::path::MAIN_SEPARATOR_STR)
}

/// Python's `generate._run_video`: run a video template, keep its clip as `clip` (the one it replaces is kept as a take
/// when it is one, as a raw clip is) and log where it came from. Gives the clip's path inside the job, as logged.
pub fn run_video(job: &Job, render: &mut dyn Render, slot: &str, values: Map<String, Value>, clip: &Path) -> Result<String, Failed> {
    let folder = clip.parent().expect("a clip has a folder");
    let stem = clip.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let tmp = folder.join(format!(".{stem}_tmp"));
    let made = render.run_template(slot, &values, &tmp).map_err(Failed::this_time).and_then(|prov| {
        let files: Vec<String> = prov["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(str::to_string)).collect();
        let video = files.iter().find(|f| Path::new(f).extension().and_then(|e| e.to_str()).is_some_and(|e| ["mp4", "webm", "mov"].contains(&e.to_lowercase().as_str())));
        match video {
            Some(v) => Ok((prov.clone(), std::path::PathBuf::from(v))),
            None => Err(Failed::this_time(format!("{slot} produced no video: [{}]", files.iter().map(|f| crate::timeline::py_repr(f)).collect::<Vec<_>>().join(", ")))),
        }
    });
    let (prov, video) = match made {
        Ok(got) => got,
        Err(failed) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(failed);
        }
    };
    let slashed = clip.strip_prefix(&job.root).unwrap_or(clip).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    write::stash(&job.root, &slashed).map_err(Failed::for_good)?;
    let _ = std::fs::remove_file(clip);
    std::fs::rename(&video, clip).or_else(|_| std::fs::copy(&video, clip).map(|_| ())).map_err(|e| Failed::for_good(format!("cannot keep the clip {}: {e}", clip.display())))?;
    let _ = std::fs::remove_dir_all(&tmp);
    let clip_rel = py_rel(&job.root, clip);
    let mut info = prov.as_object().cloned().unwrap_or_default();
    info.insert("files".into(), json!([clip_rel]));
    write::log_provenance(&job.root, &clip_rel, info).map_err(Failed::for_good)?;
    Ok(clip_rel)
}
