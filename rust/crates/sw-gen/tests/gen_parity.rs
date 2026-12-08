//! The anchor stage must do what Python's does: the same prompt words, the same camera sentence, the
//! same picture, and the same job.json afterwards. Golden: `rust/parity/make_gen_golden.py`
//! (made-up jobs and a made-up "generated" picture; no ComfyUI).

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_gen::anchor::{self, Render};
use sw_gen::profile::{resolve, Profile};
use sw_gen::{camera, prompt};
use sw_job::Job;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn golden() -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join("gen.json")).unwrap()).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sw_gen_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The golden's made-up profiles, saved as `profiles/<name>.json`.
fn profiles(g: &Value, home: &Path) -> PathBuf {
    let dir = home.join("profiles");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, fields) in g["profiles"].as_object().unwrap() {
        std::fs::write(dir.join(format!("{name}.json")), fields.to_string()).unwrap();
    }
    dir
}

fn pixels(path: &Path) -> (u32, u32, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap())).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb, "{}", path.display());
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

/// In place of ComfyUI: hands back the golden's fixed picture and remembers what it was asked.
struct StandIn {
    calls: Vec<Value>,
    fail: bool,
}

impl Render for StandIn {
    fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path) -> Result<Value, String> {
        self.calls.push(json!({"slot": slot, "values": values}));
        std::fs::create_dir_all(out).unwrap();
        if self.fail {
            return Err("RuntimeError: the GPU fell over".into());
        }
        let file = out.join("ComfyUI_00001_.png");
        std::fs::copy(golden_dir().join("generated.png"), &file).unwrap();
        Ok(json!({"slot": slot, "prompt_id": "p-1", "values": values, "files": [file.display().to_string()]}))
    }
}

#[test]
fn prompts_are_pythons_words() {
    let g = golden();
    let dir = profiles(&g, &scratch("prompts"));
    let cases = g["prompts"].as_array().unwrap();
    assert_eq!(cases.len(), 84);
    for c in cases {
        let profile = resolve(c["profile"].as_str(), &dir).unwrap();
        let (style, kind, words) = (c["style"].as_str().unwrap(), c["asset_type"].as_str().unwrap(), c["description"].as_str().unwrap());
        let got = if kind == "item" { prompt::item_anchor(words, &profile, style) } else { prompt::anchor(words, &profile, style, kind) }.unwrap();
        assert_eq!(got, c["prompt"].as_str().unwrap(), "{style} {} {kind}", profile.name);
    }
}

#[test]
fn camera_sentence_and_snapshot_are_pythons() {
    let g = golden();
    let tmp = scratch("camera");
    let dir = profiles(&g, &tmp);
    for c in g["cameras"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let root = tmp.join(name).join("made_up").join("j1");
        std::fs::create_dir_all(&root).unwrap();
        if !c["project"].is_null() {
            std::fs::write(tmp.join(name).join("project.json"), json!({"camera": c["project"]}).to_string()).unwrap();
        }
        let mut inputs = Map::new();
        if !c["profile"].is_null() {
            inputs.insert("profile".into(), c["profile"].clone());
        }
        if !c["asset"].is_null() {
            inputs.insert("camera".into(), c["asset"].clone());
        }
        std::fs::write(root.join("job.json"), json!({"inputs": inputs, "stages": {}, "provenance": []}).to_string()).unwrap();
        let job = Job::open(&root).unwrap();
        let own = camera::job_profile(&job, &dir);
        assert_eq!(camera::prompt_sentence(&job, &own).unwrap(), c["sentence"].as_str().unwrap(), "{name}");
        assert_eq!(camera::snapshot(&job, &own).unwrap(), c["snapshot"], "{name}");
    }
}

/// Python on Windows records paths with `\`; the Rust side writes `/` (both are read by both).
fn slashes(meta: &mut Value) {
    for p in meta["provenance"].as_array_mut().unwrap() {
        for key in ["output", "files"] {
            match p.get_mut(key) {
                Some(Value::String(s)) => *s = s.replace('\\', "/"),
                Some(Value::Array(list)) => list.iter_mut().for_each(|f| *f = json!(f.as_str().unwrap().replace('\\', "/"))),
                _ => {}
            }
        }
    }
}

fn set_up(case: &Value, tmp: &Path) -> PathBuf {
    let base = tmp.join(case["name"].as_str().unwrap());
    let root = base.join("made_up").join("j1");
    std::fs::create_dir_all(root.join("01_anchor")).unwrap();
    if let Some(project) = case.get("project") {
        std::fs::write(base.join("project.json"), json!({"camera": project}).to_string()).unwrap();
    }
    std::fs::write(root.join("job.json"), serde_json::to_string_pretty(&case["start"]).unwrap()).unwrap();
    if case["old_anchor"] == true {
        std::fs::write(root.join("01_anchor/anchor.png"), b"old anchor").unwrap();
    }
    root
}

