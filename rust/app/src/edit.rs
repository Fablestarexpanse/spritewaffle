//! The pixel editor's commands. One picture is open at a time; it lives here, in Rust, and the
//! window only shows it. Every change is an `sw_edit::Op`, the same data an agent would send.
//!
//! Saving writes a new PNG under `<home>/drawings/`. The one way into a job is `edit_to_anchor`: the
//! drawing becomes that job's anchor, the old anchor is kept as a take, and the anchor waits for a
//! person again. Nothing is approved here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};
use sw_edit::{hex, Doc, Op, Rgba};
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
    /// The animation frame it was opened from, when it can be saved back into that frame's timeline.
    frame: Option<FrameTarget>,
}

/// A timeline frame open in the editor: where it is, the fingerprint a paint save must carry, and its
/// pixels as opened (a save sends only the pixels that differ from these).
pub struct FrameTarget {
    character: String,
    job_id: String,
    facing: String,
    action: String,
    set: String,
    frame: String,
    fingerprint: String,
    original: Vec<u8>,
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
        "frame": session.frame.as_ref().map(|f| json!({"facing": f.facing, "action": f.action, "set": f.set, "frame": f.frame})),
    })
}

/// Put `doc` in the editor. Refuses while the open picture has unsaved changes, unless `discard`.
fn open(editor: &Editor, doc: Doc, title: String, job: Option<(String, String)>, discard: bool) -> Result<Value, String> {
    open_as(editor, doc, title, job, None, discard)
}

