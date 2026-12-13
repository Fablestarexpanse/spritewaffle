//! The sheet import on made-up sheets against Python's queue stage and `sheet_import.import_sheet` (golden written by
//! rust/parity/make_sheet_golden.py): the same stand-in SAM 3 hands back the same masks, and the result or refusal,
//! what was sent, the job's inputs, stages and provenance and every file in the job must be the same, described as
//! the generator describes Python's.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::Digest;
use sw_gen::{pixel, sheet_import};
use sw_job::Job;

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

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() { walk(&p, out) } else { out.push(p) }
    }
}

/// A take's time stamp in its file name, as the generator masks it.
fn unstamp(rel: &str) -> String {
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let Some((stem, ext)) = name.rsplit_once('.') else { return rel.into() };
    let parts: Vec<&str> = stem.split('_').collect();
    let is_num = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let cut = (0..parts.len().saturating_sub(1)).find(|&i| is_num(parts[i], 8) && is_num(parts[i + 1], 6)
        && (i + 2 == parts.len() || (i + 3 == parts.len() && parts[i + 2].bytes().all(|b| b.is_ascii_digit()))));
    match cut {
        Some(i) => format!("{dir}/{}_STAMP.{ext}", parts[..i].join("_")),
        None => rel.into(),
    }
}

fn files(d: &Path) -> Value {
    let mut all = Vec::new();
    walk(d, &mut all);
    let rel = |p: &Path| p.strip_prefix(d).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
    all.sort_by_key(|p| rel(p));
    let mut out = Map::new();
    for p in all {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if name == "job.json" {
            continue;
        }
        let key = unstamp(&rel(&p));
        if name.ends_with(".png") {
            out.insert(key, json!(label(&p)));
        } else if name == "index.json" {
            let list: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
            let masked: Vec<Value> = list.as_array().unwrap().iter().map(|t| {
                Value::Object(t.as_object().unwrap().iter().map(|(k, v)| (k.clone(), if k == "take" || k == "kept" { json!("STAMP") } else { v.clone() })).collect())
            }).collect();
            out.insert(key, json!(masked));
        } else if name.ends_with(".json") {
            out.insert(key, serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap());
        } else {
            out.insert(key, json!(hex(&std::fs::read(&p).unwrap())));
        }
    }
    Value::Object(out)
}

/// Paths as the generator writes them: the sheets' folder as <GIVES>, the job as <JOB>, the case as <BASE>, `/`.
fn normal(v: &Value, gives: &Path, root: &Path, base: &Path) -> Value {
    let mut raw = v.to_string();
    for (b, name) in [(gives, "<GIVES>"), (root, "<JOB>"), (base, "<BASE>")] {
        let plain = b.display().to_string().replace('/', "\\");
        for k in [plain.replace('\\', "\\\\"), plain.clone(), plain.replace('\\', "/")] {
            let enc = serde_json::to_string(&k).unwrap();
            raw = raw.replace(&enc[1..enc.len() - 1], name);
        }
    }
    serde_json::from_str(&raw.replace("\\\\", "/")).unwrap()
}

#[test]
fn sheet_import_matches_python() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("sheet");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("sheet.json")).unwrap()).unwrap();
    let gives = dir.join("gives");
    let mut failures = Vec::new();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-sheet-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let folder = tmp.join(name);
        copy_tree(&dir.join("cases").join(name), &folder);
        let root = folder.join("made_up").join("j1");
        let mut args = case["args"].as_object().unwrap().clone();
        if let Some(img) = args.get("image").and_then(Value::as_str) {
            let swapped = img.replace("<GIVES>", &gives.display().to_string().replace('\\', "/"));
            args.insert("image".into(), json!(swapped));
        }
        let mut stand_in = StandIn { gives_dir: gives.clone(), gives: case["gives"].as_array().unwrap().iter().map(|g| g.as_str().unwrap().to_string()).collect(), calls: vec![] };
        let out = match sheet_import::import(&Job::open(&root).unwrap(), &mut stand_in, &args) {
            Ok(v) => v,
            Err(f) => json!({"error": f.message, "retry": f.retry}),
        };
        let mut meta: Value = serde_json::from_slice(&std::fs::read(root.join("job.json")).unwrap()).unwrap();
        for s in meta["stages"].as_object_mut().unwrap().values_mut() {
            if s["time"] != "2026-01-01T00:00:00" {
                s["time"] = json!("TIME");
            }
        }
        let got = normal(&json!({"out": out, "calls": stand_in.calls, "inputs": meta["inputs"], "stages": meta["stages"],
                                  "provenance": meta["provenance"], "files": files(&root)}), &gives, &root, &folder);
        for part in ["out", "calls", "inputs", "stages", "provenance", "files"] {
            if got[part] != case["result"][part] {
                failures.push(format!("{name}: {part}\n  rust:   {}\n  python: {}", got[part], case["result"][part]));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
    assert!(golden.as_array().unwrap().len() >= 21);
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}
