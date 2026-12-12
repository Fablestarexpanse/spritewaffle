//! Editing an animation's timeline: the person's non-destructive changes to the processed frames of one
//! set (order, hidden frames, copies, inserted and replaced pictures, durations, pose markers, the
//! playback range, animation tags, painted pixels, and reprocessed or moved frames from `frame_repair`).
//! Port of the edit half of `core/timeline.py`; `timeline.rs` reads what this writes.
//!
//! `edits/animations/<facing>/<action>/<set>/timeline.json` is written as Python writes it
//! (`json.dumps(state, indent=2)`, key order kept), under the same lock file, so either app can edit the
//! same timeline. Saved pictures are content-addressed (`replacements/<sha256>.png`); the PNG bytes this
//! app writes are not PIL's, so the same edit gets another name here, and both apps read either.

use std::fs::File;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::Digest;
use sw_pixel::Rgba;

use crate::clip::hex_sha256;
use crate::pyunicode;
use crate::timeline::{self, colour_frames, edit_directory, name, replacement_path, truthy, Frame};

pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// Aseprite stores frame durations as unsigned 16-bit integers.
pub const MAX_DURATION_MS: i64 = 65_535;
pub const ORDER_OPERATIONS: [&str; 7] = ["duplicate", "move", "insert", "insert_blank", "remove", "undo", "redo"];
pub const TAG_OPERATIONS: [&str; 2] = ["save_tag", "remove_tag"];
pub const PLAYBACK_MODES: [&str; 3] = ["source", "loop", "once"];
pub const POSE_MARKER_TYPES: [(&str, &str); 8] = [
    ("contact", "Contact"), ("passing", "Passing"), ("anticipation", "Anticipation"), ("impact", "Impact"),
    ("recovery", "Recovery"), ("idle", "Idle"), ("key", "Key pose"), ("loop_transition", "Loop transition"),
];
pub const STALE_PIXELS: &str = "The frame changed after the editor opened. Close and reopen the editor to load the current frame.";
const OTHER_OPERATIONS: [&str; 9] = ["duration", "replace", "restore", "activate", "paint", "playback", "reprocess", "reposition", "pose"];
/// PIL refuses a picture of more than twice `Image.MAX_IMAGE_PIXELS` as a decompression bomb.
const BOMB_PIXELS: u64 = 2 * 89_478_485;

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn digest(path: &Path) -> Result<String, String> {
    hex_sha256(path).ok_or_else(|| format!("cannot read {}", path.display()))
}

/// The set's folder for a facing, action and set name, refusing anything that is not a plain name.
pub fn directory(root: &Path, facing: &str, action: &str, frame_set: &str) -> Result<PathBuf, String> {
    if [facing, action].iter().any(|n| n.is_empty() || *n == "." || *n == ".." || n.chars().any(|c| "/\\:\0".contains(c))) {
        return Err("Facing and action must each be a single name.".into());
    }
    let digits = frame_set.strip_suffix('f').unwrap_or(frame_set);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Choose a numbered frame set such as 12f or 24f.".into());
    }
    let pixel = root.join("04_pixel");
    let path = pixel.join(facing).join(action).join(frame_set);
    if let (Ok(base), Ok(real)) = (pixel.canonicalize(), path.canonicalize()) {
        if !real.starts_with(&base) || real == base {
            return Err("The frame set must be inside this job.".into());
        }
    }
    Ok(path)
}

/// `000.png`, `copy-3`, `insert-1`: the IDs a timeline frame can have.
fn frame_id_shape(id: &str) -> bool {
    if let Some(n) = id.strip_suffix(".png") {
        return n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit());
    }
    let number = id.strip_prefix("copy-").or_else(|| id.strip_prefix("insert-"));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !n.starts_with('0'))
}

/// Hold the set's `.timeline.lock` (the file the Python app locks) until dropped.
fn lock(folder: &Path) -> Result<File, String> {
    let path = folder.join(".timeline.lock");
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err("Another timeline save is in progress. Retry when it finishes.".into()),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("cannot lock {}: {e}", path.display())),
    }
}

// ---- pictures ----

/// A PNG's pixels as PIL's `convert("RGBA")` gives them: palettes and tRNS become alpha, 16-bit samples
/// keep their high byte, grey becomes RGB.
pub(crate) fn decode_rgba(bytes: &[u8]) -> Result<Rgba, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let px: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|v| [*v, *v, *v, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err("palette not expanded".into()),
    };
    Ok(Rgba { w: info.width as usize, h: info.height as usize, px })
}

