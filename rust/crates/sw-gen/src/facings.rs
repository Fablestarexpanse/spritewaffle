//! The plain facings stage (port of `generate.facings`): the cardinals are drawn from the approved
//! anchor, then the diagonals; a facing that drifted while its mirror partner did not is replaced by
//! the partner flipped (in code, not by a prompt); what still looks wrong is put in a report for a
//! person. The stage ends in "review": nothing here approves.
//!
//! Not ported, left to the Python worker (`mine` says no): variants, items, animals and base bodies
//! (turnaround sheet), and any mirror policy other than the legacy one.

use std::path::Path;

use serde_json::{json, Map, Value};
use sw_job::worker::Failed;
use sw_job::{write, Job};
use sw_pixel::chroma;

use crate::measure::{self, Rgba};
use crate::profile::Profile;
use crate::prompt::{self, CARDINALS, DIAGONALS};
use crate::still::{self, read_rgb, text, write_rgb, Render};

pub const SLOT: &str = "facing_multiref";
const MAX_COLOR: f64 = 0.35;
const HEIGHT_TOL: f64 = 0.12;

/// Whether this facings task is one the Rust stage does.
pub fn mine(job: &Job, _args: &Map<String, Value>) -> bool {
    let inputs = job.inputs();
    text(inputs.get("base_job")).is_none()
        && !["animal", "base_body", "item"].contains(&text(inputs.get("asset_type")).unwrap_or_default())
        && matches!(text(inputs.get("mirror_policy")), None | Some("legacy"))
}

fn mirror_of(facing: &str) -> Option<&'static str> {
    Some(match facing {
        "W" => "E",
        "E" => "W",
        "NW" => "NE",
        "NE" => "NW",
        "SW" => "SE",
        "SE" => "SW",
        _ => return None,
    })
}

/// The person's extra detail for one facing: the note for all facings, then the one for it.
fn note(job: &Job, facing: &str) -> String {
    let notes = job.inputs().get("facing_notes");
    let said: Vec<String> = ["*", facing].iter().filter_map(|k| notes.and_then(|n| n.get(*k)).and_then(Value::as_str)).map(str::trim).filter(|n| !n.is_empty())
        .map(|n| format!("{}.", n.trim_end_matches('.'))).collect();
    said.join(" ").trim_end_matches('.').to_string()
}

fn drift_value(d: (f64, f64)) -> Value {
    json!({"color": d.0, "height_ratio": d.1})
}

fn drifted(d: (f64, f64)) -> bool {
    d.0 > MAX_COLOR || (d.1 - 1.0).abs() > HEIGHT_TOL
}

/// A number as Python prints it inside a message: always with a decimal point.
fn py(value: f64) -> String {
    let s = format!("{value}");
    if s.contains(['.', 'e', 'N', 'i']) { s } else { format!("{s}.0") }
}

/// The picture at `from`, flipped left to right, saved as `to`.
fn flip(from: &Path, to: &Path) -> Result<(), String> {
    let (w, h, rgb) = read_rgb(from)?;
    let flipped: Vec<u8> = rgb.chunks_exact(w * 3).flat_map(|row| row.chunks_exact(3).rev().flatten().copied().collect::<Vec<u8>>()).collect();
    write_rgb(to, w, h, &flipped)
}

