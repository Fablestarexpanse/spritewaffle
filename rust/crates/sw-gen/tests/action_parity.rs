//! The action stage on made-up jobs against Python's `generate.action` (golden written by
//! rust/parity/make_action_golden.py): the same stand-in ComfyUI hands back the same pose pictures and clips, and the
//! report or refusal, what was sent, the job's stages and provenance and every file left must be the same, described
//! as the generator describes Python's.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::Digest;
use sw_gen::{action, pixel};

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>()[..16].to_string()
}

fn label(path: &Path) -> String {
    let img = pixel::read_png(path).unwrap();
    let mut data = format!("{}x{}", img.w, img.h).into_bytes();
    data.extend(&img.px);
    hex(&data)
}

fn sheet(path: &Path, boxes: &[(usize, usize, usize, usize)]) -> String {
    let img = sw_frames::cv::Img::read(path).unwrap();
    let mut px = img.rgb();
    for &(x0, y0, x1, y1) in boxes {
        for y in y0..=y1.min(img.h - 1) {
            for x in x0..=x1.min(img.w - 1) {
                px[(y * img.w + x) * 3..(y * img.w + x) * 3 + 3].fill(0);
            }
        }
    }
    let mut b: Vec<u8> = [img.h as i64, img.w as i64, 3].iter().flat_map(|v| v.to_le_bytes()).collect();
    b.extend(px);
    sha2::Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect()
}

struct StandIn {
    gives_dir: PathBuf,
    gives: Vec<String>,
    calls: Vec<Value>,
}

impl sw_gen::still::Render for StandIn {
    fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path) -> Result<Value, String> {
        self.calls.push(json!({"slot": slot, "values": values}));
        let name = self.gives.get(self.calls.len() - 1).ok_or("the stand-in has nothing more to give")?.clone();
        std::fs::create_dir_all(out).unwrap();
        std::fs::copy(self.gives_dir.join(&name), out.join(&name)).unwrap();
        Ok(json!({"slot": slot, "prompt_id": format!("p-{}", self.calls.len()), "values": values, "files": [out.join(&name).display().to_string()]}))
    }
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        // a failed render's download folder: Python leaves it, Rust clears it (as its still runner does)
        let leftover = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.') && n.to_string_lossy().ends_with("_tmp"));
        if leftover {
            continue;
        }
        if p.is_dir() { walk(&p, base, out) } else { out.push(p) }
    }
}

/// Every file in the action folder, as the generator describes them.
fn files(d: &Path) -> Value {
    let mut all = Vec::new();
    walk(d, d, &mut all);
    let rel = |p: &Path| p.strip_prefix(d).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    all.sort_by_key(|p| rel(p));
    let mut out = Map::new();
    for p in all {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let ext = p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        if p.parent().unwrap().file_name().unwrap() == "takes" {
            if name == "index.json" {
                let list: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
                let masked: Vec<Value> = list.as_array().unwrap().iter().map(|t| {
                    Value::Object(t.as_object().unwrap().iter().map(|(k, v)| (k.clone(), if k == "take" || k == "kept" { json!("STAMP") } else { v.clone() })).collect())
                }).collect();
                out.insert("takes/index.json".into(), json!(masked));
            } else {
                out.insert(format!("takes/take:{}", hex(&std::fs::read(&p).unwrap())), json!("clip"));
            }
        } else if name == "contact_sheet.png" {
            // its frame numbers are drawn in each side's own font: blacked out, as in extract_parity
            let n = std::fs::read_dir(d.join("extracted")).map(|r| r.filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
            out.insert(rel(&p), json!(format!("sheet {}", sheet(&p, &sw_frames::contact::label_boxes(n, 8, 128)))));
        } else if ext == "png" {
            out.insert(rel(&p), json!(label(&p)));
        } else if ext == "json" {
            out.insert(rel(&p), serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap());
        } else {
            out.insert(rel(&p), json!(hex(&std::fs::read(&p).unwrap())));
        }
    }
    Value::Object(out)
}

fn normal(v: &Value, root: &Path, bases: &Path) -> Value {
    let mut raw = serde_json::to_string(v).unwrap();
    for (base, name) in [(root, "<JOB>"), (bases, "<BASES>")] {
        let plain = base.display().to_string();
        for k in [plain.replace('\\', "\\\\"), plain.clone(), plain.replace('\\', "/")] {
            let escaped = serde_json::to_string(&k).unwrap();
            raw = raw.replace(&escaped[1..escaped.len() - 1], name);
        }
    }
    serde_json::from_str(&raw.replace("\\\\", "/")).unwrap()
}

#[test]
fn the_action_stage_does_what_python_does() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/action");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("action.json")).unwrap()).unwrap();
    let mut failures = Vec::new();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-action-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (folder, bases, profiles) = (tmp.join(name), tmp.join("bases"), tmp.join("profiles"));
        copy_tree(&golden_dir.join("bases"), &bases);
        copy_tree(&golden_dir.join("cases").join(name), &folder);
        std::fs::create_dir_all(&profiles).unwrap();
        let root = folder.join("made_up").join("j1");
        let mut metas = vec![root.join("job.json")];
        walk(&bases, &bases, &mut metas);
        for m in metas.iter().filter(|m| m.file_name().unwrap() == "job.json") {
            let text = std::fs::read_to_string(m).unwrap().replace("<BASES>", &bases.display().to_string().replace('\\', "/"));
            std::fs::write(m, text).unwrap();
        }
        let gives = case["gives"].as_array().unwrap().iter().map(|g| g.as_str().unwrap().to_string()).collect();
        let mut stand_in = StandIn { gives_dir: golden_dir.join("gives"), gives, calls: vec![] };
        let mut args = case["args"].as_object().unwrap().clone();
        args.insert("facing".into(), case["facing"].clone());
        args.insert("action".into(), case["action"].clone());
        let job = sw_job::Job::open(&root).unwrap();
        let out = match action::action(&job, &profiles, &mut stand_in, &args) {
            Ok(v) => v,
            Err(f) => json!({"error": f.message, "retry": f.retry}),
        };
        let mut meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
        for s in meta["stages"].as_object_mut().unwrap().values_mut() {
            if s["time"] != "2026-01-01T00:00:00" {
                s["time"] = json!("TIME");
            }
        }
        let mut calls = stand_in.calls;
        if !case["args"].as_object().unwrap().contains_key("seed") {
            for c in calls.iter_mut() {
                c["values"]["seed"] = json!("SEED");
            }
            for p in meta["provenance"].as_array_mut().unwrap() {
                if p.get("values").is_some_and(|v| v.get("seed").is_some()) {
                    p["values"]["seed"] = json!("SEED");
                }
            }
        }
        let d = root.join("03_actions").join(case["facing"].as_str().unwrap()).join(case["action"].as_str().unwrap());
        let got = normal(&json!({"out": out, "calls": calls, "stages": meta["stages"], "provenance": meta["provenance"], "inputs": meta["inputs"],
                                 "files": if d.exists() { files(&d) } else { Value::Null }}), &root, &bases);
        for part in ["out", "calls", "stages", "provenance", "inputs", "files"] {
            if got[part] != case["result"][part] {
                failures.push(format!("{name}: {part}\n  rust:   {}\n  python: {}", got[part], case["result"][part]));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
    assert!(golden.as_array().unwrap().len() >= 18);
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}