/// An RGBA picture as PNG bytes.
pub fn encode_png(img: &Rgba) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("a PNG header writes to memory");
    w.write_image_data(&img.px).expect("RGBA data of the stated size");
    drop(w);
    out
}

fn source_size(source: &Path) -> Result<(u32, u32), String> {
    timeline::png_size(source).ok_or_else(|| format!("cannot read {}", source.display()))
}

/// Python's `_check_png` on a PNG's header: the source frame's size, one frame.
fn check_png(info: &png::Info, source: &Path) -> Result<(), String> {
    let (w, h) = source_size(source)?;
    if (info.width, info.height) != (w, h) {
        return Err(format!("PNG must be {w} × {h} pixels."));
    }
    if info.animation_control.is_some_and(|a| a.num_frames != 1) {
        return Err("Choose a single-frame PNG.".into());
    }
    Ok(())
}

/// Python's `_png`: a person's PNG checked against the source frame and stored as RGBA.
pub(crate) fn png_for(data: &[u8], source: &Path) -> Result<Vec<u8>, String> {
    if data.is_empty() || data.len() > MAX_IMAGE_BYTES {
        return Err("Choose a PNG no larger than 32 MiB.".into());
    }
    let unreadable = || "The artwork could not be read as a PNG.".to_string();
    let reader = png::Decoder::new(std::io::Cursor::new(data)).read_info().map_err(|_| unreadable())?;
    if reader.info().width as u64 * reader.info().height as u64 > BOMB_PIXELS {
        return Err(unreadable());
    }
    check_png(reader.info(), source)?;
    drop(reader);
    Ok(encode_png(&decode_rgba(data).map_err(|_| unreadable())?))
}

/// Keep a PNG under its digest; the digest.
pub(crate) fn store_png(root: &Path, frame_set: &Path, png: &[u8]) -> Result<String, String> {
    let digest = sha256_hex(png);
    let path = replacement_path(root, frame_set, &json!(digest)).expect("a sha256 is a digest");
    std::fs::create_dir_all(path.parent().expect("replacements/")).map_err(|e| format!("cannot make {}: {e}", path.display()))?;
    if !path.is_file() || hex_sha256(&path).as_deref() != Some(digest.as_str()) {
        sw_job::write::replace_bytes(&path, png)?;
    }
    Ok(digest)
}

// ---- reading the state ----

pub(crate) fn state_path(root: &Path, frame_set: &Path) -> PathBuf {
    edit_directory(root, frame_set).join("timeline.json")
}

fn history(edit: &Value) -> Vec<Value> {
    let mut versions: Vec<Value> = edit.get("history").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(active) = edit.get("replacement").filter(|a| truthy(a)) {
        if !versions.contains(active) {
            versions.push(active.clone());
        }
    }
    versions
}

fn order(sources: &[PathBuf], state: &Value) -> Vec<String> {
    let mut saved = timeline::strings(&state["order"]);
    for p in sources {
        if !saved.contains(&name(p)) {
            saved.push(name(p));
        }
    }
    saved
}

fn active_path(root: &Path, frame_set: &Path, replacement: Option<&Value>, source_digest: &str) -> Option<PathBuf> {
    let r = replacement.filter(|r| truthy(r))?;
    if r["source"].as_str() != Some(source_digest) {
        return None;
    }
    replacement_path(root, frame_set, &r["digest"]).filter(|p| p.is_file() && hex_sha256(p).as_deref() == r["digest"].as_str())
}

fn selected_frame(root: &Path, frame_set: &Path, sources: &[PathBuf], state: &Value, frame: &str) -> Result<Frame, String> {
    let (items, unavailable) = timeline::frames(root, frame_set, sources, state);
    if let Some(f) = items.into_iter().find(|f| f.id == frame) {
        return Ok(f);
    }
    Err(unavailable.into_iter().find(|(k, _)| k == frame).map(|(_, why)| why)
        .unwrap_or_else(|| format!("Frame {} is unavailable in this timeline.", if frame.is_empty() { "(unspecified)" } else { frame })))
}

/// A frame's picture as the timeline shows it, with what saving changes to it must still match.
pub struct Artwork {
    pub frame: Frame,
    pub image: Rgba,
    /// sha256 of the processed frame underneath.
    pub source_digest: String,
    /// sha256 of the source and the shown picture together: changes only when either does.
    pub fingerprint: String,
}