#[test]
fn the_stage_leaves_the_job_as_python_does() {
    let g = golden();
    let tmp = scratch("stage");
    let dir = profiles(&g, &tmp);
    let cases = g["stages"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let root = set_up(case, &tmp);
        let job = Job::open(&root).unwrap();
        let args = case["args"].as_object().unwrap();
        assert!(anchor::mine(&job, args), "{name}");
        let profile = resolve(case["profile"].as_str(), &dir).unwrap();
        let mut stand_in = StandIn { calls: vec![], fail: false };
        let dest = anchor::anchor(&job, &profile, &dir, &mut stand_in, args).unwrap_or_else(|f| panic!("{name}: {}", f.message));

        assert_eq!(Value::Array(stand_in.calls), case["sent"], "{name}: what was sent to ComfyUI");
        assert_eq!(pixels(&dest), pixels(&golden_dir().join("anchors").join(format!("{name}.png"))), "{name}: the anchor picture");

        let mut after = Job::open(&root).unwrap().meta;
        assert_eq!(after["stages"]["anchor"]["time"].as_str().unwrap().len(), 19, "{name}");
        after["stages"]["anchor"]["time"] = json!("TIME");
        let mut want = case["after"].clone();
        slashes(&mut want);
        slashes(&mut after); // the entry of the older anchor is Python's
        assert_eq!(after, want, "{name}: job.json");
        assert_ne!(after["stages"]["anchor"]["status"], "approved", "{name}: a person approves, not the stage");

        let mut left: Vec<String> = std::fs::read_dir(root.join("01_anchor")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(json!(left), case["left_in_01_anchor"], "{name}");
        let index = root.join("01_anchor/takes/index.json");
        let mut takes: Value = if index.exists() { serde_json::from_str(&std::fs::read_to_string(index).unwrap()).unwrap() } else { json!([]) };
        for t in takes.as_array_mut().unwrap() {
            assert_eq!(std::fs::read(root.join("01_anchor/takes").join(t["take"].as_str().unwrap())).unwrap(), b"old anchor", "{name}");
            t["take"] = json!("STAMP");
            t["kept"] = json!("STAMP");
        }
        assert_eq!(takes, case["takes"], "{name}: the kept take");
    }
}

#[test]
fn refuses_what_python_refuses() {
    let g = golden();
    let tmp = scratch("refuse");
    let root = tmp.join("made_up").join("j1");
    std::fs::create_dir_all(&root).unwrap();
    let cases = [("no_description", json!({}), json!({})), ("unknown_type", json!({}), json!({"describe": "x", "asset_type": "robot"})),
        ("unknown_style", json!({"style": "oil"}), json!({"describe": "x"}))];
    for (name, inputs, args) in cases {
        std::fs::write(root.join("job.json"), json!({"inputs": inputs, "stages": {}, "provenance": []}).to_string()).unwrap();
        let mut stand_in = StandIn { calls: vec![], fail: false };
        let failed = anchor::anchor(&Job::open(&root).unwrap(), &Profile::default(), &tmp, &mut stand_in, args.as_object().unwrap()).unwrap_err();
        assert_eq!(failed.message, g["refusals"][name].as_str().unwrap(), "{name}");
        assert!(!failed.retry, "{name}: a second try cannot fix it");
        assert!(stand_in.calls.is_empty(), "{name}: nothing was sent to ComfyUI");
    }
}

#[test]
fn a_failed_render_changes_nothing_and_may_be_tried_again() {
    let g = golden();
    let tmp = scratch("failed");
    let case = &g["stages"][1]; // has an approved anchor already
    let root = set_up(case, &tmp);
    let before = std::fs::read(root.join("job.json")).unwrap();
    let mut stand_in = StandIn { calls: vec![], fail: true };
    let failed = anchor::anchor(&Job::open(&root).unwrap(), &Profile::default(), &tmp, &mut stand_in, case["args"].as_object().unwrap()).unwrap_err();
    assert!(failed.retry);
    assert_eq!(std::fs::read(root.join("job.json")).unwrap(), before, "job.json untouched");
    assert_eq!(std::fs::read(root.join("01_anchor/anchor.png")).unwrap(), b"old anchor", "the old anchor is still there");
    assert!(!root.join("01_anchor/.anchor_tmp").exists() && !root.join("01_anchor/takes").exists());
}

#[test]
fn only_plain_anchors_are_taken() {
    let tmp = scratch("mine");
    let root = tmp.join("made_up").join("j1");
    std::fs::create_dir_all(&root).unwrap();
    let job = |inputs: Value| {
        std::fs::write(root.join("job.json"), json!({"inputs": inputs, "stages": {}, "provenance": []}).to_string()).unwrap();
        Job::open(&root).unwrap()
    };
    let yes = |inputs: Value, args: Value| anchor::mine(&job(inputs), args.as_object().unwrap());
    assert!(yes(json!({}), json!({"describe": "a made-up guard"})));
    assert!(yes(json!({"asset_type": "item", "style_ref": "an older one"}), json!({"describe": "a made-up helmet", "seed": 4})));
    for (inputs, args) in [
        (json!({}), json!({})),                                                      // a variant's re-roll, or nothing to draw
        (json!({}), json!({"describe": "x", "image": "c:/made_up.png"})),
        (json!({}), json!({"describe": "x", "style_ref": "c:/made_up"})),
        (json!({}), json!({"describe": "x", "project_reference_id": "r1"})),
        (json!({}), json!({"describe": "x", "project_reference_ids": ["a", "b"]})),
        (json!({}), json!({"describe": "x", "asset_type": "animal"})),
        (json!({"asset_type": "base_body"}), json!({"describe": "x"})),
        (json!({"prompt_writer": "ai"}), json!({"describe": "x"})),
    ] {
        assert!(!yes(inputs.clone(), args.clone()), "{inputs} {args} stays with the Python worker");
    }
}
