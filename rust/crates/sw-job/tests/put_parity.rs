//! Putting a new anchor into a job must leave `job.json` and the takes index as Python leaves them.
//! Golden file: `rust/parity/make_put_golden.py`.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_job::write::{put_anchor, stash};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/put.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn made_up_job(name: &str, meta: &Value) -> PathBuf {
    let root = std::env::temp_dir().join(format!("sw-put-{name}-{}", std::process::id())).join("made_up").join("j1");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("01_anchor")).unwrap();
    std::fs::write(root.join("job.json"), serde_json::to_string_pretty(meta).unwrap()).unwrap();
    std::fs::write(root.join("01_anchor/anchor.png"), b"old anchor").unwrap();
    root
}

fn read(path: PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn info() -> Map<String, Value> {
    json!({"source": "editor", "drawing": "made up walk S frame 1", "zoom": 15}).as_object().unwrap().clone()
}

#[test]
fn a_new_anchor_keeps_the_old_one_and_waits_for_a_person() {
    let golden = golden();
    let root = made_up_job("parity", &golden["start"]);
    let kept = put_anchor(&root, b"new anchor", info()).unwrap().expect("the old anchor is kept");

    assert_eq!(std::fs::read(root.join("01_anchor/anchor.png")).unwrap(), b"new anchor");
    let take = root.join("01_anchor/takes").join(&kept);
    assert_eq!(std::fs::read_to_string(&take).unwrap(), golden["take_holds"].as_str().unwrap());
    let stamp = kept.strip_prefix("anchor_").and_then(|k| k.strip_suffix(".png")).unwrap().to_string();
    assert!(stamp.len() == 15 && stamp.as_bytes()[8] == b'_' && stamp.replace('_', "").bytes().all(|b| b.is_ascii_digit()), "{kept}");

    let mut job = read(root.join("job.json"));
    let time = job["stages"]["anchor"]["time"].as_str().unwrap().to_string();
    assert!(time.len() == 19 && time.as_bytes()[10] == b'T', "{time}");
    job["stages"]["anchor"]["time"] = json!("TIME");
    assert_eq!(job, golden["job"]);
    assert_eq!(job["stages"]["anchor"]["status"], "review");
    // the order of keys is kept, as Python keeps it
    assert_eq!(job.as_object().unwrap().keys().collect::<Vec<_>>(), golden["job"].as_object().unwrap().keys().collect::<Vec<_>>());

    let mut index = read(root.join("01_anchor/takes/index.json"));
    assert_eq!((index[0]["take"].as_str(), index[0]["kept"].as_str()), (Some(kept.as_str()), Some(stamp.as_str())));
    index[0]["take"] = json!("STAMP");
    index[0]["kept"] = json!("STAMP");
    assert_eq!(index, golden["index"]);
    std::fs::remove_dir_all(root.parent().unwrap().parent().unwrap()).unwrap();
}

#[test]
fn the_same_picture_is_not_kept_twice_and_only_kept_files_are_stashed() {
    let root = made_up_job("twice", &golden()["start"]);
    let first = stash(&root, "01_anchor/anchor.png").unwrap().unwrap();
    assert_eq!(stash(&root, "01_anchor/anchor.png").unwrap().unwrap(), first);
    assert_eq!(read(root.join("01_anchor/takes/index.json")).as_array().unwrap().len(), 1);
    std::fs::write(root.join("01_anchor/notes.png"), b"x").unwrap();
    assert_eq!(stash(&root, "01_anchor/notes.png").unwrap(), None);
    assert_eq!(stash(&root, "02_facings/S.png").unwrap(), None); // no such file
    std::fs::remove_dir_all(root.parent().unwrap().parent().unwrap()).unwrap();
}

#[test]
fn a_job_without_an_anchor_to_replace_is_refused_and_left_alone() {
    for (name, meta, tileset) in [("effect", json!({"inputs": {"asset_type": "effect"}, "stages": {}, "provenance": []}), false),
                                  ("tiles", json!({"inputs": {"asset_type": "tileset"}, "stages": {}, "provenance": []}), true)] {
        let root = made_up_job(name, &meta);
        if tileset {
            std::fs::create_dir_all(root.join("01_tileset")).unwrap();
        }
        let before = std::fs::read(root.join("job.json")).unwrap();
        assert_eq!(put_anchor(&root, b"new", info()).unwrap_err(), "only a sprite job has an anchor to replace");
        assert_eq!(std::fs::read(root.join("job.json")).unwrap(), before);
        assert_eq!(std::fs::read(root.join("01_anchor/anchor.png")).unwrap(), b"old anchor");
        assert!(!root.join("01_anchor/takes").exists());
        std::fs::remove_dir_all(root.parent().unwrap().parent().unwrap()).unwrap();
    }
}

#[test]
fn a_cut_out_cache_older_than_its_picture_is_not_shown() {
    let root = made_up_job("stale", &golden()["start"]);
    std::fs::write(root.join("01_anchor/.anchor.crop.png"), b"cut-out of the old anchor").unwrap();
    std::fs::write(root.join("01_anchor/.anchor.crop128.png"), b"small cut-out").unwrap();
    let anchor = |root: &Path| sw_job::view::job_view(&sw_job::Job::open(root).unwrap(), Path::new("nowhere"))["anchor"].clone();
    assert_eq!(anchor(&root), "01_anchor/.anchor.crop.png");
    assert_eq!(sw_job::view::thumbnail(&root).as_deref(), Some("01_anchor/.anchor.crop128.png"));
    std::thread::sleep(std::time::Duration::from_millis(1100)); // file times can be as coarse as a second
    put_anchor(&root, b"new anchor", info()).unwrap();
    assert_eq!(anchor(&root), "01_anchor/anchor.png");
    assert_eq!(sw_job::view::thumbnail(&root).as_deref(), Some("01_anchor/anchor.png"));
    std::fs::remove_dir_all(root.parent().unwrap().parent().unwrap()).unwrap();
}

#[test]
fn a_new_job_is_made_as_python_makes_it() {
    let jobs = std::env::temp_dir().join(format!("sw-create-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&jobs);
    std::fs::create_dir_all(&jobs).unwrap();
    let inputs = || json!({"asset_type": "character", "description": "a made-up guard"}).as_object().cloned().unwrap();
    let root = sw_job::write::create(&jobs, "made_up", "guard", inputs()).unwrap();
    assert_eq!(root, jobs.join("made_up").join("guard"));
    let mut folders: Vec<String> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    folders.sort();
    assert_eq!(folders, ["01_anchor", "02_facings", "03_actions", "04_pixel", "05_qa", "06_export", "job.json"]);
    // what Python's Job.create("made_up", "guard", asset_type="character", description=...) writes
    assert_eq!(sw_job::Job::open(&root).unwrap().meta, json!({"character": "made_up", "job_id": "guard", "inputs": {"asset_type": "character", "description": "a made-up guard"}, "stages": {}, "provenance": []}));
    assert_eq!(sw_job::list(&jobs).len(), 1, "and the library lists it");

    assert_eq!(sw_job::write::create(&jobs, "made_up", "guard", inputs()).unwrap_err(), "the job made_up/guard already exists");
    for (character, job_id) in [("..", "x"), ("made_up", "a/b"), ("_queue", "x"), ("made_up", ""), ("C:", "x"), ("made_up", "..")] {
        assert_eq!(sw_job::write::create(&jobs, character, job_id, inputs()).unwrap_err(), format!("{character}/{job_id} is not a name a job can have"));
    }
    std::fs::write(jobs.join("project.json"), "{}").unwrap();
    assert!(sw_job::write::create(&jobs, "made_up", "other", inputs()).unwrap_err().starts_with("this jobs folder has a project;"));
    assert!(!jobs.join("made_up").join("other").exists(), "a refused job leaves nothing behind");
    std::fs::remove_dir_all(&jobs).unwrap();
}

/// A write leaves the numbers it does not change as they were, to the last digit (serde_json reads
/// some floats one off without `float_roundtrip`; Python's pixelize entries came back changed).
#[test]
fn a_write_keeps_every_digit_of_the_numbers_it_does_not_touch() {
    let floats = ["0.9438202247191011", "1.0105263157894737", "0.9613733905579399", "0.9572649572649573", "1.0651872399445215"];
    let meta = format!("{{\"inputs\": {{}}, \"stages\": {{\"pixelize:E/walk\": {{\"status\": \"done\", \"resample\": [{}]}}}}, \"provenance\": []}}", floats.join(", "));
    let root = std::env::temp_dir().join(format!("sw-digits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("job.json"), meta).unwrap();
    sw_job::write::set_stage(&root, "select:E/walk", "done", Map::new()).unwrap();
    let text = std::fs::read_to_string(root.join("job.json")).unwrap();
    for f in floats {
        assert!(text.contains(f), "{f} was changed:\n{text}");
    }
    std::fs::remove_dir_all(root).unwrap();
}
