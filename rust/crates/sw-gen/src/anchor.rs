//! The plain anchor stage: a description becomes the anchor picture (port of `generate.anchor`'s
//! text-to-image path). The anchor is left waiting for a person: nothing here approves. Anchors
//! from an imported image, a style reference, the project's reference library, the AI prompt
//! writer, a turnaround sheet (animal, base body) or a variant are not ported; `mine` says no to
//! those, and they stay queued for the Python worker.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::worker::Failed;
use sw_job::{write, Job};

use crate::profile::Profile;
use crate::prompt;
pub use crate::still::{Comfy, Render};
use crate::still::{self, text};

pub const ANCHOR: &str = "01_anchor/anchor.png";
pub const SLOT: &str = "anchor_still";

fn empty(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty(),
        Some(Value::Array(a)) => a.is_empty(),
        Some(_) => false,
    }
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

/// Make the job's anchor from `args.describe`. `profile` is the task's game profile; `profiles_dir`
/// is where the job's own profile is looked up for the camera sentence. Gives the anchor's path.
/// The anchor it replaces is kept as a take; the stage ends in "review".
pub fn anchor(job: &Job, profile: &Profile, profiles_dir: &Path, render: &mut dyn Render, args: &Map<String, Value>) -> Result<PathBuf, Failed> {
    let style = text(job.inputs().get("style")).unwrap_or("pixel");
    prompt::style(style).map_err(Failed::for_good)?;
    let kind = asset_type(job, args).to_string();
    prompt::asset(&kind).map_err(Failed::for_good)?;
    let description = text(args.get("describe")).ok_or_else(|| Failed::for_good("anchor needs --describe or --image"))?;
    let words = if kind == "item" { prompt::item_anchor(description, profile, style) } else { prompt::anchor(description, profile, style, &kind) }.map_err(Failed::for_good)?;
    let seed = args.get("seed").and_then(Value::as_u64).unwrap_or_else(still::seed);
    let values = Map::from_iter([("prompt".to_string(), json!(words)), ("seed".to_string(), json!(seed))]);
    still::run(job, profiles_dir, render, SLOT, values, ANCHOR)?;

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
    Ok(job.root.join(ANCHOR))
}
