//! Workflow templates (API-format JSON exported from ComfyUI) and their parameter maps.
//! Port of `spritewaffle/comfy/templates.py`; the refusals read the same.
//!
//! `templates/<slot>.json` is the workflow, `templates/<slot>.map.json` says where each parameter goes
//! and which node's outputs are downloaded.

use std::path::Path;

use serde_json::{Map, Value};

pub const SLOTS: [&str; 12] = ["prompt_writer", "anchor_still", "facing_multiref", "transition_pose", "bridge_frame", "h3_action_fl2va",
    "h3_action_i2v", "h3_turntable", "h3_tara_transfer", "sam3_mask", "trellis_mesh", "depth_map"];
pub const PARAMS: [&str; 13] = ["prompt", "system", "max_tokens", "negative", "first_frame", "last_frame", "ref_images", "ref_video",
    "width", "height", "frames", "seed", "steps"];
/// Parameters that are files: uploaded first, then their uploaded name is injected.
pub const IMAGE_PARAMS: [&str; 4] = ["first_frame", "last_frame", "ref_images", "ref_video"];
pub const H3_FPS: f64 = 24.0;

/// H3 frame counts live on a 17k+5 grid at 24 fps; the nearest valid count (at least 5).
pub fn snap_h3_frames(n: i64) -> i64 {
    // Python's round() goes to the even neighbour on a tie; (n - 5) / 17 never lands on one for whole n
    let k = (((n - 5) as f64) / 17.0).round().max(0.0) as i64;
    17 * k + 5
}

/// A node id as the workflow's key: `"6"` and `6` both name node "6".
fn key(node: &Value) -> String {
    node.as_str().map_or_else(|| node.to_string(), str::to_string)
}

/// A value as Python prints it in these messages: a bare number, `None`, or the text itself.
fn shown(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn targets(spec: &Value) -> Vec<&Value> {
    spec.as_array().map_or_else(|| vec![spec], |list| list.iter().collect())
}

/// Problems with a map against its workflow; empty means it fits.
pub fn validate(workflow: &Value, mapping: &Value) -> Vec<String> {
    let mut errs = Vec::new();
    if !mapping["slot"].as_str().is_some_and(|s| SLOTS.contains(&s)) {
        errs.push(format!("unknown slot {}", shown(&mapping["slot"])));
    }
    for (name, spec) in mapping["params"].as_object().into_iter().flatten() {
        if !PARAMS.contains(&name.as_str()) {
            errs.push(format!("unknown param {name}"));
        }
        for t in targets(spec) {
            match workflow.get(key(&t["node"])) {
                None => errs.push(format!("{name}: node {} not in workflow", shown(&t["node"]))),
                Some(node) if t["input"].as_str().and_then(|i| node["inputs"].get(i)).is_none() => errs.push(format!(
                    "{name}: node {} ({}) has no input '{}'", shown(&t["node"]), shown(&node["class_type"]), shown(&t["input"]))),
                Some(_) => {}
            }
        }
    }
    let out = &mapping["output_node"];
    if out.is_null() || workflow.get(key(out)).is_none() {
        errs.push(format!("output_node {} not in workflow", shown(out)));
    }
    errs
}

/// The workflow and map of `slot` from the templates folder, checked against each other.
pub fn load(slot: &str, folder: &Path) -> Result<(Value, Value), String> {
    let read = |name: String| -> Result<Value, String> {
        let path = folder.join(name);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{} cannot be read: {e}", path.display()))
    };
    let (workflow, mapping) = (read(format!("{slot}.json"))?, read(format!("{slot}.map.json"))?);
    let errs = validate(&workflow, &mapping);
    if errs.is_empty() { Ok((workflow, mapping)) } else { Err(format!("template {slot}: {}", errs.join("; "))) }
}

fn set(workflow: &mut Value, target: &Value, value: Value) {
    workflow[key(&target["node"])]["inputs"][target["input"].as_str().unwrap_or_default()] = value;
}

/// Remove an unused optional node and every input that links to it.
fn prune(workflow: &mut Value, node: &str) {
    let Some(nodes) = workflow.as_object_mut() else { return };
    nodes.shift_remove(node);
    for other in nodes.values_mut() {
        if let Some(inputs) = other["inputs"].as_object_mut() {
            inputs.retain(|_, v| !v.as_array().is_some_and(|link| link.len() == 2 && key(&link[0]) == node));
        }
    }
}

/// A copy of `workflow` with `values` placed. File parameters must already be uploaded names.
/// `frames` is snapped to the H3 grid for `h3_*` slots. A `null` value is left as the template has it.
pub fn inject(workflow: &Value, mapping: &Value, values: &Map<String, Value>) -> Result<Value, String> {
    let mut wf = workflow.clone();
    let slot = mapping["slot"].as_str().unwrap_or_default();
    for (name, value) in values {
        if value.is_null() {
            continue;
        }
        let Some(spec) = mapping["params"].get(name) else {
            return Err(format!("template {slot} has no slot for '{name}'"));
        };
        let targets = targets(spec);
        if name == "ref_images" {
            let pictures = value.as_array().cloned().unwrap_or_default();
            if pictures.len() > targets.len() {
                return Err(format!("{} ref images but template has {} slots", pictures.len(), targets.len()));
            }
            for (t, picture) in targets.iter().zip(&pictures) {
                set(&mut wf, t, picture.clone());
            }
            for (i, t) in targets.iter().enumerate().skip(pictures.len()) {
                if !t["optional"].as_bool().unwrap_or(false) {
                    return Err(format!("template {slot} needs at least {} ref images", i + 1));
                }
                prune(&mut wf, &key(&t["node"]));
            }
            continue;
        }
        let value = if name == "frames" && slot.starts_with("h3_") {
            Value::from(snap_h3_frames(value.as_f64().ok_or("frames must be a number")? as i64))
        } else {
            value.clone()
        };
        for t in targets {
            // "as": "seconds": the graph takes a duration and snaps it to frames itself
            let placed = if t["as"] == "seconds" { Value::from(value.as_f64().ok_or("frames must be a number")? / H3_FPS) } else { value.clone() };
            set(&mut wf, t, placed);
        }
    }
    Ok(wf)
}

/// Every node class the workflow uses, sorted.
pub fn class_types(workflow: &Value) -> Vec<String> {
    let mut all: Vec<String> = workflow.as_object().into_iter().flatten().filter_map(|(_, n)| n["class_type"].as_str().map(str::to_string)).collect();
    all.sort();
    all.dedup();
    all
}
