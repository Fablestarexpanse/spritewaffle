//! Reading an animation's timeline: the processed frames of one set with the person's non-destructive
//! edits applied (order, removed frames, copies, inserted and replaced pictures, durations, pose markers,
//! the playback range and animation tags). Port of the read half of `core/timeline.py`; the edits are in
//! `timeline_edit`.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::clip::hex_sha256;

#[derive(Clone, Debug)]
pub struct Frame {
    pub id: String,
    pub source: PathBuf,
    pub image: PathBuf,
    pub duration_ms: Option<i64>,
    pub conflict: bool,
    pub insertion_id: Option<String>,
    pub pose_markers: Vec<String>,
}

impl Frame {
    pub fn replaced(&self) -> bool {
        self.image != self.source
    }

    pub fn inserted(&self) -> bool {
        self.insertion_id.is_some()
    }

    pub fn source_id(&self) -> String {
        self.insertion_id.clone().unwrap_or_else(|| name(&self.source))
    }
}

#[derive(Clone, Debug)]
pub struct Playback {
    pub mode: String,
    pub looped: bool,
    pub start: i64,
    pub end: i64,
    pub start_frame: Option<String>,
    pub end_frame: Option<String>,
    pub error: Option<String>,
}

impl Playback {
    pub fn frame_range(&self) -> Option<(usize, usize)> {
        (self.start_frame.is_some() && self.error.is_none()).then(|| (self.start as usize, self.end as usize))
    }

    /// The saved playback, empty when it is the plain default.
    pub fn signature(&self) -> Map<String, Value> {
        if self.mode == "source" && self.start_frame.is_none() {
            return Map::new();
        }
        json!({"mode": self.mode, "loop": self.looped, "start": self.start, "end": self.end,
               "start_frame": self.start_frame, "end_frame": self.end_frame, "error": self.error})
            .as_object().cloned().unwrap_or_default()
    }
}

#[derive(Clone, Debug)]
pub struct Tag {
    pub id: Value,
    pub name: String,
    pub start_frame: Value,
    pub end_frame: Value,
    pub looped: Value,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub items: Vec<Frame>,
    pub sources: Vec<PathBuf>,
    pub playback: Playback,
    /// Inserted frames whose saved picture is gone or changed, in timeline order, with why.
    pub unavailable: Vec<(String, String)>,
    pub tags: Vec<Tag>,
}

pub(crate) fn name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub(crate) fn stem(p: &Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Python's `repr` of a string, as the messages quote names.
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => { out.push('\\'); out.push(c) }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

impl Clip {
    /// The timeline's frame IDs, when they differ from the plain numbered frames.
    pub fn order(&self) -> Vec<String> {
        let order: Vec<String> = self.items.iter().map(|f| f.id.clone()).collect();
        if order == self.sources.iter().map(|p| name(p)).collect::<Vec<_>>() { vec![] } else { order }
    }

    pub fn error(&self) -> Option<String> {
        if !self.unavailable.is_empty() {
            return Some(format!("Restore or remove unavailable inserted frames: {}.", self.unavailable.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")));
        }
        if let Some(e) = &self.playback.error {
            return Some(e.clone());
        }
        self.tags.iter().find_map(|t| t.error.as_ref().map(|e| format!("Repair or remove animation tag {}. {e}", py_repr(&t.name))))
    }

    pub fn describe_tags(&self) -> Vec<Value> {
        self.tags.iter().map(|t| json!({"id": t.id, "name": t.name, "start_frame": t.start_frame, "end_frame": t.end_frame,
                                         "loop": t.looped, "start": t.start, "end": t.end, "error": t.error})).collect()
    }

    pub fn require_valid(&self) -> Result<(), String> {
        self.error().map_or(Ok(()), Err)
    }
}

/// `000.png`, `001.png`... in a set's `frames/` folder (the colour frames, not `_depth` / `_normal` maps).
pub fn colour_frames(folder: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder).map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
    out.retain(|p| {
        let n = name(p);
        n.len() == 7 && n.ends_with(".png") && n[..3].chars().all(|c| c.is_ascii_digit())
    });
    out.sort();
    out
}

pub(crate) fn edit_directory(root: &Path, frame_set: &Path) -> PathBuf {
    root.join("edits").join("animations").join(frame_set.strip_prefix(root.join("04_pixel")).unwrap_or(frame_set))
}

pub(crate) fn replacement_path(root: &Path, frame_set: &Path, digest: &Value) -> Option<PathBuf> {
    let d = digest.as_str()?;
    (d.len() == 64 && d.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))).then(|| edit_directory(root, frame_set).join("replacements").join(format!("{d}.png")))
}

