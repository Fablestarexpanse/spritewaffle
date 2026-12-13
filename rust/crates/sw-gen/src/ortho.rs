//! The orthographic views a sprite stack is built from (port of `stack.stage.ortho`, the queue's `ortho` task): the
//! front is the approved anchor on exact #00FF00; back, right and top are image edits of it, each through the still
//! runner (the person's own prompt for that file, the camera sentence, provenance). The stage is left in review.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_frames::cv::Img;
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::chroma;

use crate::prompt::{self, ORTHO_VIEWS};
use crate::still::{self, Render};
use crate::timeline::{py_repr, truthy};

pub const SLOT: &str = "facing_multiref";

/// `str` of a path inside the job as Python writes it on Windows.
fn py_path(root: &Path, rel: &str) -> String {
    format!("{}\\{}", root.display().to_string().replace('/', "\\"), rel.replace('/', "\\"))
}

/// Python's `v not in only` for a JSON `only`: a list or a dict by item, a string by substring.
fn skipped(only: &Value, view: &str) -> Result<bool, Failed> {
    Ok(match only {
        Value::Array(a) => !a.iter().any(|v| v == view),
        Value::Object(o) => !o.contains_key(view),
        Value::String(s) => !s.contains(view),
        Value::Number(n) => return Err(Failed::this_time(format!("argument of type '{}' is not iterable", if n.is_f64() { "float" } else { "int" }))),
        _ => return Err(Failed::this_time("argument of type 'bool' is not iterable")),
    })
}

/// The queue's `ortho` task: `seed` (one for every view; none, a new one each) and `only` (the views to draw; none,
/// all three). Gives the path of each of front, back, right and top, drawn or not.
pub fn ortho(job: &Job, profiles_dir: &Path, render: &mut dyn Render, args: &Map<String, Value>) -> Result<Value, Failed> {
    // Python's `require_approved` (a RuntimeError there, so the queue tries again)
    let status = job.status("anchor");
    if status != Some("approved") {
        return Err(Failed::this_time(format!("stage 'anchor' is {}; approve it first", status.filter(|s| !s.is_empty()).unwrap_or("not run yet"))));
    }
    // Python's `styles.use`
    prompt::style(still::text(job.inputs().get("style")).unwrap_or("pixel")).map_err(Failed::for_good)?;
    let out = job.root.join("02_ortho");
    std::fs::create_dir_all(&out).map_err(|e| Failed::for_good(format!("cannot make {}: {e}", out.display())))?;
    let anchor = job.root.join("01_anchor").join("anchor.png");
    if !anchor.is_file() {
        let shown = py_path(&job.root, "01_anchor/anchor.png");
        return Err(Failed::for_good(format!("[Errno 2] No such file or directory: {}", py_repr(&shown))));
    }
    let img = Img::read(&anchor).map_err(Failed::this_time)?;
    let rgb = img.rgb();
    Img::new(img.w, img.h, 3, chroma::flatten_background(&rgb, img.w, img.h)).write(&out.join("front.png")).map_err(Failed::for_good)?;
    let only = args.get("only").filter(|o| truthy(o));
    for (view, _) in ORTHO_VIEWS {
        if let Some(o) = only {
            if skipped(o, view)? {
                continue;
            }
        }
        let seed = args.get("seed").and_then(Value::as_u64).unwrap_or_else(still::seed);
        let values = Map::from_iter([
            ("prompt".to_string(), json!(prompt::ortho(view))),
            ("ref_images".to_string(), json!([anchor.display().to_string()])),
            ("seed".to_string(), json!(seed)),
        ]);
        still::run(job, profiles_dir, render, SLOT, values, &format!("02_ortho/{view}.png"))?;
    }
    write::set_stage(&job.root, "ortho", "review", Map::new()).map_err(Failed::for_good)?;
    Ok(Value::Object(["front", "back", "right", "top"].iter().map(|v| (v.to_string(), json!(py_path(&job.root, &format!("02_ortho/{v}.png"))))).collect()))
}
