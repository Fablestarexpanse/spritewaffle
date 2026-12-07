//! The pixel editor's commands. One picture is open at a time; it lives here, in Rust, and the
//! window only shows it. Every change is an `sw_edit::Op`, the same data an agent would send.
//!
//! Saving writes a new PNG under `<home>/drawings/`. The one way into a job is `edit_to_anchor`: the
//! drawing becomes that job's anchor, the old anchor is kept as a take, and the anchor waits for a
//! person again. Nothing is approved here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};
use sw_edit::{hex, Doc, Op};
use sw_job::view;
use tauri::ipc::Response;
use tauri::State;

pub struct Session {
    doc: Doc,
    /// What is open, in words: "human / body1 / walk S frame 1" or "New 32 x 48".
    title: String,
    /// The name it was last saved under in this session; saving again under it overwrites that file.
    saved_as: Option<String>,
    /// The job it was opened from, as (character, job id).
    job: Option<(String, String)>,
}

#[derive(Default)]
pub struct Editor(Mutex<Option<Session>>);

const NOTHING_OPEN: &str = "no picture is open in the editor";

fn describe(session: &Session) -> Value {
    json!({
        "title": session.title,
        "width": session.doc.width(),
        "height": session.doc.height(),
        "dirty": session.doc.dirty(),
        "history": session.doc.history(),
        "colours": session.doc.colours(64).iter().map(hex).collect::<Vec<_>>(),
        "saved_as": session.saved_as,
        "job": session.job.as_ref().map(|(c, j)| json!({"character": c, "job_id": j})),
    })
}

/// Put `doc` in the editor. Refuses while the open picture has unsaved changes, unless `discard`.
fn open(editor: &Editor, doc: Doc, title: String, job: Option<(String, String)>, discard: bool) -> Result<Value, String> {
    let mut slot = editor.0.lock().map_err(|_| "the editor is stuck; restart the app")?;
    if let Some(current) = slot.as_ref().filter(|s| s.doc.dirty() && !discard) {
        return Err(format!("{} has changes that are not saved", current.title));
    }
    let session = Session { doc, title, saved_as: None, job };
    let state = describe(&session);
    *slot = Some(session);
    Ok(state)
}

fn with<T>(editor: &Editor, work: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let mut slot = editor.0.lock().map_err(|_| "the editor is stuck; restart the app")?;
    work(slot.as_mut().ok_or(NOTHING_OPEN)?)
}