pub(crate) fn state(path: &Path) -> Result<Value, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({"version": 1, "frames": {}})),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let record: Value = serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", path.display()))?;
    if record["version"] != 1 || !record["frames"].is_object() {
        return Err("This timeline uses an unsupported edit format.".into());
    }
    Ok(record)
}

pub(crate) fn png_size(path: &Path) -> Option<(u32, u32)> {
    let file = std::fs::File::open(path).ok()?;
    let reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().ok()?;
    Some((reader.info().width, reader.info().height))
}

fn insertion_path(root: &Path, frame_set: &Path, digest: &Value, size: Option<(u32, u32)>) -> Result<PathBuf, String> {
    let Some(path) = replacement_path(root, frame_set, digest).filter(|p| p.is_file()) else { return Err("Saved PNG is missing.".into()) };
    if hex_sha256(&path).as_ref() != digest.as_str().map(str::to_string).as_ref() {
        return Err("Saved PNG has changed.".into());
    }
    let got = png_size(&path).ok_or("Saved PNG cannot be read.")?;
    if let Some((w, h)) = size.filter(|s| *s != got) {
        return Err(format!("Saved PNG no longer fits the {w} × {h} cell."));
    }
    Ok(path)
}

pub(crate) fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|l| l.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

pub(crate) fn frames(root: &Path, frame_set: &Path, sources: &[PathBuf], state: &Value) -> (Vec<Frame>, Vec<(String, String)>) {
    let copies = state["copies"].as_object().cloned().unwrap_or_default();
    let removed = strings(&state["removed"]);
    let insertions = state["insertions"].as_object().cloned().unwrap_or_default();
    let mut order = strings(&state["order"]);
    for p in sources {
        if !order.contains(&name(p)) {
            order.push(name(p));
        }
    }
    let mut imports: Vec<(String, Result<PathBuf, String>)> = Vec::new();
    let mut size = None;
    let (mut result, mut unavailable) = (Vec::new(), Vec::new());
    for frame_id in order {
        if removed.contains(&frame_id) {
            continue;
        }
        let source_id = copies.get(&frame_id).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| frame_id.clone());
        let insertion_id = insertions.contains_key(&source_id).then(|| source_id.clone());
        let source = if let Some(ins) = &insertion_id {
            if imports.is_empty() {
                size = sources.first().and_then(|p| png_size(p));
            }
            if !imports.iter().any(|(k, _)| k == ins) {
                imports.push((ins.clone(), insertion_path(root, frame_set, &insertions[ins], size)));
            }
            match &imports.iter().find(|(k, _)| k == ins).expect("just added").1 {
                Ok(p) => Some(p.clone()),
                Err(e) => {
                    unavailable.push((frame_id, e.clone()));
                    continue;
                }
            }
        } else {
            sources.iter().find(|p| name(p) == source_id).cloned()
        };
        let Some(source) = source else { continue };
        let edit = state["frames"].get(&frame_id).cloned().unwrap_or(json!({}));
        let replacement = edit.get("replacement").filter(|r| !r.is_null() && r != &&json!({}) && r != &&json!(false));
        let active = replacement.and_then(|r| {
            if r["source"].as_str() != hex_sha256(&source).as_deref() {
                return None;
            }
            replacement_path(root, frame_set, &r["digest"]).filter(|p| p.is_file() && hex_sha256(p).as_deref() == r["digest"].as_str())
        });
        result.push(Frame {
            id: frame_id,
            image: active.clone().unwrap_or_else(|| source.clone()),
            source,
            duration_ms: edit.get("duration_ms").and_then(Value::as_i64),
            conflict: replacement.is_some() && active.is_none(),
            insertion_id,
            pose_markers: strings(&edit["pose_markers"]),
        });
    }
    (result, unavailable)
}

