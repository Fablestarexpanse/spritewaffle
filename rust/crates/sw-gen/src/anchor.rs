//! The plain anchor stage: a description becomes the anchor picture (port of `generate.anchor`'s
//! text-to-image path and `generate._run`). The anchor is left waiting for a person: nothing here
//! approves. Anchors from an imported image, a style reference, the project's reference library,
//! the AI prompt writer, a turnaround sheet (animal, base body) or a variant are not ported; `mine`
//! says no to those, and they stay queued for the Python worker.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::chroma;

use crate::profile::Profile;
use crate::{camera, prompt};

pub const ANCHOR: &str = "01_anchor/anchor.png";
pub const SLOT: &str = "anchor_still";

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

fn empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        Some(Value::Array(a)) => a.is_empty(),
        Some(_) => false,
    }
}

fn text<'a>(v: Option<&'a Value>) -> Option<&'a str> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The asset type an anchor task is for: the task's, else the job's, else a character.
pub fn asset_type<'a>(job: &'a Job, args: &'a Map<String, Value>) -> &'a str {
    text(args.get("asset_type")).or(text(job.inputs().get("asset_type"))).unwrap_or("character")
}

/// Whether this anchor task is one the Rust stage does: a description and nothing else.
pub fn mine(job: &Job, args: &Map<String, Value>) -> bool {
    text(args.get("describe")).is_some()
        && ["image", "style_ref", "project_reference_id", "project_reference_ids"].iter().all(|k| empty(args.get(*k)))
        && !["animal", "base_body"].contains(&asset_type(job, args))
        && job.inputs().get("prompt_writer").and_then(Value::as_str) != Some("ai")
}

fn seed() -> u64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default() as u64;
    (nanos ^ nanos >> 29 ^ u64::from(std::process::id()) << 16) % (1 << 31)
}

/// A PNG as 8-bit RGB (alpha dropped, as Pillow's `convert("RGB")`).
fn read_rgb(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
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

fn write_rgb(path: &Path, w: usize, h: usize, rgb: &[u8]) -> Result<(), String> {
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

/// Make the job's anchor from `args.describe`. `profile` is the task's game profile; `profiles_dir`
/// is where the job's own profile is looked up for the camera sentence. Gives the anchor's path.
/// The anchor it replaces is kept as a take; the stage ends in "review".
pub fn anchor(job: &Job, profile: &Profile, profiles_dir: &Path, render: &mut dyn Render, args: &Map<String, Value>) -> Result<PathBuf, Failed> {
    let inputs = job.inputs();
    let style = text(inputs.get("style")).unwrap_or("pixel");
    prompt::style(style).map_err(Failed::for_good)?;
    let kind = asset_type(job, args).to_string();
    prompt::asset(&kind).map_err(Failed::for_good)?;
    let description = text(args.get("describe")).ok_or_else(|| Failed::for_good("anchor needs --describe or --image"))?;
    let built = if kind == "item" { prompt::item_anchor(description, profile, style) } else { prompt::anchor(description, profile, style, &kind) }.map_err(Failed::for_good)?;

    // a prompt a person edited for this picture replaces the built one
    let custom = text(inputs.get("prompt_overrides").and_then(|o| o.get(ANCHOR)));
    let mut words = custom.map(str::to_string).unwrap_or(built);
    let own = camera::job_profile(job, profiles_dir);
    let extra = camera::prompt_sentence(job, &own).map_err(Failed::for_good)?;
    if !extra.is_empty() && !words.contains(&extra) {
        words = format!("{} {extra}", words.trim_end());
    }
    let snapshot = camera::snapshot(job, &own).map_err(Failed::for_good)?;
    let seed = args.get("seed").and_then(Value::as_u64).unwrap_or_else(seed);
    let values = Map::from_iter([("prompt".to_string(), json!(words)), ("seed".to_string(), json!(seed))]);

    let dest = job.root.join(ANCHOR);
    let folder = dest.parent().expect("the anchor has a folder");
    let tmp = folder.join(".anchor_tmp");
    let made = render.run_template(SLOT, &values, &tmp).map_err(Failed::this_time);
    let picture = made.and_then(|prov| {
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
    std::fs::create_dir_all(folder).map_err(|e| Failed::for_good(format!("cannot make 01_anchor: {e}")))?;
    write::stash(&job.root, ANCHOR).map_err(Failed::for_good)?; // a re-roll keeps the take it replaces
    write_rgb(&dest, w, h, &flat).map_err(Failed::for_good)?;
    let _ = std::fs::remove_dir_all(&tmp);

    let mut info = Map::from_iter([
        ("slot".to_string(), json!(SLOT)),
        ("prompt_id".to_string(), prov["prompt_id"].clone()),
        ("values".to_string(), Value::Object(values)),
        ("files".to_string(), json!([ANCHOR])),
    ]);
    if custom.is_some() {
        info.insert("prompt_edited".to_string(), json!(true));
    }
    info.insert("camera".to_string(), snapshot);
    write::log_provenance(&job.root, ANCHOR, info).map_err(Failed::for_good)?;
    write::mutate(&job.root, |meta| {
        if let Some(inputs) = meta.get_mut("inputs").and_then(Value::as_object_mut) {
            inputs.insert("description".to_string(), json!(description));
            inputs.insert("asset_type".to_string(), json!(kind));
            // a new anchor invalidates references and AI text written for the old one
            for gone in ["project_reference_ids", "project_reference_id", "visual_description", "action_specs"] {
                inputs.remove(gone);
            }
        }
    }).map_err(Failed::for_good)?;
    write::set_stage(&job.root, "anchor", "review", Map::new()).map_err(Failed::for_good)?;
    Ok(dest)
}
