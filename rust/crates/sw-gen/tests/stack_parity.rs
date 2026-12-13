//! The stack build on made-up prop jobs against Python's queue stage (`stack.stage.set_front`, then `build`; golden
//! written by rust/parity/make_stack_golden.py): the result or refusal, the job's inputs and stages, and every file in
//! 06_export/stack must be the same, described as the generator describes Python's (JSON as text, PNGs by their
//! pixels, the turntable by each shown frame and its duration).

use std::path::Path;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sw_gen::{profile::Profile, stack};

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            copy_tree(&p, &to.join(p.file_name().unwrap()));
        } else {
            std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap();
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// sha256 of shape (int64 h, w, 4) and the RGBA bytes, unseen colour zeroed (the generator's `rgba_digest`).
fn rgba_digest(w: usize, h: usize, px: &[u8]) -> String {
    let mut b: Vec<u8> = [h as i64, w as i64, 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    b.extend(px.chunks_exact(4).flat_map(|p| if p[3] == 0 { [0, 0, 0, 0] } else { [p[0], p[1], p[2], p[3]] }));
    hex(&b)
}

/// Each shown frame of a GIF (alike neighbours merged) with its duration, and the loop.
fn gif_preview(path: &Path) -> Value {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut dec = opts.read_info(std::fs::File::open(path).unwrap()).unwrap();
    let (w, h) = (dec.width() as usize, dec.height() as usize);
    let mut canvas = vec![0u8; w * h * 4];
    let mut shown: Vec<(String, i64)> = vec![];
    while let Some(f) = dec.read_next_frame().unwrap() {
        let saved = canvas.clone();
        let (l, t, fw, fh) = (f.left as usize, f.top as usize, f.width as usize, f.height as usize);
        for y in 0..fh {
            for x in 0..fw {
                let s = (y * fw + x) * 4;
                if f.buffer[s + 3] > 0 {
                    let d = ((t + y) * w + l + x) * 4;
                    canvas[d..d + 4].copy_from_slice(&f.buffer[s..s + 4]);
                }
            }
        }
        let (d, ms) = (rgba_digest(w, h, &canvas), f.delay as i64 * 10);
        match shown.last_mut() {
            Some(last) if last.0 == d => last.1 += ms,
            _ => shown.push((d, ms)),
        }
        match f.dispose {
            gif::DisposalMethod::Background => (0..fh).for_each(|y| canvas[((t + y) * w + l) * 4..((t + y) * w + l + fw) * 4].fill(0)),
            gif::DisposalMethod::Previous => canvas = saved,
            _ => {}
        }
    }
    let loop_ = match dec.repeat() {
        gif::Repeat::Infinite => Some(0),
        gif::Repeat::Finite(0) => None,
        gif::Repeat::Finite(n) => Some(n as u32),
    };
    json!({"loop": loop_, "frames": shown.into_iter().map(|(d, ms)| json!([d, ms])).collect::<Vec<_>>()})
}

fn files(d: &Path) -> Value {
    let mut all: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()).collect();
    all.sort();
    let mut out = Map::new();
    for p in all {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let v = match p.extension().unwrap().to_str().unwrap() {
            "json" => json!(std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n")),
            "gif" => gif_preview(&p),
            _ => {
                let img = sw_gen::pixel::read_png(&p).unwrap();
                json!(format!("pixels {}", rgba_digest(img.w, img.h, &img.px)))
            }
        };
        out.insert(name, v);
    }
    Value::Object(out)
}

fn normal(v: &Value, root: &Path, bases: &Path) -> Value {
    let mut raw = serde_json::to_string(v).unwrap();
    for (base, name) in [(root, "<JOB>"), (bases, "<BASE>")] {
        let plain = base.display().to_string();
        for k in [plain.replace('\\', "\\\\"), plain.clone(), plain.replace('\\', "/")] {
            let escaped = serde_json::to_string(&k).unwrap();
            raw = raw.replace(&escaped[1..escaped.len() - 1], name);
        }
    }
    serde_json::from_str(&raw.replace("\\\\", "/")).unwrap()
}

#[test]
fn the_stack_build_does_what_python_does() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("stack");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("stack.json")).unwrap()).unwrap();
    let mut failures = Vec::new();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-stack-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let folder = tmp.join(name);
        copy_tree(&golden_dir.join("cases").join(name), &folder);
        let root = folder.join("made_up").join("j1");
        let p = &case["profile"];
        let profile = Profile { palette: p.get("palette").cloned().unwrap_or(json!(16)),
                                despill: p.get("despill").and_then(Value::as_str).unwrap_or("all").into(), ..Profile::default() };
        let job = sw_job::Job::open(&root).unwrap();
        let out = match stack::task(&job, &profile, case["args"].as_object().unwrap()) {
            Ok(v) => v,
            Err(f) => json!({"error": f.message, "retry": f.retry}),
        };
        let mut meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
        for s in meta["stages"].as_object_mut().unwrap().values_mut() {
            s["time"] = json!("TIME");
        }
        let d = root.join("06_export").join("stack");
        let files = if d.exists() { files(&d) } else { Value::Null };
        let got = normal(&json!({"out": out, "inputs": meta["inputs"], "stages": meta["stages"], "files": files}), &root, &folder);
        for part in ["out", "inputs", "stages", "files"] {
            if got[part] == case["result"][part] {
                continue;
            }
            match (got[part].as_object(), case["result"][part].as_object()) {
                (Some(g), Some(py)) if part == "files" => {
                    let keys: std::collections::BTreeSet<&String> = g.keys().chain(py.keys()).collect();
                    for k in keys.into_iter().filter(|k| g.get(*k) != py.get(*k)) {
                        failures.push(format!("{name}: {k}\n  rust:   {}\n  python: {}", g.get(k).unwrap_or(&Value::Null), py.get(k).unwrap_or(&Value::Null)));
                    }
                }
                _ => failures.push(format!("{name}: {part}\n  rust:   {}\n  python: {}", got[part], case["result"][part])),
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
    assert!(golden.as_array().unwrap().len() >= 29);
    assert!(failures.is_empty(), "{} differ:\n{}", failures.len(), failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}
