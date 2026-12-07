//! The one next step for a character, in plain words. Port of `spritewaffle/core/guide.py`.
//!
//! "approve_and_run" means the human approves what they see and that same click queues the next
//! stage. Nothing here approves anything; it only says what comes next.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::Job;

pub const DEFAULT_ACTIONS: [&str; 2] = ["idle", "walk"];
const FACINGS: [&str; 8] = ["S", "SE", "E", "NE", "N", "NW", "W", "SW"];
const GUIDED: [&str; 4] = ["character", "creature", "animal", "base_body"];

fn resolved(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The queued or running tasks that belong to this job.
fn busy<'a>(tasks: &'a [Value], job: &Job) -> Vec<&'a Value> {
    let root = resolved(&job.root);
    tasks.iter()
        .filter(|t| t["job"].as_str().is_some_and(|p| resolved(Path::new(p)) == root))
        .filter(|t| matches!(t["status"].as_str(), Some("queued" | "running")))
        .collect()
}

fn step(n: u8, tab: &str, title: &str, text: &str, action: Value) -> Value {
    json!({"step": n, "of": 4, "tab": tab, "title": title, "text": text, "action": action, "done": false})
}

/// Does `04_pixel/<facing>/<action>/pixel_report.json` exist for any clip?
fn has_clips(root: &Path) -> bool {
    let dirs = |p: PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path());
    dirs(root.join("04_pixel")).any(|facing| dirs(facing).any(|action| action.join("pixel_report.json").is_file()))
}

/// The next step for `job`, given the queue's tasks. Jobs that are not characters (items, props,
/// effects, tilesets) have no guided path: `{"done": true, "text": ""}`.
pub fn next_step(job: &Job, tasks: &[Value]) -> Value {
    let inputs = job.inputs();
    if !GUIDED.contains(&job.asset_type()) {
        return json!({"done": true, "text": ""});
    }
    let busy = busy(tasks, job);
    let busy_in = |stages: &[&str]| busy.iter().filter(|b| b["stage"].as_str().is_some_and(|s| stages.contains(&s))).count();
    let actions: Vec<String> = inputs["guide"]["actions"].as_array().filter(|a| !a.is_empty())
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_else(|| DEFAULT_ACTIONS.iter().map(|s| s.to_string()).collect());
    let moves = actions.join(", ");
    let animate = json!({"facings": FACINGS, "actions": actions, "mirror": true});

    if busy_in(&["anchor"]) > 0 {
        return step(1, "anchor", "Drawing the starting picture", "The GPU is drawing it; it appears here in about a minute.", json!({"kind": "wait"}));
    }
    if !job.root.join("01_anchor").join("anchor.png").exists() {
        return match inputs["description"].as_str().filter(|d| !d.is_empty()) {
            None => step(1, "anchor", "Describe the character",
                         "Write what it looks like (or import a picture), then press Generate anchor.", json!({"kind": "open"})),
            Some(description) => step(1, "anchor", "Draw the starting picture", "Everything else is drawn from this one picture.",
                                      json!({"kind": "run", "stage": "anchor", "args": {"describe": description}, "label": "Draw it"})),
        };
    }
    if job.status("anchor") != Some("approved") {
        return step(1, "anchor", "Check the starting picture",
                    "If it looks right, approve it and the 8 directions are drawn from it. If not, re-roll it.",
                    json!({"kind": "approve_and_run", "approve": "anchor", "stage": "facings", "args": {},
                           "label": "Approve and draw 8 directions"}));
    }
    if busy_in(&["facings", "sheet"]) > 0 {
        return step(2, "facings", "Drawing the 8 directions", "About a minute or two on the GPU.", json!({"kind": "wait"}));
    }
    if job.status("facings") != Some("approved") {
        if !job.root.join("02_facings").join("N.png").exists() {
            return step(2, "facings", "Draw the 8 directions", "The character seen from every side, from the starting picture.",
                        json!({"kind": "run", "stage": "facings", "args": {}, "label": "Draw 8 directions"}));
        }
        return step(2, "facings", "Check the 8 directions",
                    "Each view should be the same character turned the right way. Re-roll any that are wrong, then approve.",
                    json!({"kind": "approve_and_run", "approve": "facings", "stage": "animate", "args": animate,
                           "label": format!("Approve and animate ({moves})")}));
    }
    let animating = busy_in(&["action", "transfer", "flow", "select", "pixelize", "mirror", "qa", "export"]);
    if animating > 0 {
        return step(3, "animations", "Animating", &format!("{animating} steps left in the queue; clips appear as they finish."),
                    json!({"kind": "wait"}));
    }
    if !has_clips(&job.root) {
        return step(3, "animations", "Animate it", &format!("Moves picked: {moves}, in all 8 directions."),
                    json!({"kind": "run", "stage": "animate", "args": animate, "label": "Animate"}));
    }
    if !job.root.join("06_export").join("character").is_dir() {
        return step(4, "export", "Check the clips, then export",
                    "Play each clip (Edit timeline); re-render any that look wrong. Export writes the files for your engine.",
                    json!({"kind": "export", "label": "Export for my engine"}));
    }
    json!({"done": true, "step": 4, "of": 4, "tab": "export", "title": "Done",
           "text": "Exported. The folder holds Godot, Phaser, Unity and Aseprite files.", "action": {"kind": "none"}})
}