fn pixel_snapshot(root: &Path, frame_set: &Path, source: &Path, edit: &Value) -> Result<(Rgba, String, String), String> {
    let source_bytes = std::fs::read(source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
    let source_digest = sha256_hex(&source_bytes);
    let replacement = edit.get("replacement");
    let active = active_path(root, frame_set, replacement, &source_digest);
    let data = match &active {
        Some(p) => std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?,
        None => source_bytes,
    };
    let image_digest = if active.is_some() { sha256_hex(&data) } else { source_digest.clone() };
    if active.is_some() && replacement.and_then(|r| r["digest"].as_str()) != Some(image_digest.as_str()) {
        return Err(STALE_PIXELS.into());
    }
    let pair: Vec<u8> = [source_digest.as_str(), image_digest.as_str()].concat().as_bytes().chunks(2)
        .map(|h| u8::from_str_radix(std::str::from_utf8(h).expect("hex"), 16).expect("hex")).collect();
    let image = decode_rgba(&data).map_err(|e| format!("cannot read the frame's picture: {e}"))?;
    Ok((image, source_digest, sha256_hex(&pair)))
}

/// Python's `frame_artwork`: a frame's shown picture, its source digest and fingerprint.
pub fn frame_artwork(root: &Path, frame_set: &Path, frame: &str) -> Result<Artwork, String> {
    let state = timeline::state(&state_path(root, frame_set))?;
    let selected = selected_frame(root, frame_set, &colour_frames(&frame_set.join("frames")), &state, frame)?;
    let edit = state["frames"].get(frame).cloned().unwrap_or(json!({}));
    let (image, source_digest, fingerprint) = pixel_snapshot(root, frame_set, &selected.source, &edit)?;
    Ok(Artwork { frame: selected, image, source_digest, fingerprint })
}

/// Python's `describe_pixels` without the base64: the picture to edit, the fingerprint a paint save
/// must carry, the job palette, and the frame as the pipeline made it (for the Restore brush) when it
/// has the same size.
pub struct Pixels {
    pub image: Rgba,
    pub fingerprint: String,
    pub palette: Vec<Value>,
    pub source: Option<Rgba>,
}

pub fn describe_pixels(root: &Path, frame_set: &Path, frame: &str) -> Result<Pixels, String> {
    let art = frame_artwork(root, frame_set, frame)?;
    let palette_file = root.join("04_pixel").join("palette.json");
    let palette = match std::fs::read_to_string(&palette_file) {
        Ok(text) => serde_json::from_str::<Value>(&text).map_err(|e| format!("{} is not JSON: {e}", palette_file.display()))?
            .get("colours").and_then(Value::as_array).cloned().unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let source = std::fs::read(&art.frame.source).ok().and_then(|b| decode_rgba(&b).ok())
        .filter(|s| (s.w, s.h) == (art.image.w, art.image.h));
    Ok(Pixels { image: art.image, fingerprint: art.fingerprint, palette, source })
}

// ---- the edits ----

fn object_mut<'a>(state: &'a mut Value, key: &str, empty: Value) -> Result<&'a mut Value, String> {
    let map = state.as_object_mut().expect("the state is an object");
    let slot = map.entry(key).or_insert(empty);
    if slot.is_null() {
        return Err(format!("This timeline's {key} record is unreadable."));
    }
    Ok(slot)
}

fn set(state: &mut Value, key: &str, value: Value) {
    state.as_object_mut().expect("the state is an object").insert(key.into(), value);
}

fn drop_key(map: &mut Value, key: &str) {
    if let Some(m) = map.as_object_mut() {
        m.shift_remove(key);
    }
}

fn checkpoint(state: &Value) -> Value {
    match state.get("removed").filter(|r| truthy(r)) {
        Some(removed) => json!({"order": state.get("order").cloned().unwrap_or(Value::Null), "removed": removed}),
        None => state.get("order").cloned().unwrap_or(Value::Null),
    }
}

/// A JSON whole number as Python's `type(v) is int` sees it (not a bool, not a float).
fn whole(v: &Value) -> Option<i64> {
    v.as_i64().filter(|_| v.is_i64() || v.is_u64())
}