fn open_as(editor: &Editor, doc: Doc, title: String, job: Option<(String, String)>, frame: Option<FrameTarget>, discard: bool) -> Result<Value, String> {
    let mut slot = editor.0.lock().map_err(|_| "the editor is stuck; restart the app")?;
    if let Some(current) = slot.as_ref().filter(|s| s.doc.dirty() && !discard) {
        return Err(format!("{} has changes that are not saved", current.title));
    }
    let session = Session { doc, title, saved_as: None, job, frame };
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

/// Open an animation frame as its timeline shows it, to paint and save back into that frame (`edit_to_frame`).
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn edit_open_frame(editor: State<'_, Editor>, character: String, job_id: String, facing: String, action: String, set: String, frame: String, title: String, discard: bool) -> Result<Value, String> {
    let (root, dir) = crate::timeline::place(&character, &job_id, &facing, &action, &set)?;
    let art = sw_gen::timeline_edit::frame_artwork(&root, &dir, &frame)?;
    let doc = Doc::from_png(&sw_gen::timeline_edit::encode_png(&art.image))?;
    let target = FrameTarget { character: character.clone(), job_id: job_id.clone(), facing, action, set, frame, fingerprint: art.fingerprint, original: art.image.px };
    open_as(&editor, doc, title, Some((character, job_id)), Some(target), discard)
}

/// The changed pixels as the timeline's paint save wants them: [x, y, r, g, b, a] each.
fn changed_pixels(width: u32, before: &[u8], after: &[u8]) -> Vec<Value> {
    before.chunks_exact(4).zip(after.chunks_exact(4)).enumerate().filter(|(_, (a, b))| a != b)
        .map(|(i, (_, p))| json!([i as u32 % width, i as u32 / width, p[0], p[1], p[2], p[3]])).collect()
}

/// Save what was painted into the frame it was opened from: a new version of that frame in its timeline
/// (Restore or an older version in the timeline takes it back). Refuses when the frame changed since it
/// was opened.
#[tauri::command(async)]
pub fn edit_to_frame(editor: State<'_, Editor>) -> Result<Value, String> {
    with(&editor, |s| {
        let t = s.frame.as_mut().ok_or("this picture was not opened from an animation frame; open one from the Animations tab")?;
        let now = s.doc.rgba();
        if now.len() != t.original.len() {
            return Err("the picture's size changed; a frame keeps its cell size".into());
        }
        let pixels = changed_pixels(s.doc.width(), &t.original, &now);
        if pixels.is_empty() {
            return Ok(json!({"changed": 0, "state": describe(s)}));
        }
        let (root, dir) = crate::timeline::place(&t.character, &t.job_id, &t.facing, &t.action, &t.set)?;
        let body = json!({"fingerprint": t.fingerprint, "pixels": pixels});
        sw_gen::timeline_edit::update(&root, &dir, &json!(t.frame), "paint", &body, None, &crate::profiles_dir())?;
        let art = sw_gen::timeline_edit::frame_artwork(&root, &dir, &t.frame)?;
        (t.fingerprint, t.original) = (art.fingerprint, art.image.px);
        let changed = pixels.len();
        s.doc.mark_saved();
        Ok(json!({"changed": changed, "state": describe(s)}))
    })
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

// ---- the agent's side (docs/PLAN_AGENT.md, step A4) ----
// The agent works on the picture that is open, through the same `Op`s as the window. It opens
// nothing, saves nothing and puts nothing into a job: those stay a person's clicks.

/// The name the agent's changes carry in the history list.
const AGENT: &str = "Agent";
const NOTHING_FOR_AGENT: &str = "no picture is open on the Draw screen. The person opens one there: Edit on a job's picture, or New";
/// A picture up to this many pixels on each side is also given as a grid of letters.
const GRID_SIDE: u32 = 64;
const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

fn for_agent<T>(editor: Option<&Editor>, work: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let mut slot = editor.ok_or(NOTHING_FOR_AGENT)?.0.lock().map_err(|_| "the editor is stuck; restart the app")?;
    work(slot.as_mut().ok_or(NOTHING_FOR_AGENT)?)
}

/// Each colour of the picture, most used first: the colour, how many pixels, and the box they lie in
/// as (left, right, top, bottom). Fully transparent pixels are left out.
fn colour_table(doc: &Doc) -> Vec<(Rgba, usize, [u32; 4])> {
    let mut found: std::collections::HashMap<Rgba, (usize, [u32; 4])> = std::collections::HashMap::new();
    for (i, pixel) in doc.pixels().iter().enumerate().filter(|(_, p)| p[3] != 0) {
        let (x, y) = (i as u32 % doc.width(), i as u32 / doc.width());
        let (count, at) = found.entry(*pixel).or_insert((0, [x, x, y, y]));
        *count += 1;
        *at = [at[0].min(x), at[1].max(x), at[2].min(y), at[3].max(y)];
    }
    let mut all: Vec<(Rgba, usize, [u32; 4])> = found.into_iter().map(|(colour, (count, at))| (colour, count, at)).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    all
}

/// The open picture as text, for a model that cannot see: its size, its colours with where each lies,
/// and for a small picture every pixel as a letter.
pub(crate) fn agent_picture(editor: Option<&Editor>) -> Result<String, String> {
    for_agent(editor, |s| {
        let (doc, table) = (&s.doc, colour_table(&s.doc));
        let grid = doc.width() <= GRID_SIDE && doc.height() <= GRID_SIDE && table.len() <= LETTERS.len();
        let mut text = format!("The picture open on the Draw screen: {} x {} pixels. x counts from 0 at the left, y from 0 at the top.\n", doc.width(), doc.height());
        if table.is_empty() {
            return Ok(text + "It is empty: every pixel is see-through.");
        }
        text += &format!("Its {} colours, most used first:{}\n", table.len(), if grid { " letter, colour, pixels, where" } else { " colour, pixels, where" });
        for (n, (colour, count, at)) in table.iter().enumerate().take(if grid { LETTERS.len() } else { 24 }) {
            let letter = if grid { format!("{} ", LETTERS[n] as char) } else { String::new() };
            text += &format!("{letter}{} {count} px, x {} to {}, y {} to {}\n", hex(colour), at[0], at[1], at[2], at[3]);
        }
        if !grid {
            return Ok(text + "It is too large, or has too many colours, to give pixel by pixel. A part of it, such as a tabard, is made of many shades: one replace changes one shade, so use op recolour, which changes a colour and the shades near it and keeps the shading; give at, a pixel of that part, to change only the part touching it. Do not guess which colour is which part: when you cannot tell, ask the person.");
        }
        text += "Every pixel, one letter each, a dot where it is see-through. Each line is one y, its leftmost letter is x 0:\n";
        let letter: std::collections::HashMap<Rgba, char> = table.iter().enumerate().map(|(n, (colour, ..))| (*colour, LETTERS[n] as char)).collect();
        for (y, row) in doc.pixels().chunks(doc.width() as usize).enumerate() {
            text += &format!("y {y:<2} {}\n", row.iter().map(|p| if p[3] == 0 { '.' } else { letter[p] }).collect::<String>());
        }
        Ok(text)
    })
}

/// `#rrggbb` or `#rrggbbaa`; "erase" is see-through.
fn colour_from(args: &Value, key: &str) -> Result<Rgba, String> {
    let text = args[key].as_str().map(str::trim).ok_or(format!("give {key} as a colour like #336699"))?;
    if ["erase", "transparent", "none"].contains(&text.to_lowercase().as_str()) {
        return Ok([0, 0, 0, 0]);
    }
    let digits = text.trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
    match (digits.len(), byte(0), byte(2), byte(4)) {
        (6, Some(r), Some(g), Some(b)) => Ok([r, g, b, 255]),
        (8, Some(r), Some(g), Some(b)) => Ok([r, g, b, byte(6).ok_or(format!("{text} is not a colour"))?]),
        _ => Err(format!("{text} is not a colour. Write it like #336699, or erase")),
    }
}

fn point_from(value: &Value, key: &str) -> Result<sw_edit::Point, String> {
    let whole = |v: &Value| v.as_i64().and_then(|n| i32::try_from(n).ok());
    match value.as_array().map(Vec::as_slice) {
        Some([x, y]) => whole(x).zip(whole(y)).map(|(x, y)| [x, y]),
        _ => None,
    }.ok_or(format!("give {key} as [x, y], two whole numbers"))
}

/// How near a colour must be to be recoloured, when the model does not say.
const NEAR: u32 = 60;

/// The most rows, and letters in a row, one grid may have.
const GRID_MOST: usize = 256;

/// op grid: rows of letters from the top-left pixel `at`, each letter a colour named in `colours`; a dot
/// or a space leaves that pixel as it is. The way to draw a whole sprite in one change.
fn grid_from(args: &Value) -> Result<Op, String> {
    let at = if args["at"].is_null() { [0, 0] } else { point_from(&args["at"], "at")? };
    let rows = args["rows"].as_array().filter(|r| !r.is_empty() && r.len() <= GRID_MOST)
        .ok_or(format!("give rows as a list of strings, one per line of pixels, at most {GRID_MOST}"))?;
    let named = args["colours"].as_object().ok_or("give colours as an object: each letter used in rows and its colour, like {\"A\": \"#336699\"}")?;
    let mut colours = std::collections::HashMap::new();
    for (letter, colour) in named {
        let mut chars = letter.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return Err(format!("colours: {letter:?} is not one letter")) };
        colours.insert(c, colour_from(&json!({"colour": colour}), "colour").map_err(|why| format!("colours {letter}: {why}"))?);
    }
    let mut cells = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let row = row.as_str().ok_or(format!("row {y} is not a string"))?;
        if row.chars().count() > GRID_MOST {
            return Err(format!("row {y} is longer than {GRID_MOST} letters"));
        }
        for (x, c) in row.chars().enumerate() {
            if c == '.' || c == ' ' {
                continue;
            }
            let colour = colours.get(&c).ok_or(format!("row {y} has the letter {c}, which colours does not name"))?;
            cells.push(([at[0] + x as i32, at[1] + y as i32], *colour));
        }
    }
    Ok(Op::Pixels { cells })
}

