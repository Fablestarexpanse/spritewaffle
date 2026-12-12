//! The timeline commands: what the Animations tab shows of one frame set, the edits a person makes to
//! it (order, copies, inserted and replaced pictures, durations, pose markers, playback, tags) and the
//! frame repairs (reprocess from the retained master, reposition) compared before they are applied.
//! The same edits and the same files as the Python app's timeline (`sw_gen::timeline_edit`).
//!
//! None of this is an agent tool: putting pictures into a job is the person's to do.

use std::path::PathBuf;

use base64::Engine;
use serde_json::{json, Map, Value};
use sw_gen::{frame_repair, timeline_edit};

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// The job folder and the set's folder, refusing names that are not plain.
pub(crate) fn place(character: &str, job_id: &str, facing: &str, action: &str, set: &str) -> Result<(PathBuf, PathBuf), String> {
    let root = crate::work::job_root(&crate::jobs_dir(), character, job_id)?;
    let dir = timeline_edit::directory(&root, facing, action, set)?;
    Ok((root, dir))
}

/// Queue an in-between after `frame` (Python's "fill" stage: one clip on ComfyUI, its middle frame inserted).
#[tauri::command(async)]
pub fn timeline_fill(character: String, job_id: String, facing: String, action: String, set: String, frame: String) -> Result<Value, String> {
    let (root, _) = place(&character, &job_id, &facing, &action, &set)?;
    let args = serde_json::Map::from_iter([("facing".to_string(), json!(facing)), ("action".into(), json!(action)), ("frame".into(), json!(frame)), ("frame_set".into(), json!(set))]);
    crate::work::submit(&crate::jobs_dir(), &root, "fill", args)
}

fn view(root: &std::path::Path, dir: &std::path::Path, action: &str) -> Result<Value, String> {
    let job = sw_job::Job::open(root)?;
    let fps = sw_gen::camera::job_profile(&job, &crate::profiles_dir()).fps(action);
    timeline_edit::describe(root, dir, fps)
}

/// The set's timeline: its frames as the edits leave them, durations, playback, tags, history.
#[tauri::command(async)]
pub fn timeline_view(character: String, job_id: String, facing: String, action: String, set: String) -> Result<Value, String> {
    let (root, dir) = place(&character, &job_id, &facing, &action, &set)?;
    view(&root, &dir, &action)
}

/// What a request body carries for each operation (as the Python app's `POST .../timeline`), and the
/// picture for `replace` and `insert`, base64.
fn value_of(operation: &str, body: &Value) -> Result<(Value, Option<Vec<u8>>), String> {
    let field = |k: &str| body.get(k).cloned().unwrap_or(Value::Null);
    Ok(match operation {
        "replace" | "insert" => {
            let too_big = || "Choose a PNG no larger than 32 MiB.".to_string();
            let encoded = body["png"].as_str().filter(|e| e.len() <= 4 * timeline_edit::MAX_IMAGE_BYTES.div_ceil(3)).ok_or_else(too_big)?;
            (Value::Null, Some(b64().decode(encoded).map_err(|_| "The artwork could not be read as a PNG.".to_string())?))
        }
        "activate" => (field("version"), None),
        "move" => (field("position"), None),
        "paint" | "reprocess" | "reposition" => (body.clone(), None),
        "playback" => (field("playback"), None),
        "save_tag" => (field("tag"), None),
        "pose" => (field("pose_markers"), None),
        _ => (field("duration_ms"), None),
    })
}

/// One timeline edit; the timeline afterwards, with what to select.
#[tauri::command(async)]
pub fn timeline_edit(character: String, job_id: String, facing: String, action: String, set: String, body: Value) -> Result<Value, String> {
    let (root, dir) = place(&character, &job_id, &facing, &action, &set)?;
    let operation = body["operation"].as_str().unwrap_or("").to_string();
    let (value, png) = value_of(&operation, &body)?;
    let target = if timeline_edit::TAG_OPERATIONS.contains(&operation.as_str()) { body["tag_id"].clone() } else { body["frame"].clone() };
    let selected = timeline_edit::update(&root, &dir, &target, &operation, &value, png.as_deref(), &crate::profiles_dir())?;
    let mut out = view(&root, &dir, &action)?;
    out.as_object_mut().expect("a view is an object").extend(timeline_edit::selected_result(&operation, &selected));
    Ok(out)
}

/// A repair to compare before applying it: `kind` reprocess (`args.despill`: profile, all or edge) or
/// reposition (`args.dx`, `dy`, `reference`, `axes`). The candidate's numbers, the current and candidate
/// pictures and a mask of what changes (PNG, base64), and the fingerprint to apply it with.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn timeline_compare(character: String, job_id: String, facing: String, action: String, set: String, frame: String, kind: String, args: Value) -> Result<Value, String> {
    let (root, dir) = place(&character, &job_id, &facing, &action, &set)?;
    let get = |k: &str, or: Value| args.get(k).cloned().unwrap_or(or);
    let draft = match kind.as_str() {
        "reprocess" => frame_repair::prepare(&root, &dir, &frame, &get("despill", json!("profile")), &crate::profiles_dir())?,
        "reposition" => frame_repair::prepare_reposition(&root, &dir, &frame, &get("dx", json!(0)), &get("dy", json!(0)), &get("reference", Value::Null), &get("axes", json!("vertical")))?,
        other => return Err(format!("unknown repair {other}; known: reprocess, reposition")),
    };
    let mut out: Map<String, Value> = draft.view();
    out.insert("before_png".into(), json!(b64().encode(timeline_edit::encode_png(&draft.current))));
    out.insert("after_png".into(), json!(b64().encode(&draft.candidate)));
    out.insert("change_mask_png".into(), json!(b64().encode(timeline_edit::encode_png(&draft.change_mask()))));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_body_gives_each_operation_its_own_field() {
        let body = json!({"operation": "x", "duration_ms": 80, "version": 2, "position": 3, "playback": {"mode": "loop"}, "tag": {"name": "a"}, "pose_markers": ["key"]});
        assert_eq!(value_of("duration", &body).unwrap().0, json!(80));
        assert_eq!(value_of("activate", &body).unwrap().0, json!(2));
        assert_eq!(value_of("move", &body).unwrap().0, json!(3));
        assert_eq!(value_of("playback", &body).unwrap().0, json!({"mode": "loop"}));
        assert_eq!(value_of("save_tag", &body).unwrap().0, json!({"name": "a"}));
        assert_eq!(value_of("pose", &body).unwrap().0, json!(["key"]));
        assert_eq!(value_of("reprocess", &body).unwrap().0, body);
        assert_eq!(value_of("insert", &json!({"png": "iVBORw0KGgo="})).unwrap().1.unwrap()[..4], [0x89, b'P', b'N', b'G']);
        assert_eq!(value_of("replace", &json!({})).unwrap_err(), "Choose a PNG no larger than 32 MiB.");
        assert_eq!(value_of("replace", &json!({"png": "not base64!"})).unwrap_err(), "The artwork could not be read as a PNG.");
    }

    #[test]
    fn a_picture_over_32_mib_is_refused_before_it_is_decoded() {
        let most = 4 * timeline_edit::MAX_IMAGE_BYTES.div_ceil(3);
        assert_eq!(value_of("insert", &json!({"png": "A".repeat(most)})).unwrap().1.unwrap().len(), most / 4 * 3);
        assert_eq!(value_of("insert", &json!({"png": "A".repeat(most + 4)})).unwrap_err(), "Choose a PNG no larger than 32 MiB.");
    }
}
