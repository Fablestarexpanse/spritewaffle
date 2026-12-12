//! The select stage on made-up jobs against Python's `stages.select` on the same (golden written by
//! rust/parity/make_frames_golden.py, in the sw-frames crate).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sw_gen::clip;
use sw_job::Job;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap();
    }
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn select_writes_what_python_writes() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sw-frames/tests/golden");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("frames.json")).unwrap()).unwrap();
    for (n, case) in golden["stage"].as_array().unwrap().iter().enumerate() {
        let tmp = std::env::temp_dir().join(format!("sw-select-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let root = tmp.join("hero").join("v1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("job.json"), json!({"character": "hero", "job_id": "v1", "inputs": {"description": "a hero"}, "stages": {}, "provenance": []}).to_string()).unwrap();
        let action = case["action"].as_str().unwrap();
        let dir = root.join("03_actions").join("E").join(action);
        copy_dir(&golden_dir.join("clips").join(case["clip"].as_str().unwrap()), &dir.join("extracted"));
        if let Some(report) = case.get("action_report") {
            std::fs::write(dir.join("action_report.json"), report.to_string()).unwrap();
        }
        let raw = case["raw"].as_str().unwrap();
        if !raw.is_empty() {
            let digest = sha256(raw.as_bytes());
            let kept = if case["source"] == "changed" { format!("{raw}!") } else { raw.to_string() };
            std::fs::write(dir.join("raw.mp4"), kept).unwrap();
            std::fs::write(dir.join("extracted").join("extraction_report.json"), json!({"clip_source": {"name": "raw.mp4", "sha256": digest}}).to_string()).unwrap();
        }
        // a set left from an earlier pick of the same size goes: Python removes its folder first
        if let Some(first) = case["files"][0].as_str() {
            let set = dir.join(first.split('/').next().unwrap());
            std::fs::create_dir_all(&set).unwrap();
            std::fs::write(set.join("099_src00099.png"), b"stale").unwrap();
        }
        let mut args = case["args"].as_object().unwrap().clone();
        args.insert("facing".into(), json!("E"));
        args.insert("action".into(), json!(action));
        let job = Job::open(&root).unwrap();
        let got = clip::select(&job, &args);
        let label = format!("{action} {}", case["args"]);
        if let Some(error) = case.get("error") {
            assert_eq!(got.unwrap_err().message, error.as_str().unwrap(), "{label}");
            assert!(!dir.join("selection_report.json").exists(), "{label}: nothing written");
            continue;
        }
        let returned = got.unwrap();
        let written: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("selection_report.json")).unwrap()).unwrap();
        assert_eq!(written, case["report"], "{label}: selection_report.json");
        assert_eq!(returned, written, "{label}: the task's result is the report");
        let mut entry = Job::open(&root).unwrap().stages()[format!("select:E/{action}")].clone();
        entry.as_object_mut().unwrap().remove("time");
        assert_eq!(entry, case["stage"], "{label}: stage entry");
        let mut files: Vec<String> = Vec::new();
        for set in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("selected_")) {
            for f in std::fs::read_dir(&set).unwrap() {
                let f: PathBuf = f.unwrap().path();
                files.push(format!("{}/{}", set.file_name().unwrap().to_string_lossy(), f.file_name().unwrap().to_string_lossy()));
            }
        }
        files.sort();
        assert_eq!(json!(files), case["files"], "{label}: files");
        // a picked frame is the extracted frame, pixel for pixel
        let first = &case["report"]["sets"].as_object().unwrap().values().next().unwrap()[0];
        let source = first["source"].as_u64().unwrap();
        let set = case["files"][0].as_str().unwrap().split('/').next().unwrap();
        let a = sw_frames::cv::Img::read(&dir.join(set).join(format!("000_src{source:05}.png"))).unwrap();
        let b = sw_frames::cv::Img::read(&dir.join("extracted").join(format!("{source:05}.png"))).unwrap();
        assert_eq!(a, b, "{label}: picked frame");
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}

#[test]
fn select_refuses_what_python_refuses() {
    let tmp = std::env::temp_dir().join(format!("sw-select-refuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("job.json"), json!({"inputs": {}, "stages": {}, "provenance": []}).to_string()).unwrap();
    let job = Job::open(&tmp).unwrap();
    let args = |v: Value| v.as_object().unwrap().clone();
    assert_eq!(clip::select(&job, &args(json!({}))).unwrap_err().message, "facing/action unknown: pass --facing/--action or run extract first");
    assert_eq!(clip::select(&job, &args(json!({"facing": "E", "action": "../x"}))).unwrap_err().message, "Facing and action must each be a single name.");
    assert_eq!(clip::select(&job, &args(json!({"facing": "E", "action": "walk"}))).unwrap_err().message, "no extracted frames for E/walk: extract the clip first");
    std::fs::remove_dir_all(&tmp).unwrap();
}