/// The `Op` a model asked for. Its arguments are flat and its colours are written as text.
fn op_from(args: &Value) -> Result<Op, String> {
    let point = |key: &str| point_from(&args[key], key);
    let flag = |key: &str| args[key] == true;
    Ok(match args["op"].as_str().map(str::trim) {
        Some("replace") => Op::Replace { from: colour_from(args, "old_colour")?, to: colour_from(args, "colour")? },
        Some("fill") => Op::Fill { at: point("at")?, colour: colour_from(args, "colour")?, everywhere: flag("everywhere") },
        Some("rect") => Op::Rect { from: point("from")?, to: point("to")?, colour: colour_from(args, "colour")?, filled: flag("filled"), mirror: Default::default() },
        Some("ellipse") => Op::Ellipse { from: point("from")?, to: point("to")?, colour: colour_from(args, "colour")?, filled: flag("filled"), mirror: Default::default() },
        Some("line") => Op::Line { from: point("from")?, to: point("to")?, colour: colour_from(args, "colour")?, size: 1, mirror: Default::default() },
        Some("pencil") => {
            let points = args["points"].as_array().filter(|p| !p.is_empty() && p.len() <= 2000).ok_or("give points as [[x, y], ...]")?;
            Op::Stroke { points: points.iter().map(|p| point_from(p, "each point")).collect::<Result<_, _>>()?, colour: colour_from(args, "colour")?, size: 1, pixel_perfect: false, mirror: Default::default() }
        }
        Some("grid") => grid_from(args)?,
        Some("recolour") => Op::Recolour {
            from: colour_from(args, "old_colour")?,
            to: colour_from(args, "colour")?,
            near: match &args["near"] {
                Value::Null => NEAR,
                v => v.as_u64().filter(|n| (1..=255).contains(n)).ok_or("give near as a whole number from 1 to 255")? as u32,
            },
            at: if args["at"].is_null() { None } else { Some(point_from(&args["at"], "at")?) },
        },
        _ => return Err("op must be one of: replace, recolour, fill, rect, ellipse, line, pencil, grid".into()),
    })
}