/// Open one picture of a job (a frame, a facing, the anchor) in the editor. The job's file is only read.
#[tauri::command(async)]
pub fn edit_open(editor: State<'_, Editor>, character: String, job_id: String, rel: String, title: String, discard: bool) -> Result<Value, String> {
    let file = view::picture_file(&crate::jobs_dir(), &character, &job_id, &rel)?;
    let bytes = std::fs::read(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    open(&editor, Doc::from_png(&bytes)?, title, Some((character, job_id)), discard)
}

/// Open an empty, transparent picture.
#[tauri::command(async)]
pub fn edit_new(editor: State<'_, Editor>, width: u32, height: u32, discard: bool) -> Result<Value, String> {
    open(&editor, Doc::new(width, height)?, format!("New {width} x {height}"), None, discard)
}

/// What is open, or `null`.
#[tauri::command(async)]
pub fn edit_state(editor: State<'_, Editor>) -> Result<Value, String> {
    let slot = editor.0.lock().map_err(|_| "the editor is stuck; restart the app")?;
    Ok(slot.as_ref().map_or(Value::Null, describe))
}

/// The open picture's pixels: RGBA bytes, row by row.
#[tauri::command(async)]
pub fn edit_pixels(editor: State<'_, Editor>) -> Result<Response, String> {
    with(&editor, |s| Ok(Response::new(s.doc.rgba())))
}

/// The pixels as they would be after `op`, changing nothing. Shown while a stroke is being drawn.
#[tauri::command(async)]
pub fn edit_preview(editor: State<'_, Editor>, op: Op) -> Result<Response, String> {
    with(&editor, |s| s.doc.preview(&op).map(Response::new))
}

/// Do `op`. The person at the window is "You"; an agent's operations will come in under its own name.
#[tauri::command(async)]
pub fn edit_apply(editor: State<'_, Editor>, op: Op) -> Result<Value, String> {
    with(&editor, |s| {
        let changed = s.doc.apply(&op, "You")?;
        Ok(json!({"changed": changed, "state": describe(s)}))
    })
}

#[tauri::command(async)]
pub fn edit_undo(editor: State<'_, Editor>) -> Result<Value, String> {
    with(&editor, |s| {
        let label = s.doc.undo();
        Ok(json!({"label": label, "state": describe(s)}))
    })
}

#[tauri::command(async)]
pub fn edit_redo(editor: State<'_, Editor>) -> Result<Value, String> {
    with(&editor, |s| {
        let label = s.doc.redo();
        Ok(json!({"label": label, "state": describe(s)}))
    })
}

/// Where a drawing named `name` is saved. Refuses a name that is a path, and a name that is already
/// taken by a file this session did not write.
fn save_path(folder: &Path, name: &str, saved_as: Option<&str>) -> Result<PathBuf, String> {
    let name = name.trim();
    if !sw_job::plain(name) || name.ends_with('.') || name.contains(['<', '>', '"', '|', '?', '*']) {
        return Err(format!("\"{name}\" cannot be a file name; use letters, digits, spaces, - and _"));
    }
    let path = folder.join(format!("{name}.png"));
    if path.exists() && saved_as != Some(name) {
        return Err(format!("{name}.png is already in {}; pick another name", folder.display()));
    }
    Ok(path)
}

/// Save the open picture as `<home>/drawings/<name>.png`.
#[tauri::command(async)]
pub fn edit_save(editor: State<'_, Editor>, name: String) -> Result<Value, String> {
    let folder = crate::root().join("drawings");
    with(&editor, |s| {
        let path = save_path(&folder, &name, s.saved_as.as_deref())?;
        let bytes = s.doc.to_png()?;
        std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
        std::fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        s.saved_as = Some(name.trim().to_string());
        s.doc.mark_saved();
        Ok(json!({"path": path.display().to_string(), "state": describe(s)}))
    })
}

/// Make `doc` the anchor of the job `character`/`job_id` under `jobs`. The figure is enlarged onto the
/// green anchor canvas as the Python redraw does; the anchor it replaces is kept as a take; the anchor
/// stage goes back to review.
fn to_anchor(jobs: &Path, doc: &Doc, title: &str, character: &str, job_id: &str) -> Result<Value, String> {
    if !sw_job::plain(character) || !sw_job::plain(job_id) {
        return Err(format!("no job {character}/{job_id}"));
    }
    let root = jobs.join(character).join(job_id);
    sw_job::Job::open(&root).map_err(|why| format!("{character}/{job_id}: {why}"))?;
    let (png, zoom) = sw_edit::anchor::anchor_png(doc)?;
    let info = json!({"source": "editor", "drawing": title, "zoom": zoom});
    let kept = sw_job::write::put_anchor(&root, &png, info.as_object().cloned().unwrap_or_default())?;
    Ok(json!({"character": character, "job_id": job_id, "zoom": zoom, "kept_take": kept}))
}

/// Put the open picture into a job as its anchor. See `to_anchor`.
#[tauri::command(async)]
pub fn edit_to_anchor(editor: State<'_, Editor>, character: String, job_id: String) -> Result<Value, String> {
    with(&editor, |s| to_anchor(&crate::jobs_dir(), &s.doc, &s.title, &character, &job_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sw_edit::Mirror;

    fn dot() -> Op {
        Op::Stroke { points: vec![[0, 0]], colour: [1, 2, 3, 255], size: 1, pixel_perfect: false, mirror: Mirror::None }
    }

    #[test]
    fn unsaved_changes_are_not_thrown_away_without_being_told_to() {
        let editor = Editor::default();
        assert_eq!(with(&editor, |_| Ok(())).unwrap_err(), NOTHING_OPEN);
        open(&editor, Doc::new(2, 2).unwrap(), "first".into(), None, false).unwrap();
        // a picture with no changes may be replaced
        open(&editor, Doc::new(3, 3).unwrap(), "second".into(), None, false).unwrap();
        with(&editor, |s| s.doc.apply(&dot(), "You")).unwrap();
        let refused = open(&editor, Doc::new(4, 4).unwrap(), "third".into(), None, false).unwrap_err();
        assert_eq!(refused, "second has changes that are not saved");
        assert_eq!(with(&editor, |s| Ok(s.title.clone())).unwrap(), "second");
        let state = open(&editor, Doc::new(4, 4).unwrap(), "third".into(), None, true).unwrap();
        assert_eq!((state["title"].as_str(), state["width"].as_u64(), state["dirty"].as_bool()), (Some("third"), Some(4), Some(false)));
    }

    #[test]
    fn the_state_lists_history_and_colours() {
        let editor = Editor::default();
        open(&editor, Doc::new(2, 1).unwrap(), "t".into(), None, false).unwrap();
        let state = with(&editor, |s| { s.doc.apply(&dot(), "You")?; Ok(describe(s)) }).unwrap();
        assert_eq!(state["colours"], json!(["#010203"]));
        assert_eq!(state["history"], json!([{"who": "You", "label": "pencil #010203, 1 px", "undone": false}]));
        assert_eq!(state["dirty"], json!(true));
    }

    #[test]
    fn a_drawing_is_saved_under_a_plain_name_and_never_over_someone_elses_file() {
        let folder = std::env::temp_dir().join(format!("sw-edit-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(save_path(&folder, " hero walk 1 ", None).unwrap(), folder.join("hero walk 1.png"));
        for bad in ["", "  ", "..", "a/b", "a\\b", "c:x", "_x", ".x", "x.", "a*b", "a?b"] {
            assert!(save_path(&folder, bad, None).unwrap_err().contains("cannot be a file name"), "{bad}");
        }
        std::fs::write(folder.join("taken.png"), b"x").unwrap();
        assert!(save_path(&folder, "taken", None).unwrap_err().starts_with("taken.png is already in"));
        assert!(save_path(&folder, "taken", Some("other")).is_err());
        // the file this session saved may be saved over
        assert_eq!(save_path(&folder, "taken", Some("taken")).unwrap(), folder.join("taken.png"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_drawing_goes_into_a_job_as_its_anchor_and_nothing_is_approved() {
        let jobs = std::env::temp_dir().join(format!("sw-edit-anchor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&jobs);
        let root = jobs.join("made_up").join("j1");
        std::fs::create_dir_all(root.join("01_anchor")).unwrap();
        std::fs::write(root.join("job.json"), r#"{"inputs": {}, "stages": {"anchor": {"status": "approved"}}, "provenance": []}"#).unwrap();
        std::fs::write(root.join("01_anchor/anchor.png"), b"old").unwrap();
        let mut doc = Doc::new(8, 8).unwrap();

        // an empty drawing, a name that is a path and a job that is not there change nothing
        assert!(to_anchor(&jobs, &doc, "t", "made_up", "j1").unwrap_err().starts_with("the drawing is empty"));
        doc.apply(&dot(), "You").unwrap();
        assert_eq!(to_anchor(&jobs, &doc, "t", "..", "j1").unwrap_err(), "no job ../j1");
        assert!(to_anchor(&jobs, &doc, "t", "made_up", "nope").unwrap_err().starts_with("made_up/nope: no job.json"));
        assert_eq!(std::fs::read(root.join("01_anchor/anchor.png")).unwrap(), b"old");

        let done = to_anchor(&jobs, &doc, "made up frame", "made_up", "j1").unwrap();
        assert_eq!(done["zoom"], json!(921));
        let take = root.join("01_anchor/takes").join(done["kept_take"].as_str().unwrap());
        assert_eq!(std::fs::read(take).unwrap(), b"old");
        let anchor = Doc::from_png(&std::fs::read(root.join("01_anchor/anchor.png")).unwrap()).unwrap();
        assert_eq!((anchor.width(), anchor.get(0, 0), anchor.get(1024, 1000)), (2048, Some([0, 255, 0, 255]), Some([1, 2, 3, 255])));
        let meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
        assert_eq!(meta["stages"]["anchor"]["status"], "review");
        assert_eq!(meta["provenance"][0], json!({"output": "01_anchor/anchor.png", "source": "editor", "drawing": "made up frame", "zoom": 921}));
        std::fs::remove_dir_all(&jobs).unwrap();
    }
}