#[allow(clippy::too_many_arguments)]
fn edit_order(root: &Path, frame_set: &Path, state: &mut Value, sources: &[PathBuf], frame: &str, operation: &str, value: &Value, png: Option<&[u8]>) -> Result<Value, String> {
    if operation == "undo" || operation == "redo" {
        if !state.get(operation).is_some_and(truthy) {
            return Err(format!("There is no frame order change to {operation}."));
        }
        let other = if operation == "undo" { "redo" } else { "undo" };
        let saved = checkpoint(state);
        object_mut(state, other, json!([]))?.as_array_mut().ok_or("This timeline's order history is unreadable.")?.push(saved);
        let back = state[operation].as_array_mut().ok_or("This timeline's order history is unreadable.")?.pop().expect("not empty");
        match back {
            // Older timelines saved just the order list, without any hidden frame IDs.
            Value::Object(fields) => {
                for (k, v) in fields {
                    set(state, &k, v);
                }
            }
            order => {
                set(state, "order", order);
                drop_key(state, "removed");
            }
        }
        return Ok(Value::Null);
    }

    let mut order = order(sources, state);
    let (items, unavailable) = timeline::frames(root, frame_set, sources, state);
    let mut visible: Vec<String> = items.iter().map(|f| f.id.clone()).collect();
    let is_unavailable = unavailable.iter().any(|(k, _)| k == frame);
    if !visible.iter().any(|v| v == frame) && !(operation == "remove" && is_unavailable) {
        return Err("Choose a frame in this timeline.".into());
    }
    let saved = checkpoint(state);
    object_mut(state, "undo", json!([]))?.as_array_mut().ok_or("This timeline's order history is unreadable.")?.push(saved);
    set(state, "redo", json!([]));
    if operation == "remove" {
        let shown = visible.iter().position(|v| v == frame);
        if shown.is_some() && visible.len() == 1 {
            return Err("Cannot remove the last available frame in this timeline.".into());
        }
        let mut removed: Vec<Value> = state.get("removed").filter(|r| truthy(r)).and_then(Value::as_array).cloned().unwrap_or_default();
        removed.push(json!(frame));
        set(state, "removed", Value::Array(removed));
        let Some(position) = shown else { return Ok(Value::Null) };
        visible.remove(position);
        return Ok(json!(visible[position.min(visible.len() - 1)]));
    }

    if matches!(operation, "duplicate" | "insert" | "insert_blank") && visible.len() + unavailable.len() >= 65_535 {
        return Err("This frame set is already at the Aseprite frame limit.".into());
    }
    let at = order.iter().position(|k| k == frame).expect("a shown frame is in the order") + 1;
    if operation == "insert" || operation == "insert_blank" {
        let source = &items[visible.iter().position(|v| v == frame).expect("shown")].source;
        let picture = if operation == "insert" {
            png_for(png.ok_or("Choose a PNG no larger than 32 MiB.")?, source)?
        } else {
            let (w, h) = source_size(source)?;
            encode_png(&Rgba { w: w as usize, h: h as usize, px: vec![0; w as usize * h as usize * 4] })
        };
        let count = object_mut(state, "insertions", json!({}))?.as_object().map_or(0, Map::len);
        let new_id = format!("insert-{}", count + 1);
        let stored = store_png(root, frame_set, &picture)?;
        object_mut(state, "insertions", json!({}))?.as_object_mut().ok_or("This timeline's insertions are unreadable.")?.insert(new_id.clone(), json!(stored));
        order.insert(at, new_id.clone());
        set(state, "order", json!(order));
        return Ok(json!(new_id));
    }

    if operation == "duplicate" {
        let copies = object_mut(state, "copies", json!({}))?.as_object_mut().ok_or("This timeline's copies are unreadable.")?;
        let new_id = format!("copy-{}", copies.len() + 1);
        let of = copies.get(frame).cloned().unwrap_or_else(|| json!(frame));
        copies.insert(new_id.clone(), of);
        order.insert(at, new_id.clone());
        if let Some(Value::Object(edit)) = state["frames"].get(frame) {
            let mut edit = edit.clone();
            edit.shift_remove("pose_markers");
            if !edit.is_empty() {
                state["frames"].as_object_mut().expect("frames").insert(new_id.clone(), Value::Object(edit));
            }
        }
        set(state, "order", json!(order));
        return Ok(json!(new_id));
    }

    // move
    let to = whole(value).filter(|v| *v >= 0 && (*v as usize) < visible.len() && visible[*v as usize] != frame)
        .ok_or("Choose a different frame position within this timeline.")? as usize;
    let from = visible.iter().position(|v| v == frame).expect("shown");
    visible.remove(from);
    visible.insert(to, frame.to_string());
    // Hidden or unavailable frames retain their saved positions if they return later.
    let mut moved = visible.iter();
    let new_order: Vec<String> = order.iter().map(|k| if visible.contains(k) { moved.next().expect("as many").clone() } else { k.clone() }).collect();
    set(state, "order", json!(new_order));
    Ok(json!(frame))
}