/// One change by the agent to the open picture: one entry in the shared history, under its name.
/// Gives what to tell the model, and how the chat's Undo takes this one change back.
pub(crate) fn agent_edit(editor: Option<&Editor>, args: &Value) -> Result<(String, Value), String> {
    let op = op_from(args)?;
    for_agent(editor, |s| {
        let changed = s.doc.apply(&op, AGENT)?;
        if changed == 0 {
            return Err(match &op {
                Op::Replace { from, .. } => format!("nothing changed: no pixel has the colour {}. The picture's colours are: {}", hex(from), colour_table(&s.doc).iter().take(16).map(|(c, ..)| hex(c)).collect::<Vec<_>>().join(", ")),
                // the model aimed at a part and missed: say what it hit, so the next try can aim again
                Op::Recolour { from, near, at: Some(at), .. } => match s.doc.get(at[0], at[1]) {
                    None => format!("nothing changed: [{}, {}] is outside the picture, which is {} x {}", at[0], at[1], s.doc.width(), s.doc.height()),
                    Some(p) if p[3] == 0 => format!("nothing changed: the pixel at [{}, {}] is see-through, not part of anything. Give at as a pixel of the part to recolour", at[0], at[1]),
                    Some(p) => format!("nothing changed: the pixel at [{}, {}] is {}, which is {} from {}, further than near {near}. Give at as a pixel of the part to recolour, or leave at out to recolour every shade near {} in the picture", at[0], at[1], hex(&p), distance(&p, from), hex(from), hex(from)),
                },
                Op::Recolour { from, near, .. } => format!("nothing changed: no pixel is within {near} of {}. The picture's colours are: {}", hex(from), colour_table(&s.doc).iter().take(16).map(|(c, ..)| hex(c)).collect::<Vec<_>>().join(", ")),
                _ => format!("nothing changed: those pixels already have that colour, or the place is outside the picture, which is {} x {}", s.doc.width(), s.doc.height()),
            });
        }
        let label = op.label(changed);
        let at = s.doc.history().iter().filter(|entry| !entry.undone).count();
        Ok((format!("Changed {changed} pixels: {label}. The person sees it on the Draw screen and can undo it there. It is not saved: saving is the Save button on the Draw screen, the person's to press."), json!({"what": "pixels", "label": label, "at": at})))
    })
}

/// How far apart two colours are: the straight-line distance in RGB, rounded.
fn distance(a: &Rgba, b: &Rgba) -> u32 {
    ((0..3).map(|c| (a[c] as f64 - b[c] as f64).powi(2)).sum::<f64>()).sqrt().round() as u32
}

/// What a see-through pixel shows as in the picture given to a model that sees.
pub(crate) const UNDER: Rgba = [255, 0, 255, 255];

