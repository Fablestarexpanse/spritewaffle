//! The mirror, sway and flow stages on made-up jobs against Python's (`stages.mirror_action`; the worker's sway
//! task: `sway.make`, `stages.qa`, `stages.export`; `stages.flow_transfer`), golden written by rust/parity/make_actions_golden.py. Every file
//! the stage writes is described by content as the generator describes Python's. Receipts hash the frame files by
//! their bytes, and this app's PNG and JSON bytes differ from Python's: those digests are checked against the
//! files this app wrote, the rest of each receipt as Python wrote it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sw_gen::{flow, mirror, pixel, profile::Profile, sheet, sway};
use sw_job::Job;

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("sw_actions_parity_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn shaped(shape: &[usize], values: impl Iterator<Item = u8>) -> String {
    let mut b: Vec<u8> = shape.iter().flat_map(|v| (*v as i64).to_le_bytes()).collect();
    b.extend(values);
    hex(&b)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn describe(root: &Path) -> BTreeMap<String, Value> {
    let mut files = vec![];
    walk(root, &mut files);
    let mut out = BTreeMap::new();
    for p in files {
        let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if rel == "job.json" {
            continue;
        }
        let v = if name.ends_with(".json") || name.ends_with(".receipt") {
            serde_json::from_str(std::fs::read_to_string(&p).unwrap().trim_start_matches('\u{feff}')).unwrap()
        } else if ["_preview.gif", "_preview.png", ".aseprite", ".lock"].iter().any(|s| name.ends_with(s)) {
            json!("present")
        } else if name == "contact_sheet.png" {
            // its numbers are Pillow's font: the label corner of every cell (up to "999") is left out
            let mut img = pixel::read_png(&p).unwrap();
            for y in 0..img.h {
                for x in 0..img.w {
                    if y % 128 < 15 && x % 128 < 29 {
                        img.px[(y * img.w + x) * 4..][..4].fill(0);
                    }
                }
            }
            json!(format!("sheet {}", shaped(&[img.h, img.w, 4], img.px.chunks_exact(4).flat_map(|c| if c[3] == 0 { [0; 4] } else { [c[0], c[1], c[2], c[3]] }))))
        } else if name.ends_with(".png") {
            let img = pixel::read_png(&p).unwrap();
            json!(format!("pixels {}", shaped(&[img.h, img.w, 4], img.px.chunks_exact(4).flat_map(|c| if c[3] == 0 { [0; 4] } else { [c[0], c[1], c[2], c[3]] }))))
        } else if name.ends_with(".npy") {
            let (shape, values) = sheet::read_npy_ints(&p).unwrap().unwrap();
            json!(format!("values {}", shaped(&shape, values.iter().flat_map(|v| v.to_le_bytes()))))
        } else {
            json!(format!("bytes {}", hex(&std::fs::read(&p).unwrap())))
        };
        out.insert(rel, v);
    }
    out
}

/// A receipt's input digests of files under 04_pixel: checked here against the files this app wrote, then
/// blanked so the rest compares with Python's receipt.
fn settle_receipt(v: &mut Value, root: &Path, dir: &Path, ours: bool) {
    let check = |files: Option<&mut Value>, base: &Path, only: Option<&str>| {
        let Some(files) = files.and_then(Value::as_object_mut) else { return };
        for (rel, digest) in files.iter_mut() {
            if only.is_some_and(|o| !rel.starts_with(o)) {
                continue;
            }
            if ours {
                let bytes = std::fs::read(base.join(rel)).unwrap_or_else(|_| panic!("{rel} is in a receipt but not on disk"));
                assert_eq!(digest.as_str(), Some(hex(&bytes).as_str()), "the receipt's digest of {rel}");
            }
            *digest = json!("*");
        }
    };
    check(v.pointer_mut("/inputs/files"), root, Some("04_pixel/"));
    check(v.get_mut("outputs"), dir, None);
}

fn profile(name: &str) -> Profile {
    let mut p = Profile { name: name.into(), cell_size: 32, sprite_height_px: 24, ..Profile::default() };
    if name == "no-mirror" {
        p.mirror_allowed = false;
    }
    p
}

#[test]
fn mirror_sway_and_flow_match_python() {
    let g = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/actions");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(g.join("actions.json")).unwrap()).unwrap();
    assert_eq!(cases.len(), 32);
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let tmp = Tmp::new(name);
        let base = tmp.0.join("assets");
        copy_tree(&g.join(name).join("assets"), &base);
        let root = base.join(c["job"].as_str().unwrap().replace('/', std::path::MAIN_SEPARATOR_STR));
        let before = describe(&root);
        let job = Job::open(&root).unwrap();
        let prof = profile(c["profile"].as_str().unwrap());
        let args = c["args"].as_object().unwrap().clone();
        let got = match c["stage"].as_str().unwrap() {
            "mirror" => mirror::mirror(&job, &prof, &args),
            "flow" => flow::flow(&job, &prof, &args),
            "export" => sw_gen::export::export(&job, &prof, &args),
            _ => sway::task(&job, &prof, &args),
        };
        match (&got, c.get("error")) {
            (Ok(v), None) => {
                // export answers with the paths it wrote: kept relative to the job, as the generator keeps them
                let text = v.to_string().replace(&json!(format!("{}\\", root.display())).to_string().trim_matches('"').to_string(), "").replace("\\\\", "/");
                assert_eq!(&serde_json::from_str::<Value>(&text).unwrap(), &c["result"], "{name}: result")
            }
            (Err(e), Some(py)) => {
                let py = py.as_str().unwrap();
                assert_eq!(e.message, py.split_once(": ").unwrap().1, "{name}: message");
            }
            (got, py) => panic!("{name}: Rust {got:?}, Python {py:?}"),
        }
        let meta = Job::open(&root).unwrap().meta;
        let stages: Map<String, Value> = meta["stages"].as_object().unwrap().iter().map(|(k, v)| {
            let mut v = v.clone();
            v.as_object_mut().unwrap().remove("time");
            (k.clone(), v)
        }).collect();
        assert_eq!(Value::Object(stages), c["stages"], "{name}: stages");
        assert_eq!(meta["inputs"], c["inputs"], "{name}: inputs");
        let after = describe(&root);
        let removed: Vec<&String> = before.keys().filter(|k| !after.contains_key(*k)).collect();
        assert_eq!(json!(removed), c["removed"], "{name}: removed");
        let mut changed: BTreeMap<String, Value> = after.into_iter().filter(|(k, v)| before.get(k) != Some(v)).collect();
        let mut want: BTreeMap<String, Value> = c["files"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        // a receipt sits beside its action's folder: `06_export/S/.sway.png.receipt` -> `06_export/S/sway/`
        let folder = |k: &str| {
            let (parent, file) = k.rsplit_once('/').unwrap();
            root.join(parent).join(file.trim_start_matches('.').split('.').next().unwrap())
        };
        for (k, v) in changed.iter_mut() {
            if k.ends_with(".receipt") {
                settle_receipt(v, &root, &folder(k), true);
            }
        }
        for (k, v) in want.iter_mut() {
            if k.ends_with(".receipt") {
                settle_receipt(v, &root, &folder(k), false);
            }
        }
        // a receipt Rust wrote over Python's with only the blanked digests changed is no change for Python
        changed.retain(|k, v| !(k.ends_with(".receipt") && !want.contains_key(k) && before.get(k).is_some_and(|b| {
            let mut b = b.clone();
            settle_receipt(&mut b, &root, &root, false);
            &b == v
        })));
        assert_eq!(changed.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: files written");
        for (k, v) in &want {
            assert_eq!(&changed[k], v, "{name}: {k}");
        }
    }
}
