//! The extract stage (ffmpeg) on made-up clips against Python's `stages.extract` (OpenCV) on the same clips and
//! jobs (golden written by rust/parity/make_extract_golden.py). Frames are compared by their pixels; the contact
//! sheet by its pixels outside the number labels (Pillow draws those with its own font). Needs the ffmpeg program.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sw_frames::contact::label_boxes;
use sw_frames::cv::Img;
use sw_gen::video;
use sw_job::Job;

/// A fresh folder under the system temp folder, removed when dropped.
struct Tmp(std::path::PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("sw_extract_parity_{}_{name}", std::process::id()));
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

fn golden() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/extract")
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

/// The generator's `masked_digest`: sha256 of shape (int64 h, w, 3) and the RGB bytes, boxes blacked out.
fn digest(path: &Path, boxes: &[(usize, usize, usize, usize)]) -> String {
    let img = Img::read(path).unwrap();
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
    hex(&b)
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            out.push(p.strip_prefix(base).unwrap().to_path_buf());
        }
    }
}

fn describe(dir: &Path, root: &Path) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if !dir.exists() {
        return out;
    }
    let n = std::fs::read_dir(dir.join("extracted")).map(|d| d.filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "png")).count()).unwrap_or(0);
    let mut files = vec![];
    walk(dir, dir, &mut files);
    for rel in files {
        let p = dir.join(&rel);
        let key = rel.to_string_lossy().replace('\\', "/");
        let v = if key == "contact_sheet.png" {
            json!(format!("sheet {}", digest(&p, &label_boxes(n, 8, 128))))
        } else if key.ends_with(".png") {
            json!(format!("pixels {}", digest(&p, &[])))
        } else if key.ends_with(".json") {
            let mut data: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            if let Some(s) = data.get("source").and_then(Value::as_str) {
                data["source"] = json!(relative(s, root));
            }
            data
        } else {
            json!(format!("bytes {}", hex(&std::fs::read(&p).unwrap())))
        };
        out.insert(key, v);
    }
    out
}

fn relative(s: &str, root: &Path) -> String {
    Path::new(s).strip_prefix(root).unwrap_or_else(|_| panic!("{s} is not inside {}", root.display())).to_string_lossy().replace('\\', "/")
}

fn sorted(v: &Value) -> BTreeMap<String, Value> {
    v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[test]
fn extract_matches_python() {
    assert!(video::ffmpeg_version().is_some(), "this test needs the ffmpeg program on the PATH (or SPRITEWAFFLE_FFMPEG)");
    let g = golden();
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(g.join("extract.json")).unwrap()).unwrap();
    assert_eq!(cases.len(), 12);
    for c in &cases {
        let name = c["name"].as_str().unwrap();
        let tmp = Tmp::new(name);
        let base = tmp.0.join("assets");
        copy_tree(&g.join(name).join("assets"), &base);
        let root = base.join(c["job"].as_str().unwrap().replace('/', std::path::MAIN_SEPARATOR_STR));
        let job = Job::open(&root).unwrap();
        let (facing, action) = (c["args"]["facing"].as_str().unwrap(), c["args"]["action"].as_str().unwrap());
        let args = Map::from_iter([
            ("video".to_string(), json!(g.join("clips").join(c["clip"].as_str().unwrap()).display().to_string())),
            ("facing".to_string(), json!(facing)),
            ("action".to_string(), json!(action)),
        ]);
        let got = video::extract(&job, &args);
        match (&got, c.get("error")) {
            (Ok(rep), None) => {
                let mut rep = rep.clone();
                rep["source"] = json!(relative(rep["source"].as_str().unwrap(), &root));
                assert_eq!(sorted(&rep), sorted(&c["result"]), "{name}: report");
            }
            (Err(e), Some(py)) => println!("{name}: refused as Python did. Rust: {} | Python: {py}", e.message),
            (got, py) => panic!("{name}: Rust {got:?}, Python {py:?}"),
        }
        let meta = Job::open(&root).unwrap().meta;
        let mut stage = meta["stages"].get(format!("extract:{facing}/{action}")).cloned().unwrap_or(Value::Null);
        if let Some(o) = stage.as_object_mut() {
            assert!(o.remove("time").is_some(), "{name}: stage time");
        }
        assert_eq!(stage, c["stage"], "{name}: stage");
        let inputs = json!({"facing": meta["inputs"].get("facing"), "action": meta["inputs"].get("action")});
        assert_eq!(inputs, c["inputs"], "{name}: inputs");
        let prov: Vec<Value> = meta["provenance"].as_array().unwrap().iter().map(|p| {
            let mut p = p.clone();
            let src = Path::new(p["source"].as_str().unwrap()).file_name().unwrap().to_string_lossy().into_owned();
            p["source"] = json!(src);
            p
        }).collect();
        assert_eq!(json!(prov), c["provenance"], "{name}: provenance");
        let want: BTreeMap<String, Value> = sorted(&c["files"]);
        let have = describe(&root.join("03_actions").join(facing).join(action), &root);
        assert_eq!(have.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: files");
        for (k, v) in &want {
            assert_eq!(&have[k], v, "{name}: {k}");
        }
    }
}

/// Extracting the same clip again leaves the frame files as they are: what was made from them stays current.
#[test]
fn extracting_again_keeps_unchanged_frames() {
    assert!(video::ffmpeg_version().is_some(), "this test needs the ffmpeg program");
    let g = golden();
    let tmp = Tmp::new("again_kept");
    let base = tmp.0.join("assets");
    copy_tree(&g.join("tagged709/assets"), &base);
    let root = base.join("hero").join("tagged709");
    let job = Job::open(&root).unwrap();
    let args = Map::from_iter([
        ("video".to_string(), json!(g.join("clips/tagged709.mp4").display().to_string())),
        ("facing".to_string(), json!("E")),
        ("action".to_string(), json!("walk")),
    ]);
    video::extract(&job, &args).unwrap();
    let frame = root.join("03_actions/E/walk/extracted/00003.png");
    let before = std::fs::metadata(&frame).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    // a second extract, from the job's own copy of the clip this time
    let mut again = args.clone();
    again.insert("video".into(), json!(root.join("03_actions/E/walk/raw.mp4").display().to_string()));
    video::extract(&job, &again).unwrap();
    assert_eq!(std::fs::metadata(&frame).unwrap().modified().unwrap(), before);
}