/// The open picture for a model that sees: a small one drawn large (about 512 px on its longer side), a
/// large one drawn smaller (at most 1024 px), with words saying how a point seen maps to a pixel.
pub(crate) fn agent_picture_png(editor: Option<&Editor>) -> Result<(Vec<u8>, String), String> {
    for_agent(editor, |s| {
        let side = s.doc.width().max(s.doc.height());
        let (up, down) = ((512 / side).clamp(1, 64), side.div_ceil(1024).clamp(1, 64));
        let size = if up > 1 {
            format!("each pixel drawn as a {up} x {up} block, so a point you see at (x, y) is pixel (x / {up}, y / {up})")
        } else if down > 1 {
            format!("drawn at 1/{down} of its size, so a point you see at (x, y) is pixel (x * {down}, y * {down})")
        } else {
            "drawn at its own size".to_string()
        };
        Ok((s.doc.view_png(up, down, UNDER)?, format!("The picture on the Draw screen, {size}; magenta is see-through.")))
    })
}

/// What is open on the Draw screen, for the agent's instructions: its title and size.
pub(crate) fn agent_open(editor: &Editor) -> Option<String> {
    let slot = editor.0.lock().ok()?;
    slot.as_ref().map(|s| format!("{}, {} x {} pixels", s.title, s.doc.width(), s.doc.height()))
}

/// The agent's own Undo: its last change, while that is still the last thing done to the picture.
pub(crate) fn agent_undo_last(editor: Option<&Editor>) -> Result<String, String> {
    for_agent(editor, |s| {
        let last = s.doc.history().into_iter().filter(|entry| !entry.undone).last();
        match last {
            None => Err("nothing has been changed on this picture, so there is nothing to take back".into()),
            Some(entry) if entry.who != AGENT => Err("the last change to the picture is the person's, not yours; Undo on the Draw screen is theirs to press".into()),
            Some(_) => s.doc.undo().map(|label| format!("Taken back: {label}. The picture is as it was before that change; Redo on the Draw screen brings it back.")).ok_or("there is nothing to undo".into()),
        }
    })
}