/// Draw the job's facings. `args`: `only` (a list of facings to draw again), `seed`, `diagonals`
/// ("nearest", the default, or "multi"). Gives the report that is also written to
/// `02_facings/facings_report.json`.
pub fn facings(job: &Job, profile: &Profile, profiles_dir: &Path, render: &mut dyn Render, args: &Map<String, Value>) -> Result<Value, Failed> {
    let good = |why: String| Failed::for_good(why);
    let style = text(job.inputs().get("style")).unwrap_or("pixel");
    prompt::style(style).map_err(good)?;
    let status = job.status("anchor");
    if status != Some("approved") {
        // the gate of rule 2: nothing is built on a stage a person has not approved
        return Err(good(format!("stage 'anchor' is {}; approve it first", status.unwrap_or("not run yet"))));
    }
    let only: Vec<&str> = args.get("only").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let diagonals = text(args.get("diagonals")).unwrap_or("nearest");
    let anchor_path = job.root.join("01_anchor").join("anchor.png");
    let out = job.root.join("02_facings");
    let file = |f: &str| out.join(format!("{f}.png"));
    std::fs::create_dir_all(&out).map_err(|e| good(format!("cannot make 02_facings: {e}")))?;
    let (w, h, rgb) = read_rgb(&anchor_path).map_err(good)?;
    write_rgb(&file("S"), w, h, &chroma::flatten_background(&rgb, w, h)).map_err(good)?; // the approved anchor IS the S facing

    let want: Vec<&str> = CARDINALS.iter().chain(&DIAGONALS).take(if profile.directions == 4 { 4 } else { 8 }).copied().collect();
    let todo = |group: &[&'static str]| group.iter().copied().filter(|f| want.contains(f) && *f != "S" && (only.is_empty() || only.contains(f))).collect::<Vec<_>>();
    for f in todo(&CARDINALS).into_iter().chain(todo(&DIAGONALS)) {
        let (first, refs): (&str, &[&str]) = if DIAGONALS.contains(&f) && diagonals == "nearest" { (prompt::diagonal_nearest(f), &[]) } else { ("S", prompt::diagonal_refs(f)) };
        let pictures: Vec<&str> = std::iter::once(first).chain(refs.iter().copied()).collect();
        let missing: Vec<String> = pictures.iter().filter(|r| !file(r).exists()).map(|r| format!("'{r}'")).collect();
        if !missing.is_empty() {
            return Err(good(format!("{f} needs cardinals [{}] first", missing.join(", "))));
        }
        let words = prompt::facing(f, refs, first, &note(job, f), profile.projection != "side", style).map_err(good)?;
        let values = Map::from_iter([
            ("prompt".to_string(), json!(words)),
            ("ref_images".to_string(), json!(pictures.iter().map(|r| file(r).display().to_string()).collect::<Vec<_>>())),
            ("seed".to_string(), json!(args.get("seed").and_then(Value::as_u64).unwrap_or_else(still::seed))),
        ]);
        still::run(job, profiles_dir, render, SLOT, values, &format!("02_facings/{f}.png"))?;
    }

    let mut warnings: Vec<String> = Vec::new();
    let anchor = Rgba::keyed(&anchor_path).map_err(good)?;
    let (silhouette, colour, lopsided) = measure::asymmetry(&anchor);
    if lopsided {
        warnings.push(format!("anchor is asymmetric (silhouette {silhouette:.2}, colour {colour:.2}): mirrored facings will flip that detail (a bag or weapon swaps sides); untick mirroring on the Animations tab to render W/NW/SW instead"));
    }
    let mut drifts: Vec<(&str, (f64, f64))> = Vec::new();
    for f in &want {
        if file(f).exists() {
            drifts.push((f, measure::drift(&anchor, &Rgba::keyed(&file(f)).map_err(good)?)));
        }
    }
    let mut mirrored = Map::new();
    if profile.mirror_allowed {
        for (f, before) in drifts.clone() {
            let Some(partner) = mirror_of(f) else { continue };
            let Some(theirs) = drifts.iter().find(|(name, _)| *name == partner).map(|(_, d)| *d) else { continue };
            if drifted(before) && !drifted(theirs) {
                let rel = format!("02_facings/{f}.png");
                write::stash(&job.root, &rel).map_err(good)?; // the drifted render stays available
                flip(&file(partner), &file(f)).map_err(good)?;
                mirrored.insert(f.to_string(), json!({"from": partner, "drift_before": drift_value(before)}));
                let now = measure::drift(&anchor, &Rgba::keyed(&file(f)).map_err(good)?);
                if let Some(entry) = drifts.iter_mut().find(|(name, _)| *name == f) {
                    entry.1 = now;
                }
                let info = Map::from_iter([("mirrored_from".to_string(), json!(partner)), ("reason".to_string(), json!("drift")), ("drift".to_string(), drift_value(before))]);
                write::log_provenance(&job.root, &rel, info).map_err(good)?;
            }
        }
    }
    for (f, d) in &drifts {
        if drifted(*d) {
            warnings.push(format!("{f} still drifts from the anchor {{'color': {}, 'height_ratio': {}}}: re-roll it", py(d.0), py(d.1)));
        }
    }
    // a facing that didn't turn: a near-copy of the picture it was drawn from
    let mut turned = Map::new();
    for f in &want {
        let reference = if CARDINALS.contains(f) { "S" } else { prompt::diagonal_nearest(f) };
        if *f == "S" || mirrored.contains_key(*f) || !file(f).exists() || !file(reference).exists() {
            continue;
        }
        let t = measure::round(measure::turned_from(&Rgba::keyed(&file(f)).map_err(good)?, &Rgba::keyed(&file(reference)).map_err(good)?), 1);
        turned.insert(f.to_string(), json!(t));
        if t < measure::COPY_DIFF {
            warnings.push(format!("{f} looks like a copy of {reference} (difference {}): it didn't turn; re-roll it", py(t)));
        }
    }
    if profile.projection != "side" && profile.directions == 8 {
        warnings.push("8 directions under a top-down / isometric camera: diagonals often come out as copies of their neighbour. 4 directions with W mirrored from E works (Sizes\u{2026})".to_string());
    }

    let report = json!({
        "diagonals": diagonals,
        "facings": Value::Object(drifts.iter().map(|(f, d)| (f.to_string(), drift_value(*d))).collect()),
        "mirrored": mirrored,
        "warnings": warnings,
        "turned": turned,
    });
    std::fs::write(out.join("facings_report.json"), serde_json::to_string_pretty(&report).unwrap_or_default()).map_err(|e| good(format!("cannot write the facings report: {e}")))?;
    // Python also draws facings_sheet.png (a labelled contact sheet, read by one MCP tool). Not ported: an old sheet would show pictures that are gone.
    let _ = std::fs::remove_file(out.join("facings_sheet.png"));
    let info = Map::from_iter([("mirrored".to_string(), json!(report["mirrored"].as_object().map(|m| m.keys().collect::<Vec<_>>()))), ("warnings".to_string(), report["warnings"].clone())]);
    write::set_stage(&job.root, "facings", "review", info).map_err(good)?;
    Ok(report)
}
