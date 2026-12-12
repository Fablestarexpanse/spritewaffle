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

/// Timeline replacements pin the sha256 of the frame they replace, and this app's PNG bytes differ from
/// Pillow's: pixelizing again keeps a frame file whose pixels come out the same, and writes the others.
#[test]
fn pixelizing_again_keeps_frame_files_whose_pixels_did_not_change() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/pixelize");
    let tmp = std::env::temp_dir().join(format!("sw-pixelize-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    copy_tree(&golden_dir.join("fit"), &tmp.join("jobs"));
    let root = std::fs::read_dir(tmp.join("jobs/hero")).unwrap().map(|e| e.unwrap().path()).find(|p| p.file_name().unwrap() != "base").unwrap();
    let job = Job::open(&root).unwrap();
    let args = json!({"facing": "E", "action": "walk"}).as_object().unwrap().clone();
    pixel::pixelize(&job, &profile::Profile::default(), &args).unwrap();
    let frames = std::fs::read_dir(root.join("04_pixel/E/walk")).unwrap().map(|e| e.unwrap().path()).find(|p| p.join("frames/002.png").is_file()).unwrap().join("frames");
    let encode = |img: &sw_pixel::Rgba, colour: png::ColorType, compression: png::Compression| -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
        e.set_color(colour);
        e.set_compression(compression);
        let data: Vec<u8> = match colour {
            png::ColorType::Rgb => img.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
            _ => img.px.clone(),
        };
        e.write_header().unwrap().write_image_data(&data).unwrap();
        out
    };
    let cell = |n: &str| pixel::read_png(&frames.join(n)).unwrap();
    let (c0, c1, c2) = (cell("000.png"), cell("001.png"), cell("002.png"));
    let other = encode(&c0, png::ColorType::Rgba, png::Compression::Fastest);
    assert_ne!(other, std::fs::read(frames.join("000.png")).unwrap(), "the test needs other bytes");
    std::fs::write(frames.join("000.png"), &other).unwrap();
    let mut flipped = c1.clone();
    flipped.px.reverse();
    std::fs::write(frames.join("001.png"), encode(&flipped, png::ColorType::Rgba, png::Compression::Fastest)).unwrap();
    std::fs::write(frames.join("002.png"), encode(&c2, png::ColorType::Rgb, png::Compression::Fastest)).unwrap();

    pixel::pixelize(&job, &profile::Profile::default(), &args).unwrap();
    assert_eq!(std::fs::read(frames.join("000.png")).unwrap(), other, "same pixels: the file kept to the byte");
    assert_eq!(cell("001.png"), c1, "other pixels: written again");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(frames.join("002.png")).unwrap())).read_info().unwrap();
    assert_eq!(decoder.info().color_type, png::ColorType::Rgba, "another kind of PNG: written again");
    assert_eq!(cell("002.png"), c2);
    let _ = std::fs::remove_dir_all(&tmp);
}
