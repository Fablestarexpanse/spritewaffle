//! The OpenCV pieces of the sheet import against cv2's own outputs (golden from parity/make_sheet_cv_golden.py).

use std::path::Path;

use serde_json::Value;
use sha2::Digest;
use sw_frames::cv::{self, Img};

fn golden() -> (std::path::PathBuf, Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/sheet_cv");
    let text = std::fs::read_to_string(dir.join("cv.json")).unwrap();
    (dir, serde_json::from_str(&text).unwrap())
}

fn sha(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn mask(dir: &Path, name: &str) -> (Vec<bool>, usize, usize) {
    let img = Img::read(&dir.join(name)).unwrap();
    (img.px.chunks_exact(img.cn).map(|p| p[0] > 127).collect(), img.w, img.h)
}

#[test]
fn resizes_match_cv2() {
    let (dir, g) = golden();
    for case in g["resize"].as_array().unwrap() {
        let img = Img::read(&dir.join(case["in"].as_str().unwrap())).unwrap();
        assert_eq!(img.cn, 4);
        let (dw, dh) = (case["size"][0].as_u64().unwrap() as usize, case["size"][1].as_u64().unwrap() as usize);
        let out = match case["how"].as_str().unwrap() {
            "lanczos4" => cv::resize_lanczos4(&img, dw, dh),
            _ => cv::resize_area_to(&img, dw, dh),
        };
        assert_eq!(sha(&out.px), case["out"].as_str().unwrap(), "{case}");
    }
}

#[test]
fn blur_matches_cv2() {
    let (dir, g) = golden();
    for case in g["blur"].as_array().unwrap() {
        let (on, w, h) = mask(&dir, case["in"].as_str().unwrap());
        let b = cv::gaussian3_06(&on.iter().map(|&o| f32::from(u8::from(o))).collect::<Vec<_>>(), w, h);
        let bytes: Vec<u8> = b.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(sha(&bytes), case["out"].as_str().unwrap(), "blur {case}");
        let alpha: Vec<u8> = b.iter().map(|v| (v * 255.0) as u8).collect();
        assert_eq!(sha(&alpha), case["alpha"].as_str().unwrap(), "alpha {case}");
    }
}

#[test]
fn components_match_cv2() {
    let (dir, g) = golden();
    for case in g["components"].as_array().unwrap() {
        let (on, w, h) = mask(&dir, case["in"].as_str().unwrap());
        let (labels, parts) = cv::components8(&on, w, h);
        let bytes: Vec<u8> = labels.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(sha(&bytes), case["labels"].as_str().unwrap(), "labels {}", case["in"]);
        let stats: Vec<Value> = parts.iter().map(|p| serde_json::json!([p.left, p.top, p.width, p.height, p.area])).collect();
        assert_eq!(Value::from(stats), case["stats"], "stats {}", case["in"]);
        let centres: Vec<Value> = parts.iter().map(|p| serde_json::json!([p.centre.0, p.centre.1])).collect();
        assert_eq!(Value::from(centres), case["centres"], "centres {}", case["in"]);
    }
}
