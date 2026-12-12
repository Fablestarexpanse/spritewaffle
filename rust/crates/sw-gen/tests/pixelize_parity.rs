//! The pixelize stage on made-up jobs against Python's `stages.pixel` on the same jobs (golden written by
//! rust/parity/make_pixelize_golden.py): every file under 04_pixel (JSON to the byte, indices.npy to the
//! byte, PNGs to the pixel), palette.json, the stage entry and the provenance.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};
use sw_gen::{pixel, profile};
use sw_job::Job;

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

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Every file under `root` as the golden records it.
fn outputs(root: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(dir) = std::fs::read_dir(root) else { return };
    for e in dir {
        let p = e.unwrap().path();
        if p.is_dir() {
            outputs(&p, base, out);
            continue;
        }
        let rel = p.strip_prefix(base).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let v = match p.extension().and_then(|e| e.to_str()) {
            Some("json") => std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n"), // as Python's read_text
            Some("png") => {
                let img = pixel::read_png(&p).unwrap();
                let mut bytes: Vec<u8> = [img.h as i64, img.w as i64, 4].iter().flat_map(|v| v.to_le_bytes()).collect();
                bytes.extend_from_slice(&img.px);
                format!("pixels {}", sha256(&bytes))
            }
            _ => format!("bytes {}", sha256(&std::fs::read(&p).unwrap())),
        };
        out.insert(rel, v);
    }
}

#[test]
fn pixelize_writes_what_python_writes() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/pixelize");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("pixelize.json")).unwrap()).unwrap();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-pixelize-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let jobs = tmp.join("jobs");
        copy_tree(&golden_dir.join(name), &jobs);
        let root = std::fs::read_dir(jobs.join("hero")).unwrap().map(|e| e.unwrap().path()).find(|p| p.file_name().unwrap() != "base").unwrap();
        let text = std::fs::read_to_string(root.join("job.json")).unwrap();
        std::fs::write(root.join("job.json"), text.replace("<BASE>", &jobs.join("hero/base").display().to_string().replace('\\', "\\\\"))).unwrap();

        let profiles = tmp.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        let prof = match &case["profile"] {
            Value::Null => profile::Profile::default(),
            p => {
                std::fs::write(profiles.join("tiny.json"), p.to_string()).unwrap();
                profile::resolve(Some("tiny"), &profiles).unwrap()
            }
        };
        let job = Job::open(&root).unwrap();
        let got = pixel::pixelize(&job, &prof, case["args"].as_object().unwrap());

        let mut files = BTreeMap::new();
        outputs(&root.join("04_pixel"), &root.join("04_pixel"), &mut files);
        let want: BTreeMap<String, String> = case["files"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect();
        assert_eq!(files.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: the files written");
        for (k, v) in &want {
            assert_eq!(&files[k], v, "{name}: {k}");
        }
        if case["any_error"] == true {
            assert!(got.is_err(), "{name}: stops (the operating system words the error)"); // the files above say how far it got
        } else if let Some(error) = case.get("error") {
            assert_eq!(got.unwrap_err().message, error.as_str().unwrap(), "{name}");
        } else {
            got.unwrap_or_else(|e| panic!("{name}: {}", e.message));
            let meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
            let mut entry = meta["stages"]["pixelize:E/walk"].clone();
            entry.as_object_mut().unwrap().remove("time");
            assert_eq!(entry, case["stage"], "{name}: the stage entry");
            assert_eq!(meta["provenance"], case["provenance"], "{name}: provenance");
        }
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = json!(null);
    }
}