pub(crate) fn range_positions(items: &[Frame], first: &Value, last: &Value) -> Result<(usize, usize), String> {
    let at = |v: &Value| v.as_str().and_then(|id| items.iter().position(|f| f.id == id));
    let (Some(s), Some(e)) = (at(first), at(last)) else { return Err("A range endpoint is missing. Choose available first and last frames.".into()) };
    if s > e {
        return Err("The range start must be before or at the end. Adjust the range or undo the move.".into());
    }
    Ok((s, e))
}

pub(crate) fn playback(root: &Path, frame_set: &Path, items: &[Frame], settings: &Value, source_loop: Option<bool>) -> Result<Playback, String> {
    let mode = settings.get("mode").and_then(Value::as_str).unwrap_or("source").to_string();
    let looped = if mode != "source" {
        mode == "loop"
    } else if let Some(given) = source_loop {
        given
    } else {
        let rel: Vec<String> = frame_set.strip_prefix(root.join("04_pixel")).map_err(|_| "the frame set is not inside 04_pixel")?
            .components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let report = root.join("03_actions").join(&rel[0]).join(&rel[1]).join("selection_report.json");
        if report.is_file() {
            let r: Value = serde_json::from_str(&std::fs::read_to_string(&report).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            match r.get("loop") {
                None => true,
                Some(v) => truthy(v),
            }
        } else {
            true
        }
    };
    let (first, last) = (settings.get("start_frame").cloned().unwrap_or(Value::Null), settings.get("end_frame").cloned().unwrap_or(Value::Null));
    let n = items.len() as i64;
    if first.is_null() && last.is_null() {
        return Ok(Playback { mode, looped, start: 0, end: n - 1, start_frame: None, end_frame: None, error: None });
    }
    let (sf, ef) = (first.as_str().map(str::to_string), last.as_str().map(str::to_string));
    Ok(match range_positions(items, &first, &last) {
        Ok((s, e)) => Playback { mode, looped, start: s as i64, end: e as i64, start_frame: sf, end_frame: ef, error: None },
        Err(e) => Playback { mode, looped, start: 0, end: n - 1, start_frame: sf, end_frame: ef, error: Some(format!("Playback needs repair. {e}")) },
    })
}

/// Python's truth of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The effective frames, playback and tags of one set, from one reading of its timeline.
pub fn read_clip(root: &Path, frame_set: &Path) -> Result<Clip, String> {
    read_clip_from(root, frame_set, None)
}

/// `read_clip` with the source clip's loop given (the manifest passes what selection_report.json says).
pub fn read_clip_from(root: &Path, frame_set: &Path, source_loop: Option<bool>) -> Result<Clip, String> {
    let state = state(&edit_directory(root, frame_set).join("timeline.json"))?;
    let sources = colour_frames(&frame_set.join("frames"));
    let (items, unavailable) = frames(root, frame_set, &sources, &state);
    let playback = playback(root, frame_set, &items, state.get("playback").unwrap_or(&json!({})), source_loop)?;
    let tags = state["tags"].as_array().cloned().unwrap_or_default().iter().map(|t| {
        let (start, end, error) = match range_positions(&items, &t["start_frame"], &t["end_frame"]) {
            Ok((s, e)) => (Some(s), Some(e), None),
            Err(e) => (None, None, Some(e)),
        };
        Tag { id: t["id"].clone(), name: t["name"].as_str().unwrap_or_default().to_string(), start_frame: t["start_frame"].clone(),
              end_frame: t["end_frame"].clone(), looped: t["loop"].clone(), start, end, error }
    }).collect();
    Ok(Clip { items, sources, playback, unavailable, tags })
}

/// Frames showing a replaced or inserted picture: frame ID → the picture's name (its digest).
pub fn alternate_images(items: &[Frame]) -> Map<String, Value> {
    items.iter().filter(|f| f.replaced() || f.inserted()).map(|f| (f.id.clone(), json!(stem(&f.image)))).collect()
}