/// The chat's Undo for one change by the agent: only while that change is still the last thing done.
pub(crate) fn agent_undo(editor: &Editor, change: &Value) -> Result<String, String> {
    for_agent(Some(editor), |s| {
        let done: Vec<_> = s.doc.history().into_iter().filter(|entry| !entry.undone).collect();
        let last = done.last().filter(|entry| entry.who == AGENT && Some(entry.label.as_str()) == change["label"].as_str() && Some(done.len() as u64) == change["at"].as_u64());
        if last.is_none() {
            return Err("the picture was changed after that; use Undo on the Draw screen".into());
        }
        s.doc.undo().map(|label| format!("Taken back: {label}.")).ok_or("there is nothing to undo".into())
    })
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

    fn opened(width: u32, height: u32) -> Editor {
        let editor = Editor::default();
        open(&editor, Doc::new(width, height).unwrap(), "made up".into(), None, false).unwrap();
        editor
    }

    #[test]
    fn the_agent_gets_the_open_picture_as_text() {
        assert_eq!(agent_picture(None).unwrap_err(), NOTHING_FOR_AGENT);
        assert_eq!(agent_picture(Some(&Editor::default())).unwrap_err(), NOTHING_FOR_AGENT);
        let editor = opened(6, 4);
        assert_eq!(agent_picture(Some(&editor)).unwrap(), "The picture open on the Draw screen: 6 x 4 pixels. x counts from 0 at the left, y from 0 at the top.\nIt is empty: every pixel is see-through.");
        with(&editor, |s| {
            s.doc.apply(&Op::Rect { from: [1, 0], to: [4, 3], colour: [10, 20, 30, 255], filled: true, mirror: Mirror::None }, "You")?;
            s.doc.apply(&Op::Line { from: [5, 2], to: [5, 3], colour: [200, 160, 64, 255], size: 1, mirror: Mirror::None }, "You")
        }).unwrap();
        assert_eq!(agent_picture(Some(&editor)).unwrap(), "The picture open on the Draw screen: 6 x 4 pixels. x counts from 0 at the left, y from 0 at the top.\n\
            Its 2 colours, most used first: letter, colour, pixels, where\n\
            A #0a141e 16 px, x 1 to 4, y 0 to 3\n\
            B #c8a040 2 px, x 5 to 5, y 2 to 3\n\
            Every pixel, one letter each, a dot where it is see-through. Each line is one y, its leftmost letter is x 0:\n\
            y 0  .AAAA.\ny 1  .AAAA.\ny 2  .AAAAB\ny 3  .AAAAB\n");

        // too large to spell out: the colours and where they lie, no grid
        let large = opened(65, 2);
        with(&large, |s| s.doc.apply(&Op::Fill { at: [0, 0], colour: [1, 2, 3, 255], everywhere: false }, "You")).unwrap();
        let text = agent_picture(Some(&large)).unwrap();
        assert!(text.contains("#010203 130 px, x 0 to 64, y 0 to 1\n") && text.ends_with("Do not guess which colour is which part: when you cannot tell, ask the person.") && !text.contains("Every pixel"), "{text}");
        assert_eq!(agent_open(&large).as_deref(), Some("made up, 65 x 2 pixels"));
        assert_eq!(agent_open(&Editor::default()), None);
    }

    #[test]
    fn the_agent_changes_pixels_as_one_undoable_entry() {
        let editor = opened(6, 4);
        with(&editor, |s| s.doc.apply(&Op::Rect { from: [1, 0], to: [4, 3], colour: [10, 20, 30, 255], filled: true, mirror: Mirror::None }, "You")).unwrap();
        let edit = |args: Value| agent_edit(Some(&editor), &args);

        let (said, change) = edit(json!({"op": "replace", "old_colour": "#0A141E", "colour": " #c8a040 "})).unwrap();
        assert_eq!(said, "Changed 16 pixels: replace #0a141e with #c8a040, 16 px. The person sees it on the Draw screen and can undo it there. It is not saved: saving is the Save button on the Draw screen, the person's to press.");
        assert_eq!(change, json!({"what": "pixels", "label": "replace #0a141e with #c8a040, 16 px", "at": 2}));
        let history = with(&editor, |s| Ok(s.doc.history())).unwrap();
        assert_eq!(history.iter().map(|e| e.who.as_str()).collect::<Vec<_>>(), ["You", "Agent"], "the same history, under its own name");
        assert!(with(&editor, |s| Ok(s.doc.dirty() && s.saved_as.is_none())).unwrap(), "changed, and not saved by the agent");

        // what it refuses, each leaving no entry
        assert_eq!(edit(json!({"op": "replace", "old_colour": "#0a141e", "colour": "#ffffff"})).unwrap_err(), "nothing changed: no pixel has the colour #0a141e. The picture's colours are: #c8a040");
        assert_eq!(edit(json!({"op": "fill", "at": [99, 0], "colour": "#ffffff"})).unwrap_err(), "nothing changed: those pixels already have that colour, or the place is outside the picture, which is 6 x 4");
        for (args, why) in [
            (json!({"op": "save"}), "op must be one of: replace, recolour, fill, rect, ellipse, line, pencil, grid"),
            (json!({"colour": "#ffffff"}), "op must be one of: replace, recolour, fill, rect, ellipse, line, pencil, grid"),
            (json!({"op": "fill", "at": [1, 1], "colour": "gold"}), "gold is not a colour. Write it like #336699, or erase"),
            (json!({"op": "fill", "at": [1, 1], "colour": "#ggg000"}), "#ggg000 is not a colour. Write it like #336699, or erase"),
            (json!({"op": "fill", "at": [1, 1]}), "give colour as a colour like #336699"),
            (json!({"op": "replace", "colour": "#ffffff"}), "give old_colour as a colour like #336699"),
            (json!({"op": "fill", "at": "1,1", "colour": "#ffffff"}), "give at as [x, y], two whole numbers"),
            (json!({"op": "rect", "from": [0, 0], "to": [1.5, 2], "colour": "#ffffff"}), "give to as [x, y], two whole numbers"),
            (json!({"op": "pencil", "points": [], "colour": "#ffffff"}), "give points as [[x, y], ...]"),
            (json!({"op": "pencil", "points": vec![[0, 0]; 2001], "colour": "#ffffff"}), "give points as [[x, y], ...]"),
            (json!({"op": "grid", "rows": ["AB"], "colours": {"A": "#ffffff"}}), "row 0 has the letter B, which colours does not name"),
            (json!({"op": "grid", "rows": ["A"], "colours": {"AB": "#ffffff"}}), "colours: \"AB\" is not one letter"),
            (json!({"op": "grid", "rows": ["A"], "colours": {"A": "gold"}}), "colours A: gold is not a colour. Write it like #336699, or erase"),
            (json!({"op": "grid", "rows": [], "colours": {"A": "#ffffff"}}), "give rows as a list of strings, one per line of pixels, at most 256"),
            (json!({"op": "grid", "rows": ["A"]}), "give colours as an object: each letter used in rows and its colour, like {\"A\": \"#336699\"}"),
            (json!({"op": "grid", "rows": [7], "colours": {"A": "#ffffff"}}), "row 0 is not a string"),
            (json!({"op": "recolour", "old_colour": "#000000", "colour": "#ffffff", "near": 0}), "give near as a whole number from 1 to 255"),
            (json!({"op": "recolour", "old_colour": "#000000", "colour": "#ffffff", "near": 300}), "give near as a whole number from 1 to 255"),
            (json!({"op": "recolour", "old_colour": "#000000", "colour": "#ffffff", "near": "lots"}), "give near as a whole number from 1 to 255"),
            (json!({"op": "recolour", "colour": "#ffffff"}), "give old_colour as a colour like #336699"),
            (json!({"op": "pencil", "points": [[0, 0], [1]], "colour": "#ffffff"}), "give each point as [x, y], two whole numbers"),
        ] {
            assert_eq!(edit(args.clone()).unwrap_err(), why, "{args}");
        }
        assert_eq!(with(&editor, |s| Ok(s.doc.history().len())).unwrap(), 2);
        assert_eq!(agent_edit(None, &json!({"op": "fill", "at": [0, 0], "colour": "#ffffff"})).unwrap_err(), NOTHING_FOR_AGENT);

        // the other operations, and erasing
        assert!(edit(json!({"op": "rect", "from": [0, 0], "to": [5, 3], "colour": "#ff0000"})).unwrap().0.starts_with("Changed 16 pixels: rectangle #ff0000"));
        assert!(edit(json!({"op": "line", "from": [0, 0], "to": [5, 0], "colour": "erase"})).unwrap().0.starts_with("Changed 6 pixels: line erase"));
        let (_, last) = edit(json!({"op": "pencil", "points": [[2, 2], [3, 2]], "colour": "#00ff0080"})).unwrap();
        assert_eq!(with(&editor, |s| Ok(s.doc.get(3, 2))).unwrap(), Some([0, 255, 0, 128]));

        // the chat's Undo takes back that one change, and only while it is still the last thing done
        assert_eq!(agent_undo(&editor, &change).unwrap_err(), "the picture was changed after that; use Undo on the Draw screen");
        assert_eq!(agent_undo(&editor, &last).unwrap(), "Taken back: pencil #00ff0080, 2 px.");
        assert_eq!(with(&editor, |s| Ok(s.doc.get(3, 2))).unwrap(), Some([200, 160, 64, 255]));
        assert_eq!(agent_undo(&editor, &last).unwrap_err(), "the picture was changed after that; use Undo on the Draw screen", "not twice");
        with(&editor, |s| s.doc.apply(&dot(), "You")).unwrap();
        let mine = json!({"what": "pixels", "label": with(&editor, |s| Ok(s.doc.history().last().unwrap().label.clone())).unwrap(), "at": 5});
        assert_eq!(agent_undo(&editor, &mine).unwrap_err(), "the picture was changed after that; use Undo on the Draw screen", "a person's change is not the agent's to take back");

        // a grid draws many pixels as one change; dots and spaces leave pixels alone; what falls off the picture is dropped
        let kept = with(&editor, |s| Ok((s.doc.get(3, 1), s.doc.get(1, 2)))).unwrap();
        let (text, _) = edit(json!({"op": "grid", "at": [1, 1], "rows": ["AB.", " A", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"], "colours": {"A": "#102030", "B": "erase"}})).unwrap();
        assert!(text.starts_with("Changed "), "{text}");
        with(&editor, |s| {
            assert_eq!(s.doc.get(1, 1), Some([0x10, 0x20, 0x30, 255]));
            assert_eq!(s.doc.get(2, 1), Some([0, 0, 0, 0]));
            assert_eq!(s.doc.get(2, 2), Some([0x10, 0x20, 0x30, 255]));
            assert_eq!((s.doc.get(3, 1), s.doc.get(1, 2)), kept, "a dot and a space leave their pixels as they were");
            assert_eq!(s.doc.history().last().unwrap().who, AGENT);
            Ok(())
        }).unwrap();
        with(&editor, |s| { s.doc.undo(); Ok(()) }).unwrap();

        // a model that sees gets the picture drawn large, at the size the words say
        let (png, words) = agent_picture_png(Some(&editor)).unwrap();
        assert_eq!(Doc::from_png(&png).unwrap().width(), 6 * 64, "a 6 px picture is drawn at most 64 times larger");
        assert_eq!(words, "The picture on the Draw screen, each pixel drawn as a 64 x 64 block, so a point you see at (x, y) is pixel (x / 64, y / 64); magenta is see-through.");
        let (png, _) = agent_picture_png(Some(&opened(32, 40))).unwrap();
        assert_eq!(Doc::from_png(&png).unwrap().height(), 480);
        let (png, words) = agent_picture_png(Some(&opened(2048, 1500))).unwrap();
        assert_eq!((Doc::from_png(&png).unwrap().width(), Doc::from_png(&png).unwrap().height()), (1024, 750));
        assert!(words.contains("drawn at 1/2 of its size, so a point you see at (x, y) is pixel (x * 2, y * 2)"), "{words}");
        let (_, words) = agent_picture_png(Some(&opened(700, 30))).unwrap();
        assert!(words.contains("drawn at its own size"), "{words}");
        assert_eq!(agent_picture_png(None).unwrap_err(), NOTHING_FOR_AGENT);

        // a recolour that misses its part says what it hit
        let fresh = opened(4, 2);
        let edit_fresh = |args: Value| agent_edit(Some(&fresh), &args);
        edit_fresh(json!({"op": "grid", "rows": ["AB.."], "colours": {"A": "#ff0000", "B": "#0000ff"}})).unwrap();
        assert_eq!(edit_fresh(json!({"op": "recolour", "old_colour": "#ff0000", "colour": "#00ff00", "at": [1, 0]})).unwrap_err(), "nothing changed: the pixel at [1, 0] is #0000ff, which is 361 from #ff0000, further than near 60. Give at as a pixel of the part to recolour, or leave at out to recolour every shade near #ff0000 in the picture");
        assert_eq!(edit_fresh(json!({"op": "recolour", "old_colour": "#ff0000", "colour": "#00ff00", "at": [3, 1]})).unwrap_err(), "nothing changed: the pixel at [3, 1] is see-through, not part of anything. Give at as a pixel of the part to recolour");
        assert_eq!(edit_fresh(json!({"op": "recolour", "old_colour": "#ff0000", "colour": "#00ff00", "at": [9, 0]})).unwrap_err(), "nothing changed: [9, 0] is outside the picture, which is 4 x 2");
        assert_eq!(edit_fresh(json!({"op": "recolour", "old_colour": "#00ff00", "colour": "#ffffff", "near": 10})).unwrap_err(), "nothing changed: no pixel is within 10 of #00ff00. The picture's colours are: #0000ff, #ff0000");
        assert!(edit_fresh(json!({"op": "recolour", "old_colour": "#ff0000", "colour": "#00ff00", "at": [0, 0]})).unwrap().0.starts_with("Changed 1 pixels: recolour #ff0000 to #00ff00, near 60, one part"));

        // the agent's own Undo: its last change only, never the person's
        assert_eq!(agent_undo_last(Some(&editor)).unwrap_err(), "the last change to the picture is the person's, not yours; Undo on the Draw screen is theirs to press");
        with(&editor, |s| { s.doc.undo(); Ok(()) }).unwrap();
        let before = with(&editor, |s| Ok(s.doc.rgba())).unwrap();
        edit(json!({"op": "replace", "old_colour": "#c8a040", "colour": "#ffffff"})).unwrap();
        assert_eq!(agent_undo_last(Some(&editor)).unwrap(), "Taken back: replace #c8a040 with #ffffff, 8 px. The picture is as it was before that change; Redo on the Draw screen brings it back.");
        assert_eq!(with(&editor, |s| Ok(s.doc.rgba())).unwrap(), before, "exactly as it was");
        let fresh = opened(2, 2);
        assert_eq!(agent_undo_last(Some(&fresh)).unwrap_err(), "nothing has been changed on this picture, so there is nothing to take back");
        assert_eq!(agent_undo_last(None).unwrap_err(), NOTHING_FOR_AGENT);
    }
}
