//! A task the Rust app queues must be the task Python's `Queue.submit` writes, and an approval must
//! leave `job.json` as Python's `generate.approve` / `unapprove` leave it.
//! Golden file: `rust/parity/make_queue_golden.py`.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::queue;
use sw_job::write::{approve, unapprove};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/queue.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A made-up jobs folder with one job; gives (jobs folder, job folder).
fn made_up(name: &str, meta: &Value) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("sw-queue-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("made_up").join("j1");
    for clip in ["S/walk", "S/idle", "E/walk"] {
        std::fs::create_dir_all(root.join("03_actions").join(clip)).unwrap();
    }
    std::fs::write(root.join("job.json"), serde_json::to_string_pretty(meta).unwrap()).unwrap();
    (base, root)
}

fn stages(root: &Path) -> Value {
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
    let mut stages = meta["stages"].clone();
    for (_, stage) in stages.as_object_mut().unwrap() {
        if stage.get("time").is_some() {
            stage["time"] = json!("TIME");
        }
    }
    stages
}

#[test]
fn a_queued_task_is_the_task_python_writes() {
    let golden = golden();
    let (base, root) = made_up("submit", &golden["start"]);
    let mut ids = Vec::new();
    for (case, want) in golden["submits"].as_array().unwrap().iter().zip(golden["tasks"].as_array().unwrap()) {
        let args: Map<String, Value> = case[1].as_object().unwrap().clone();
        let mut task = queue::submit(&base, &root, case[0].as_str().unwrap(), args, case[2].as_str()).unwrap();
        let id = task["id"].as_str().unwrap().to_string();
        assert!(id.len() == 10 && id.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
        assert_eq!(task["job"], json!(root.display().to_string()));
        assert!(task["seq"].as_u64().unwrap() > 1_700_000_000_000_000_000);
        // the file holds what was returned, with its keys in Python's order
        let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(base.join("_queue").join(format!("{id}.json"))).unwrap()).unwrap();
        assert_eq!(on_disk, task);
        assert_eq!(on_disk.as_object().unwrap().keys().collect::<Vec<_>>(), want.as_object().unwrap().keys().collect::<Vec<_>>());
        for (key, mask) in [("id", "ID"), ("seq", "SEQ"), ("created", "TIME"), ("job", "JOB")] {
            task[key] = json!(mask);
        }
        assert_eq!(&task, want);
        ids.push(id);
    }
    // read back oldest first, and all three belong to the job
    let listed = queue::list(&base);
    assert_eq!(listed.iter().map(|t| t["id"].as_str().unwrap().to_string()).collect::<Vec<_>>(), ids);
    assert_eq!(queue::busy(&listed, &root).len(), 3);
    assert_eq!(queue::worker(&base), None);
    std::fs::write(base.join("_queue/worker.lock"), "pid 4242 since 2026-01-01T00:00:00").unwrap();
    assert_eq!(queue::worker(&base).as_deref(), Some("pid 4242 since 2026-01-01T00:00:00"));
    assert_eq!(queue::list(&base).len(), 3, "the lock and timing files are not tasks");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn what_the_app_cannot_queue_is_refused_and_leaves_no_file() {
    let (base, root) = made_up("refuse", &golden()["start"]);
    let none = Map::new;
    assert_eq!(queue::submit(&base, &root, "model3d", none(), None).unwrap_err(), "the app cannot queue model3d yet; it queues: anchor, facings, extract, select, pixelize, qa, export, mirror, sway, flow, fill, action, transfer, bridge, sheet, ortho, stack");
    assert_eq!(queue::submit_after(&base, &root, "qa", none(), None, &["nope".to_string()]).unwrap_err(), "unknown task in after: nope");
    let reference = json!({"project_reference_id": "r1"}).as_object().unwrap().clone();
    assert_eq!(queue::submit(&base, &root, "anchor", reference, None).unwrap_err(), "a project reference cannot be chosen from this app yet");
    assert!(queue::submit(&base, &base.join("made_up/nope"), "anchor", none(), None).unwrap_err().starts_with("no job.json in"));
    assert!(queue::list(&base).is_empty() && !base.join("_queue").exists());
    // picking frames runs on the processor, as in Python (GPU_STAGES has no select)
    let args = json!({"facing": "E", "action": "walk"}).as_object().unwrap().clone();
    assert_eq!(queue::submit(&base, &root, "select", args, None).unwrap()["resource"], "cpu");
    assert_eq!(queue::submit(&base, &root, "anchor", none(), None).unwrap()["resource"], "gpu");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn approving_and_taking_it_back_match_python() {
    let golden = golden();
    let (base, root) = made_up("approve", &golden["start"]);
    approve(&root, "anchor").unwrap();
    assert_eq!(stages(&root), golden["after_approve"]);
    assert_eq!(unapprove(&root, "anchor").unwrap(), golden["unapprove"]);
    assert_eq!(stages(&root), golden["after_unapprove"]);
    assert_eq!(unapprove(&root, "facings").unwrap(), golden["unapprove_facings"]);
    let before = std::fs::read(root.join("job.json")).unwrap();
    assert_eq!(approve(&root, "ortho").unwrap_err(), golden["refusals"]["approve_missing"].as_str().unwrap());
    assert_eq!(unapprove(&root, "anchor").unwrap_err(), golden["refusals"]["unapprove_review"].as_str().unwrap());
    assert_eq!(std::fs::read(root.join("job.json")).unwrap(), before, "a refusal changes nothing");
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn approve_and_animate_queues_what_python_queues() {
    for case in golden()["animate"].as_array().unwrap() {
        let c = case["case"].as_array().unwrap();
        let name = c[0].as_str().unwrap();
        let mut meta = golden()["start"].clone();
        meta["stages"]["anchor"]["status"] = json!("approved");
        if let Some(policy) = c[5].as_str() {
            meta["inputs"]["mirror_policy"] = json!(policy);
        }
        let (base, root) = made_up(&format!("animate-{name}"), &meta);
        for (clip, report) in c[6].as_object().unwrap() {
            let d = root.join("04_pixel").join(clip);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("pixel_report.json"), report.to_string()).unwrap();
        }
        let names = |v: &Value| v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect::<Vec<_>>();
        let tasks = queue::submit_animate(&base, &root, &names(&c[1]), &names(&c[2]), Some("human104"), c[3].as_bool().unwrap(), c[4].as_object().unwrap()).unwrap();
        let ids: Vec<Value> = tasks.iter().map(|t| t["id"].clone()).collect();
        let got: Vec<Value> = tasks.iter().map(|t| {
            let mut t = t.clone();
            let after: Vec<Value> = t["after"].as_array().unwrap().iter().map(|a| json!(ids.iter().position(|i| i == a).unwrap())).collect();
            for (k, v) in [("id", "ID"), ("seq", "SEQ"), ("created", "TIME"), ("job", "JOB")] {
                t[k] = json!(v);
            }
            t["after"] = json!(after);
            t
        }).collect();
        assert_eq!(json!(got), case["tasks"], "{name}");
        assert_eq!(queue::list(&base).len(), tasks.len(), "{name}: every task is on disk");
        std::fs::remove_dir_all(base).unwrap();
    }
    // a policy whose plan uses the angle tables is refused before anything is queued
    let mut meta = golden()["start"].clone();
    meta["inputs"]["mirror_policy"] = json!("mirror_left_from_right");
    let (base, root) = made_up("animate-policy", &meta);
    let one = |s: &str| vec![s.to_string()];
    assert_eq!(queue::submit_animate(&base, &root, &one("E"), &one("walk"), None, true, &Map::new()).unwrap_err(),
               "this job's mirror policy (mirror_left_from_right) is planned by the SpriteWaffle browser app only for now");
    assert_eq!(queue::submit_animate(&base, &root, &[], &one("walk"), None, true, &Map::new()).unwrap_err(), "pick at least one facing and one action");
    // redoing a clip without drawing it (Python's generate=False) is not planned here
    let redo = Map::from_iter([("generate".to_string(), json!(false))]);
    assert_eq!(queue::submit_action_pipeline(&base, &root, "E", "walk", None, &redo).unwrap_err(),
               "redoing a clip without drawing it is planned by the SpriteWaffle browser app only for now");
    assert!(queue::list(&base).is_empty());
    std::fs::remove_dir_all(base).unwrap();
}
