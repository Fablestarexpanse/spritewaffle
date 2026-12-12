//! The game profile, as far as generation reads it (port of `core/profile.py`).

use std::path::Path;

use serde_json::Value;

pub const PROJECTIONS: [&str; 3] = ["side", "topdown_34", "iso_2to1"];
pub const OUTLINES: [&str; 3] = ["none", "dark_1px", "selout"];
/// Standard sizes: name -> (cell, sprite height). Read-only; a saved `profiles/<name>.json` wins.
pub const STANDARD: [(&str, (i64, i64)); 7] = [("std-16", (24, 16)), ("std-24", (32, 24)), ("std-32", (48, 32)), ("default", (64, 48)),
    ("std-64", (96, 64)), ("std-96", (128, 96)), ("std-128", (160, 128))];

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub projection: String,
    pub cell_size: i64,
    pub sprite_height_px: i64,
    pub light_dir: String,
    pub directions: i64,
    pub mirror_allowed: bool,
    /// A list of `#rrggbb`: the locked master palette. A number: how many colours to fit.
    pub palette: Value,
    /// none | dark_1px | selout
    pub outline: String,
    /// Manual grid (source px per art px).
    pub pixel_size: Option<i64>,
    /// all (default, Ronan 2026-11-20: video tints outlines green) | edge
    pub despill: String,
    pub fps_per_action: serde_json::Map<String, Value>,
}

impl Default for Profile {
    fn default() -> Profile {
        Profile { name: "default".into(), projection: "side".into(), cell_size: 64, sprite_height_px: 48, light_dir: "top_left".into(), directions: 8, mirror_allowed: true,
                  palette: Value::from(16), outline: "none".into(), pixel_size: None, despill: "all".into(),
                  fps_per_action: serde_json::json!({"idle": 8, "walk": 12, "run": 14, "attack": 12}).as_object().cloned().unwrap_or_default() }
    }
}

impl Profile {
    /// How many colours: the locked palette's length, or the number to fit.
    pub fn palette_size(&self) -> usize {
        match &self.palette {
            Value::Array(list) => list.len(),
            v => v.as_i64().unwrap_or(16) as usize,
        }
    }

    /// The locked master palette, when the profile has one.
    pub fn locked_palette(&self) -> Option<Vec<String>> {
        self.palette.as_array().map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
    }

    pub fn fps(&self, action: &str) -> i64 {
        self.fps_per_action.get(action).and_then(Value::as_i64).unwrap_or(12)
    }
}

fn load(path: &Path) -> Result<Profile, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let d: Value = serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", path.display()))?;
    let base = Profile::default();
    let text_of = |key: &str, default: &str| d.get(key).and_then(Value::as_str).unwrap_or(default).to_string();
    let p = Profile {
        name: text_of("name", ""),
        projection: text_of("projection", &base.projection),
        cell_size: d.get("cell_size").and_then(Value::as_i64).unwrap_or(base.cell_size),
        sprite_height_px: d.get("sprite_height_px").and_then(Value::as_i64).unwrap_or(base.sprite_height_px),
        light_dir: text_of("light_dir", &base.light_dir),
        directions: d.get("directions").and_then(Value::as_i64).unwrap_or(base.directions),
        mirror_allowed: d.get("mirror_allowed").and_then(Value::as_bool).unwrap_or(base.mirror_allowed),
        palette: d.get("palette").cloned().unwrap_or(base.palette),
        outline: text_of("outline", &base.outline),
        pixel_size: d.get("pixel_size").and_then(Value::as_i64),
        despill: text_of("despill", &base.despill),
        fps_per_action: d.get("fps_per_action").and_then(Value::as_object).cloned().unwrap_or(base.fps_per_action),
    };
    if !OUTLINES.contains(&p.outline.as_str()) {
        return Err(format!("outline must be one of {OUTLINES:?}"));
    }
    if ![4, 8].contains(&p.directions) {
        return Err("directions must be 4 or 8".into());
    }
    if !PROJECTIONS.contains(&p.projection.as_str()) {
        return Err(format!("projection must be one of {PROJECTIONS:?}"));
    }
    if !(8..=1024).contains(&p.cell_size) {
        return Err("cell size must be 8-1024 px".into());
    }
    if !(4..=p.cell_size - 2).contains(&p.sprite_height_px) {
        return Err(format!("sprite height must be 4 to {} px (cell size minus a 1 px margin top and bottom)", p.cell_size - 2));
    }
    match &p.palette {
        Value::Array(list) if list.iter().all(|c| c.as_str().is_some_and(|c| sw_pixel::color::hex_to_rgb(c).is_some())) => {}
        Value::Number(n) if n.as_i64().is_some_and(|n| (2..=256).contains(&n)) => {}
        Value::Array(_) => return Err("the profile's palette must be colours like #a1b2c3".into()),
        _ => return Err("palette size must be 2-256 colours".into()),
    }
    if p.fps_per_action.values().any(|v| !v.as_i64().is_some_and(|f| (1..=60).contains(&f))) {
        return Err("fps must be 1-60".into());
    }
    Ok(p)
}

/// A profile by name from `profiles_dir`, or by `.json` path; the default profile for `None`.
pub fn resolve(name: Option<&str>, profiles_dir: &Path) -> Result<Profile, String> {
    let name = name.filter(|n| !n.is_empty());
    let wanted = name.unwrap_or("default");
    if let Some((_, (cell, height))) = STANDARD.iter().find(|(n, _)| *n == wanted) {
        if name.is_none() || !profiles_dir.join(format!("{wanted}.json")).exists() {
            return Ok(Profile { name: wanted.into(), cell_size: *cell, sprite_height_px: *height, ..Profile::default() });
        }
    }
    let direct = Path::new(wanted);
    if direct.extension().is_some_and(|e| e == "json") && direct.exists() {
        return load(direct);
    }
    let saved = profiles_dir.join(format!("{wanted}.json"));
    if !saved.exists() {
        return Err(format!("no profile '{wanted}' (looked in {})", profiles_dir.display()));
    }
    load(&saved)
}
