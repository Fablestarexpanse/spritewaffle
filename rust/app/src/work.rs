//! What a person decides on the Job screen: approve, take an approval back, re-roll. Every command
//! here is one click by a person; the app never approves on its own.
//!
//! A re-roll is a task added to the queue on disk. The Python worker (`spritewaffle ui` or
//! `spritewaffle worker`) runs it; this app does not generate anything itself yet.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::{guide, queue, view, write, Job};

fn job_root(jobs: &Path, character: &str, job_id: &str) -> Result<PathBuf, String> {
    if !sw_job::plain(character) || !sw_job::plain(job_id) {
        return Err(format!("no job {character}/{job_id}"));
    }
    let root = jobs.join(character).join(job_id);
    Job::open(&root).map_err(|why| format!("{character}/{job_id}: {why}"))?;
    Ok(root)
}

/// Queue `stage` for the job, unless the same stage with the same arguments is already waiting or running.
fn submit(jobs: &Path, root: &Path, stage: &str, args: Map<String, Value>) -> Result<Value, String> {
    let tasks = queue::list(jobs);
    if queue::busy(&tasks, root).iter().any(|t| t["stage"] == stage && t["args"].as_object() == Some(&args)) {
        return Err(format!("{stage} is already in the queue for this job"));
    }
    let job = Job::open(root)?;
    queue::submit(jobs, root, stage, args, job.inputs()["profile"].as_str())
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// Queue a new anchor, as the browser app's re-roll does: a variant re-rolls its edited anchor with no
/// arguments, anything else is drawn again from its description.
fn reroll_anchor(jobs: &Path, root: &Path) -> Result<Value, String> {
    let job = Job::open(root)?;
    let inputs = job.inputs();
    if matches!(job.asset_type(), "effect" | "tileset") {
        return Err("this kind of job has no anchor to re-roll".into());
    }
    let args = if inputs["base_job"].as_str().is_some_and(|b| !b.is_empty()) {
        Map::new()
    } else {
        let Some(describe) = inputs["description"].as_str().filter(|d| !d.trim().is_empty()) else {
            return Err("this job has no description to draw the anchor from".into());
        };
        object(json!({"describe": describe, "asset_type": job.asset_type()}))
    };
    submit(jobs, root, "anchor", args)
}

/// Queue one facing again. As in the browser app: not S (that is the anchor), and only from an approved anchor.
fn reroll_facing(jobs: &Path, root: &Path, facing: &str) -> Result<Value, String> {
    if facing == "S" || !view::FACINGS.contains(&facing) {
        return Err(format!("{facing} cannot be re-rolled on its own"));
    }
    let job = Job::open(root)?;
    if job.stages()["anchor"]["status"] != "approved" {
        return Err("approve the anchor first; facings are drawn from an approved anchor".into());
    }
    submit(jobs, root, "facings", object(json!({"only": [facing]})))
}

/// The guide's "approve and go on" step, clicked by a person: approve what the guide names, then queue
/// the stage it names. Refuses when the next step is not of that kind, or queues something not ported.
fn approve_and_run(jobs: &Path, root: &Path) -> Result<Value, String> {
    let next = guide::next_step(&Job::open(root)?, &queue::list(jobs));
    let action = &next["action"];
    let (Some("approve_and_run"), Some(approve), Some(stage)) = (action["kind"].as_str(), action["approve"].as_str(), action["stage"].as_str()) else {
        return Err("the next step of this job is not an approval".into());
    };
    if !queue::STAGES.contains(&stage) {
        return Err(format!("the app cannot queue {stage} yet; approve here, then go on in the browser app"));
    }
    write::approve(root, approve)?;
    let task = submit(jobs, root, stage, object(action["args"].clone()))?;
    Ok(json!({"approved": approve, "task": task}))
}

#[tauri::command(async)]
pub fn approve(character: String, job_id: String, stage: String) -> Result<(), String> {
    write::approve(&job_root(&crate::jobs_dir(), &character, &job_id)?, &stage)
}

#[tauri::command(async)]
pub fn unapprove(character: String, job_id: String, stage: String) -> Result<Value, String> {
    write::unapprove(&job_root(&crate::jobs_dir(), &character, &job_id)?, &stage)
}

/// Re-roll the anchor (`what` = "anchor") or one facing (`what` = "E", "NE", ...).
#[tauri::command(async)]
pub fn reroll(character: String, job_id: String, what: String) -> Result<Value, String> {
    let jobs = crate::jobs_dir();
    let root = job_root(&jobs, &character, &job_id)?;
    if what == "anchor" { reroll_anchor(&jobs, &root) } else { reroll_facing(&jobs, &root, &what) }
}

#[tauri::command(async)]
pub fn approve_and_go(character: String, job_id: String) -> Result<Value, String> {
    let jobs = crate::jobs_dir();
    approve_and_run(&jobs, &job_root(&jobs, &character, &job_id)?)
}

/// The queue as it is on disk, oldest first, and the worker's lock if there is one.
#[tauri::command(async)]
pub fn queue_state() -> Value {
    let jobs = crate::jobs_dir();
    json!({"tasks": queue::list(&jobs), "worker": queue::worker(&jobs)})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up(name: &str, meta: Value) -> (PathBuf, PathBuf) {
        let jobs = std::env::temp_dir().join(format!("sw-work-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&jobs);
        let root = jobs.join("made_up").join("j1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("job.json"), meta.to_string()).unwrap();
        (jobs, root)
    }

    fn status(root: &Path, stage: &str) -> Value {
        Job::open(root).unwrap().stages()[stage]["status"].clone()
    }

    #[test]
    fn a_re_roll_is_one_task_and_changes_no_approval() {
        let (jobs, root) = made_up("reroll", json!({"inputs": {"asset_type": "character", "description": "a guard", "profile": "human104"},
            "stages": {"anchor": {"status": "review"}}, "provenance": []}));
        // a facing needs an approved anchor; S and a made-up name are never re-rolled alone
        assert!(reroll_facing(&jobs, &root, "E").unwrap_err().starts_with("approve the anchor first"));
        assert_eq!(reroll_facing(&jobs, &root, "S").unwrap_err(), "S cannot be re-rolled on its own");
        assert_eq!(reroll_facing(&jobs, &root, "../x").unwrap_err(), "../x cannot be re-rolled on its own");
        assert!(queue::list(&jobs).is_empty());

        let task = reroll_anchor(&jobs, &root).unwrap();
        assert_eq!((&task["stage"], &task["args"], &task["profile"], &task["status"]),
                   (&json!("anchor"), &json!({"describe": "a guard", "asset_type": "character"}), &json!("human104"), &json!("queued")));
        assert_eq!(reroll_anchor(&jobs, &root).unwrap_err(), "anchor is already in the queue for this job");
        assert_eq!(queue::list(&jobs).len(), 1);
        assert_eq!(status(&root, "anchor"), "review", "queueing approves nothing");

        write::approve(&root, "anchor").unwrap();
        assert_eq!(reroll_facing(&jobs, &root, "E").unwrap()["args"], json!({"only": ["E"]}));
        assert_eq!(reroll_facing(&jobs, &root, "E").unwrap_err(), "facings is already in the queue for this job");
        assert_eq!(reroll_facing(&jobs, &root, "NE").unwrap()["args"], json!({"only": ["NE"]}));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn what_has_no_anchor_to_draw_again_is_refused() {
        for (name, inputs, why) in [
            ("nodesc", json!({"asset_type": "character"}), "this job has no description to draw the anchor from"),
            ("effect", json!({"asset_type": "effect", "description": "a spark"}), "this kind of job has no anchor to re-roll"),
        ] {
            let (jobs, root) = made_up(name, json!({"inputs": inputs, "stages": {}, "provenance": []}));
            assert_eq!(reroll_anchor(&jobs, &root).unwrap_err(), why);
            assert!(queue::list(&jobs).is_empty());
            std::fs::remove_dir_all(jobs).unwrap();
        }
        // a variant re-rolls its edited anchor: no arguments
        let (jobs, root) = made_up("variant", json!({"inputs": {"asset_type": "character", "base_job": "body1"}, "stages": {}, "provenance": []}));
        assert_eq!(reroll_anchor(&jobs, &root).unwrap()["args"], json!({}));
        assert_eq!(job_root(&jobs, "..", "j1").unwrap_err(), "no job ../j1");
        assert!(job_root(&jobs, "made_up", "nope").unwrap_err().starts_with("made_up/nope: no job.json"));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn the_guides_approval_step_approves_then_queues_and_only_when_it_is_the_next_step() {
        let (jobs, root) = made_up("guide", json!({"inputs": {"asset_type": "character", "description": "a guard", "guide": true},
            "stages": {"anchor": {"status": "review"}}, "provenance": []}));
        std::fs::create_dir_all(root.join("01_anchor")).unwrap();
        std::fs::write(root.join("01_anchor/anchor.png"), b"x").unwrap();
        let done = approve_and_run(&jobs, &root).unwrap();
        assert_eq!((&done["approved"], &done["task"]["stage"]), (&json!("anchor"), &json!("facings")));
        assert_eq!(status(&root, "anchor"), "approved");
        // the job is now busy drawing: there is nothing to approve
        assert_eq!(approve_and_run(&jobs, &root).unwrap_err(), "the next step of this job is not an approval");
        assert_eq!(queue::list(&jobs).len(), 1);
        std::fs::remove_dir_all(jobs).unwrap();
    }
}
