//! The game profile, as far as generation reads it (port of `core/profile.py`).

use std::path::Path;

use serde_json::Value;

pub const PROJECTIONS: [&str; 3] = ["side", "topdown_34", "iso_2to1"];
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
}

impl Default for Profile {
    fn default() -> Profile {
        Profile { name: "default".into(), projection: "side".into(), cell_size: 64, sprite_height_px: 48, light_dir: "top_left".into(), directions: 8, mirror_allowed: true }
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
    };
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
