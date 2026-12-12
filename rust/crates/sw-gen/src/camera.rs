//! The camera profile of a project and its assets (port of `core/camera.py`, reading side).
//! `<jobs>/project.json` holds the project's camera, `inputs.camera` an asset's own fields; without
//! either, the values the game profile already implies, and then prompts get no extra sentence.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_job::Job;

use crate::profile::{resolve, Profile};

pub const FIELDS: [&str; 8] = ["camera_elevation_degrees", "framing", "character_scale", "light_yaw", "light_elevation", "background_mode", "canvas_border_px", "style_notes"];
const BACKGROUNDS: [&str; 3] = ["green", "black", "transparent"];

fn elevation(projection: &str) -> f64 {
    match projection {
        "topdown_34" => 45.0,
        "iso_2to1" => 30.0,
        _ => 0.0,
    }
}

fn light(word: &str) -> (f64, f64) {
    match word {
        "top_right" => (315.0, 50.0),
        "top" => (0.0, 70.0),
        "front" => (0.0, 30.0),
        _ => (45.0, 50.0),
    }
}

/// The camera a game profile implies, in Python's field order.
pub fn implied(profile: &Profile) -> Map<String, Value> {
    let (yaw, elev) = light(&profile.light_dir);
    Map::from_iter([
        ("camera_elevation_degrees".to_string(), json!(elevation(&profile.projection))),
        ("framing".to_string(), json!(0.45)),
        ("character_scale".to_string(), json!(profile.sprite_height_px)),
        ("light_yaw".to_string(), json!(yaw)),
        ("light_elevation".to_string(), json!(elev)),
        ("background_mode".to_string(), json!("green")),
        ("canvas_border_px".to_string(), json!(2)),
        ("style_notes".to_string(), json!("")),
    ])
}

/// Only known fields; unknown keys are refused so typos don't silently do nothing.
fn clean(d: &Value) -> Result<Map<String, Value>, String> {
    let d = d.as_object().cloned().unwrap_or_default();
    let mut bad: Vec<&String> = d.keys().filter(|k| !FIELDS.contains(&k.as_str())).collect();
    if !bad.is_empty() {
        bad.sort();
        return Err(format!("unknown camera fields {bad:?}; known: {FIELDS:?}"));
    }
    Ok(d)
}

fn check(cam: &Map<String, Value>) -> Result<(), String> {
    let number = |key: &str| cam[key].as_f64().ok_or_else(|| format!("{key} must be a number"));
    let checks = [
        ((-10.0..=90.0).contains(&number("camera_elevation_degrees")?), "camera_elevation_degrees must be -10..90"),
        ((0.1..=0.9).contains(&number("framing")?), "framing must be 0.1..0.9"),
        ((4.0..=1024.0).contains(&number("character_scale")?.trunc()), "character_scale must be 4..1024 px"),
        ((0.0..=360.0).contains(&number("light_yaw")?), "light_yaw must be 0..360"),
        ((0.0..=90.0).contains(&number("light_elevation")?), "light_elevation must be 0..90"),
        (cam["background_mode"].as_str().is_some_and(|m| BACKGROUNDS.contains(&m)), "background_mode must be one of ('green', 'black', 'transparent')"),
        ((0.0..=64.0).contains(&number("canvas_border_px")?.trunc()), "canvas_border_px must be 0..64"),
        (cam["style_notes"].is_string(), "style_notes must be text"),
    ];
    match checks.iter().find(|(ok, _)| !ok) {
        Some((_, why)) => Err(why.to_string()),
        None => Ok(()),
    }
}

/// The project's camera fields from `<base>/project.json` (none when the file or the entry is missing).
fn project(base: &Path) -> Result<Value, String> {
    let record: Value = match std::fs::read_to_string(base.join("project.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("cannot read project.json: {e}")),
        Ok(text) => serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("project.json is not JSON: {e}"))?,
    };
    if !record.is_object() {
        return Err("project.json must contain a JSON object".into());
    }
    Ok(record.get("camera").cloned().unwrap_or(Value::Null))
}

/// The profile a job names; the default one when it names none or one that cannot be read.
pub fn job_profile(job: &Job, profiles_dir: &Path) -> Profile {
    resolve(job.inputs().get("profile").and_then(Value::as_str), profiles_dir).unwrap_or_default()
}

/// (camera fields, where they come from: "asset", "project" or "implied").
pub fn effective(job: &Job, profile: &Profile) -> Result<(Map<String, Value>, &'static str), String> {
    let base = job.root.parent().and_then(Path::parent).ok_or("a job sits two folders inside the jobs folder")?;
    let proj = clean(&project(base)?)?;
    let over = clean(job.inputs().get("camera").unwrap_or(&Value::Null))?;
    let mut cam = implied(profile);
    cam.extend(proj.clone());
    cam.extend(over.clone());
    check(&cam)?;
    Ok((cam, if !over.is_empty() { "asset" } else if !proj.is_empty() { "project" } else { "implied" }))
}

/// Python's `{:g}` for the angles used here: six significant digits, no trailing zeros.
pub(crate) fn g(value: f64) -> String {
    let digits = 5 - value.abs().max(1e-9).log10().floor() as i32;
    let text = format!("{value:.*}", digits.clamp(0, 12) as usize);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

/// Extra prompt text, only for what the game profile doesn't already say: a camera elevation other
/// than the projection's, another framing, style notes. Empty otherwise.
pub fn prompt_sentence(job: &Job, profile: &Profile) -> Result<String, String> {
    let (cam, source) = effective(job, profile)?;
    if source == "implied" {
        return Ok(String::new());
    }
    let imp = implied(profile);
    let number = |m: &Map<String, Value>, key: &str| m[key].as_f64().unwrap_or_default();
    let mut out = Vec::new();
    let e = number(&cam, "camera_elevation_degrees");
    if (e - number(&imp, "camera_elevation_degrees")).abs() > 0.5 {
        out.push(if e > 0.5 { format!("The camera looks down at the character from {} degrees above the horizon.", g(e)) } else { "The camera is at eye level with the character.".to_string() });
    }
    let framing = number(&cam, "framing");
    if (framing - number(&imp, "framing")).abs() > 0.005 {
        out.push(format!("The character occupies about {} percent of the image height.", (framing * 100.0).round_ties_even() as i64));
    }
    let notes = cam["style_notes"].as_str().unwrap_or_default().trim();
    if !notes.is_empty() {
        out.push(format!("{}.", notes.trim_end_matches('.')));
    }
    Ok(out.join(" "))
}

/// What provenance records about the camera a picture was made with.
pub fn snapshot(job: &Job, profile: &Profile) -> Result<Value, String> {
    let (cam, source) = effective(job, profile)?;
    let mut out = Map::from_iter([("source".to_string(), json!(source))]);
    out.extend(cam);
    Ok(Value::Object(out))
}