fn select_replacement(root: &Path, frame_set: &Path, source: &Path, history: &[Value], operation: &str, value: &Value, png: Option<&[u8]>) -> Result<Value, String> {
    let source_digest = digest(source)?;
    let stored = if operation == "activate" {
        let n = whole(value).filter(|n| (1..=history.len() as i64).contains(n)).ok_or("Choose a saved replacement version for this frame.")?;
        let d = history[n as usize - 1]["digest"].clone();
        let missing = || "The saved replacement PNG is missing or has changed.".to_string();
        let path = replacement_path(root, frame_set, &d).filter(|p| p.is_file()).ok_or_else(missing)?;
        if hex_sha256(&path).as_deref() != d.as_str() {
            return Err(missing());
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let reader = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().map_err(|e| format!("cannot identify image file {}: {e}", path.display()))?;
        check_png(reader.info(), source)?;
        d
    } else {
        json!(store_png(root, frame_set, &png_for(png.ok_or("Choose a PNG no larger than 32 MiB.")?, source)?)?)
    };
    if digest(source)? != source_digest {
        return Err("The processed frame changed during the save. Open it and try again.".into());
    }
    Ok(json!({"digest": stored, "source": source_digest}))
}

fn paint(root: &Path, frame_set: &Path, source: &Path, edit: &Value, patch: &Value) -> Result<Option<Value>, String> {
    let Some(given) = patch.get("fingerprint").and_then(Value::as_str) else { return Err("Load the frame fingerprint before saving pixels.".into()) };
    let (mut image, source_digest, fingerprint) = pixel_snapshot(root, frame_set, source, edit)?;
    if given != fingerprint {
        return Err(STALE_PIXELS.into());
    }
    let changes = patch.get("pixels").and_then(Value::as_array).filter(|c| !c.is_empty() && c.len() <= image.w * image.h)
        .ok_or("Provide one change per edited pixel.")?;
    let mut seen = std::collections::HashSet::new();
    let mut changed = false;
    for row in changes {
        let numbers: Vec<i64> = row.as_array().filter(|r| r.len() == 6).map(|r| r.iter().filter_map(whole).collect()).unwrap_or_default();
        if numbers.len() != 6 {
            return Err("Each pixel must be six integers [x, y, r, g, b, a].".into());
        }
        let (x, y) = (numbers[0], numbers[1]);
        if !(0 <= x && (x as usize) < image.w && 0 <= y && (y as usize) < image.h && numbers[2..].iter().all(|n| (0..=255).contains(n))) {
            return Err("Each pixel must be inside the frame with RGBA channels from 0 to 255.".into());
        }
        if !seen.insert((x, y)) {
            return Err("Each pixel must appear only once in a save.".into());
        }
        let i = (y as usize * image.w + x as usize) * 4;
        let rgba: Vec<u8> = numbers[2..].iter().map(|n| *n as u8).collect();
        if image.px[i..i + 4] != rgba[..] {
            image.px[i..i + 4].copy_from_slice(&rgba);
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    let png = encode_png(&image);
    if digest(source)? != source_digest {
        return Err(STALE_PIXELS.into());
    }
    let stored = store_png(root, frame_set, &png)?;
    if digest(source)? != source_digest {
        return Err(STALE_PIXELS.into());
    }
    Ok(Some(json!({"digest": stored, "source": source_digest})))
}

#[allow(clippy::too_many_arguments)]
fn edit_frame(root: &Path, frame_set: &Path, state: &mut Value, sources: &[PathBuf], frame: &str, operation: &str, value: &Value, png: Option<&[u8]>, profiles_dir: &Path) -> Result<bool, String> {
    let source = selected_frame(root, frame_set, sources, state, frame)?.source;
    let mut edit = state["frames"].get(frame).cloned().filter(Value::is_object).unwrap_or(json!({}));
    let mut versions = history(&edit);
    match operation {
        "duration" => {
            if value.is_null() {
                drop_key(&mut edit, "duration_ms");
            } else {
                let ms = whole(value).filter(|v| (1..=MAX_DURATION_MS).contains(v))
                    .ok_or_else(|| format!("Frame duration must be a whole number from 1 to {MAX_DURATION_MS} ms."))?;
                edit["duration_ms"] = json!(ms);
            }
        }
        "restore" => drop_key(&mut edit, "replacement"),
        "pose" => {
            let given = value.as_array().filter(|l| l.iter().all(|m| m.as_str().is_some_and(|m| POSE_MARKER_TYPES.iter().any(|(k, _)| *k == m))))
                .ok_or("Choose a list of supported pose markers for this frame.")?;
            let markers: Vec<Value> = POSE_MARKER_TYPES.iter().filter(|(k, _)| given.iter().any(|m| m == k)).map(|(k, _)| json!(k)).collect();
            if Value::Array(markers.clone()) == edit.get("pose_markers").cloned().unwrap_or(json!([])) {
                return Ok(false);
            }
            if markers.is_empty() {
                drop_key(&mut edit, "pose_markers");
            } else {
                edit["pose_markers"] = Value::Array(markers);
            }
        }
        _ => {
            let active = match operation {
                "paint" => paint(root, frame_set, &source, &edit, value)?,
                "reprocess" | "reposition" => {
                    if !value.get("fingerprint").is_some_and(Value::is_string) {
                        return Err("Compare the candidate frame before applying it.".into());
                    }
                    let draft = if operation == "reprocess" {
                        crate::frame_repair::prepare(root, frame_set, frame, value.get("despill").unwrap_or(&json!("profile")), profiles_dir)?
                    } else {
                        crate::frame_repair::prepare_reposition(root, frame_set, frame, value.get("dx").unwrap_or(&json!(0)), value.get("dy").unwrap_or(&json!(0)),
                                                                value.get("reference").unwrap_or(&Value::Null), value.get("axes").unwrap_or(&json!("vertical")))?
                    };
                    if value["fingerprint"].as_str() != Some(draft.fingerprint.as_str()) {
                        return Err(crate::frame_repair::STALE.into());
                    }
                    if draft.changed_pixels() == 0 {
                        return Ok(false);
                    }
                    draft.require_current_inputs()?;
                    let stored = store_png(root, frame_set, &draft.candidate)?;
                    draft.require_current_inputs()?;
                    Some(json!({"digest": stored, "source": draft.source_digest}))
                }
                _ => Some(select_replacement(root, frame_set, &source, &versions, operation, value, png)?),
            };
            let Some(active) = active else { return Ok(false) };
            edit["replacement"] = active.clone();
            if !versions.contains(&active) {
                versions.push(active);
            }
        }
    }
    if !versions.is_empty() {
        edit["history"] = Value::Array(versions);
    }
    let edits = state["frames"].as_object_mut().expect("frames");
    if edit.as_object().is_some_and(|e| !e.is_empty()) {
        edits.insert(frame.to_string(), edit);
    } else {
        edits.shift_remove(frame);
    }
    Ok(true)
}

fn edit_playback(root: &Path, frame_set: &Path, state: &mut Value, sources: &[PathBuf], value: &Value) -> Result<(), String> {
    let mode = value.get("mode").and_then(Value::as_str).filter(|m| PLAYBACK_MODES.contains(m)).filter(|_| value.is_object())
        .ok_or("Playback mode must be source, loop, or once.")?;
    let (first, last) = (value.get("start_frame").unwrap_or(&Value::Null), value.get("end_frame").unwrap_or(&Value::Null));
    if (!first.is_null() || !last.is_null()) && !(first.is_string() && last.is_string()) {
        return Err("Choose both playback range endpoints, or clear both.".into());
    }
    if sources.is_empty() {
        return Err("Pixelize the action before saving playback settings.".into());
    }
    let mut settings = json!({"mode": mode});
    if !first.is_null() {
        settings["start_frame"] = first.clone();
        settings["end_frame"] = last.clone();
    }
    let items = timeline::frames(root, frame_set, sources, state).0;
    if let Some(e) = timeline::playback(root, frame_set, &items, &settings, None)?.error {
        return Err(e);
    }
    if first.is_null() && mode == "source" {
        drop_key(state, "playback");
    } else {
        set(state, "playback", settings);
    }
    Ok(())
}

/// A tag ID as Python's `uuid4().hex`.
fn new_tag_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn edit_tag(root: &Path, frame_set: &Path, state: &mut Value, sources: &[PathBuf], tag_id: &Value, operation: &str, value: &Value) -> Result<Value, String> {
    let mut tags: Vec<Value> = state.get("tags").and_then(Value::as_array).cloned().unwrap_or_default();
    let index = tags.iter().position(|t| &t["id"] == tag_id);
    if (!tag_id.is_null() || operation == "remove_tag") && index.is_none() {
        return Err("Choose an existing animation tag.".into());
    }
    if operation == "remove_tag" {
        tags.remove(index.expect("checked"));
        if tags.is_empty() {
            drop_key(state, "tags");
        } else {
            set(state, "tags", Value::Array(tags));
        }
        return Ok(Value::Null);
    }
    let Some(raw) = value.get("name").and_then(Value::as_str).filter(|_| value.is_object()) else { return Err("Enter a name for the animation tag.".into()) };
    let name = icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(raw.trim_matches(pyunicode::is_space)).into_owned();
    if name.is_empty() || !pyunicode::is_printable(&name) || name.contains('[') || name.contains(']') {
        return Err("Enter a printable animation tag name without square brackets.".into());
    }
    let rel: Vec<String> = frame_set.strip_prefix(root.join("04_pixel")).map_err(|_| "The frame set must be inside this job.")?
        .components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    let (facing, action) = (&rel[0], &rel[1]);
    if format!("{action}_{facing} [{name}]").len() > 65_535 {
        return Err("The exported animation tag name exceeds the Aseprite file format limit.".into());
    }
    let folded = pyunicode::casefold(&name);
    if tags.iter().any(|t| t["name"].as_str().is_some_and(|n| pyunicode::casefold(n) == folded) && &t["id"] != tag_id) {
        return Err("An animation tag with that name already exists in this frame set.".into());
    }
    let (first, last, looped) = (value.get("start_frame").unwrap_or(&Value::Null), value.get("end_frame").unwrap_or(&Value::Null), value.get("loop").unwrap_or(&Value::Null));
    if !first.is_string() || !last.is_string() || !looped.is_boolean() {
        return Err("Choose both tag endpoints and whether the tag loops.".into());
    }
    let items = timeline::frames(root, frame_set, sources, state).0;
    timeline::range_positions(&items, first, last)?;
    let id = if tag_id.is_null() { json!(new_tag_id()) } else { tag_id.clone() };
    let tag = json!({"id": id, "name": name, "start_frame": first, "end_frame": last, "loop": looped});
    match index {
        None => {
            // One slot remains for the ordinary Aseprite animation tag.
            if tags.len() >= 65_534 {
                return Err("This clip is already at the Aseprite tag limit.".into());
            }
            tags.push(tag);
        }
        Some(i) => tags[i] = tag,
    }
    set(state, "tags", Value::Array(tags));
    Ok(id)
}

/// What a timeline save selects afterwards, as the UI wants it.
pub fn selected_result(operation: &str, selected: &Value) -> Map<String, Value> {
    if TAG_OPERATIONS.contains(&operation) {
        return Map::from_iter([("selected_frame".into(), Value::Null), ("selected_tag".into(), selected.clone())]);
    }
    Map::from_iter([("selected_frame".into(), selected.clone())])
}

/// One timeline edit (Python's `timeline.update`). `target` is the frame ID, or the tag ID for tag
/// operations; `value` what the operation needs; `png` the picture for `replace` and `insert`. Returns
/// what to select next. Writes timeline.json and refreshes the manifest only when something changed.
pub fn update(root: &Path, frame_set: &Path, target: &Value, operation: &str, value: &Value, png: Option<&[u8]>, profiles_dir: &Path) -> Result<Value, String> {
    if !(ORDER_OPERATIONS.contains(&operation) || TAG_OPERATIONS.contains(&operation) || OTHER_OPERATIONS.contains(&operation)) {
        return Err("Unknown timeline operation.".into());
    }
    let frame = target.as_str().unwrap_or("");
    if !(TAG_OPERATIONS.contains(&operation) || matches!(operation, "undo" | "redo" | "playback")) && !(target.is_string() && frame_id_shape(frame)) {
        return Err("Choose a frame ID from this timeline.".into());
    }
    let folder = edit_directory(root, frame_set);
    std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let record = folder.join("timeline.json");
    let _held = lock(&folder)?;
    let mut state = timeline::state(&record)?;
    let sources = colour_frames(&frame_set.join("frames"));
    let mut selected = target.clone();
    if ORDER_OPERATIONS.contains(&operation) {
        selected = edit_order(root, frame_set, &mut state, &sources, frame, operation, value, png)?;
    } else if TAG_OPERATIONS.contains(&operation) {
        selected = edit_tag(root, frame_set, &mut state, &sources, target, operation, value)?;
    } else if operation == "playback" {
        edit_playback(root, frame_set, &mut state, &sources, value)?;
    } else if !edit_frame(root, frame_set, &mut state, &sources, frame, operation, value, png, profiles_dir)? {
        return Ok(selected);
    }
    sw_job::write::replace(&record, &sw_job::pyjson::dumps(&state, Some(2)))?;
    crate::manifest::refresh(root, profiles_dir);
    Ok(selected)
}

// ---- the view ----

pub fn action_fps(base_fps: i64, frame_set: &str) -> i64 {
    let count: i64 = frame_set.trim_end_matches('f').parse().unwrap_or(0);
    if count <= 12 { base_fps } else { base_fps * count / 12 }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn history_view(root: &Path, frame_set: &Path, frame: &Frame, edit: &Value) -> Result<Vec<Value>, String> {
    let versions = history(edit);
    if versions.is_empty() {
        return Ok(vec![]);
    }
    let source_digest = digest(&frame.source)?;
    Ok(versions.iter().enumerate().map(|(i, v)| {
        let path = replacement_path(root, frame_set, &v["digest"]).filter(|p| p.is_file());
        json!({"version": i + 1, "image": path.as_ref().map(|p| rel(root, p)), "available": path.is_some(),
               "same_source": v["source"].as_str() == Some(source_digest.as_str()),
               "active": frame.replaced() && Some(v) == edit.get("replacement")})
    }).collect())
}

/// Python's `qa_needs_review`: the QA report was made for another version of this timeline.
pub fn qa_needs_review(report: &Value, clip: &timeline::Clip) -> bool {
    let or = |k: &str, empty: Value| report.get(k).filter(|v| truthy(v)).cloned().unwrap_or(empty);
    clip.error().is_some()
        || or("timeline_replacements", json!({})) != Value::Object(timeline::alternate_images(&clip.items))
        || or("timeline_order", json!([])) != json!(clip.order())
        || or("timeline_playback", json!({})) != Value::Object(clip.playback.signature())
        || or("timeline_tags", json!([])) != Value::Array(clip.describe_tags())
}

/// Python's `timeline.describe`: everything the timeline screen shows. Image paths are job-relative.
pub fn describe(root: &Path, frame_set: &Path, base_fps: i64) -> Result<Value, String> {
    let state = timeline::state(&state_path(root, frame_set))?;
    let clip = timeline::read_clip(root, frame_set)?;
    if clip.items.is_empty() && clip.unavailable.is_empty() {
        return Err("Pixelize the action to open its timeline.".into());
    }
    let parts: Vec<String> = rel(&root.join("04_pixel"), frame_set).split('/').map(str::to_string).collect();
    let (facing, action, set_name) = (&parts[0], &parts[1], &parts[2]);
    let report_path = root.join("05_qa").join(facing).join(action).join(set_name).join("report.json");
    let report = match std::fs::read_to_string(&report_path) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{} is not JSON: {e}", report_path.display()))?,
        Err(_) => json!({}),
    };
    let default_ms = (1000.0 / action_fps(base_fps, set_name) as f64).round_ties_even() as i64;
    let first = clip.items.first().map(|f| f.source.clone()).or_else(|| clip.sources.first().cloned());
    let cell = first.and_then(|p| timeline::png_size(&p)).map(|(w, h)| json!([w, h])).unwrap_or(Value::Null);
    let pb = &clip.playback;
    let frames = clip.items.iter().map(|f| {
        let edit = state["frames"].get(&f.id).cloned().unwrap_or(json!({}));
        Ok(json!({"id": f.id, "name": f.source_id(), "image": rel(root, &f.image), "inserted": f.inserted(),
                  "pose_markers": f.pose_markers, "duration_ms": f.duration_ms.unwrap_or(default_ms), "timing_edited": f.duration_ms.is_some(),
                  "replaced": f.replaced(), "conflict": f.conflict, "history": history_view(root, frame_set, f, &edit)?}))
    }).collect::<Result<Vec<Value>, String>>()?;
    Ok(json!({
        "facing": facing, "action": action, "frame_set": set_name, "cell": cell, "loop": pb.looped,
        "playback": {"mode": pb.mode, "loop": pb.looped, "start": pb.start, "end": pb.end, "start_frame": pb.start_frame,
                     "end_frame": pb.end_frame, "error": pb.error},
        "tags": clip.describe_tags(),
        "pose_marker_types": Map::from_iter(POSE_MARKER_TYPES.iter().map(|(k, v)| (k.to_string(), json!(v)))),
        "default_ms": default_ms, "max_duration_ms": MAX_DURATION_MS, "max_image_bytes": MAX_IMAGE_BYTES,
        "qa_needs_review": qa_needs_review(&report, &clip),
        "unavailable": Map::from_iter(clip.unavailable.iter().map(|(k, v)| (k.clone(), json!(v)))),
        "can_undo": state.get("undo").is_some_and(truthy), "can_redo": state.get("redo").is_some_and(truthy),
        "frames": frames,
    }))
}
