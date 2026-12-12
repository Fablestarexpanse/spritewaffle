//! The painted styles' post-processing against cv2 and Python (`spritewaffle/pixel/smooth.py`), golden written by
//! rust/parity/make_smooth_golden.py: raw little-endian arrays, compared to the bit.

use std::path::{Path, PathBuf};

use serde_json::Value;
use sw_frames::{cv, smooth};
use sw_pixel::Rgba;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/smooth")
}

fn bytes(spec: &Value) -> Vec<u8> {
    std::fs::read(golden().join(spec[0].as_str().unwrap())).unwrap()
}

fn shape(spec: &Value) -> Vec<usize> {
    spec[2].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect()
}

/// The generator's `formula`: a big made-up picture both sides compute.
fn formula(shape: &[usize]) -> Vec<f32> {
    let (h, w, cn) = hwc(shape);
    let mut out = Vec::with_capacity(h * w * cn);
    for y in 0..h {
        for x in 0..w {
            for c in 0..cn {
                let zero = (x / 13 + y / 11) % 3 == 0;
                out.push(if zero { 0.0 } else { ((x * 7919 + y * 104729 + c * 31) % 1000) as f32 * 0.255f32 });
            }
        }
    }
    out
}

fn f32s(spec: &Value) -> Vec<f32> {
    if spec[0] == "formula" {
        return formula(&shape(spec));
    }
    bytes(spec).chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// The generator's `digest` of values given as unsigned integers.
fn sum64(vals: impl Iterator<Item = u64>) -> u64 {
    vals.enumerate().fold(0u64, |acc, (i, v)| acc.wrapping_add(v.wrapping_mul(2 * i as u64 + 1)))
}

/// Our values against the golden output: its bytes, or for a big one its checksum.
fn check_f32(ours: &[f32], spec: &Value) -> Option<String> {
    match spec[0].as_str().unwrap().strip_prefix("sum64:") {
        Some(want) => {
            let got = sum64(ours.iter().map(|v| v.to_bits() as u64));
            (got.to_string() != want || ours.len() != shape(spec).iter().product::<usize>()).then(|| format!("checksum {got}, Python {want}"))
        }
        None => first_diff(ours, &f32s(spec), bits),
    }
}

fn check_u8(ours: &[u8], spec: &Value) -> Option<String> {
    match spec[0].as_str().unwrap().strip_prefix("sum64:") {
        Some(want) => {
            let got = sum64(ours.iter().map(|&v| v as u64));
            (got.to_string() != want || ours.len() != shape(spec).iter().product::<usize>()).then(|| format!("checksum {got}, Python {want}"))
        }
        None => first_diff(ours, &bytes(spec), |a, b| a == b),
    }
}

/// A frame as `frames.video.load` gives it: RGB becomes opaque RGBA.
fn frame(spec: &Value) -> Rgba {
    let (h, w, cn) = hwc(&shape(spec));
    let raw = bytes(spec);
    let px = if cn == 4 { raw } else { raw.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
    Rgba { w, h, px }
}

fn first_diff<T: PartialEq + std::fmt::Debug + Copy>(ours: &[T], theirs: &[T], same: impl Fn(T, T) -> bool) -> Option<String> {
    if ours.len() != theirs.len() {
        return Some(format!("{} values, Python {}", ours.len(), theirs.len()));
    }
    let bad: Vec<usize> = (0..ours.len()).filter(|&i| !same(ours[i], theirs[i])).collect();
    bad.first().map(|&i| format!("{} of {} differ; first at {i}: {:?} vs {:?}", bad.len(), ours.len(), ours[i], theirs[i]))
}

fn bits(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

/// (h, w, channels) of a picture array.
fn hwc(s: &[usize]) -> (usize, usize, usize) {
    (s[0], s[1], s.get(2).copied().unwrap_or(1))
}

#[test]
fn smooth_matches_opencv_and_python() {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(golden().join("cases.json")).unwrap()).unwrap();
    let cases = manifest["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 62);
    let mut failed = vec![];
    for c in cases {
        let (name, ins, outs) = (c["name"].as_str().unwrap(), &c["inputs"], &c["outputs"]);
        let diff = match c["kind"].as_str().unwrap() {
            "area" => {
                let (h, w, cn) = hwc(&shape(&ins["src"]));
                let (dh, dw, _) = hwc(&shape(&outs["dst"]));
                check_f32(&cv::resize_area_f32(&f32s(&ins["src"]), w, h, cn, dw, dh), &outs["dst"])
            }
            "cubic" => {
                let (h, w, cn) = hwc(&shape(&ins["src"]));
                let (dh, dw, _) = hwc(&shape(&outs["dst"]));
                check_f32(&cv::resize_cubic_f32(&f32s(&ins["src"]), w, h, cn, dw, dh), &outs["dst"])
            }
            "process" => {
                let p = &c["params"];
                let frames: Vec<Rgba> = (0..ins.as_object().unwrap().len()).map(|i| frame(&ins[format!("frame{i}")])).collect();
                let target = p["target_height"].as_u64().unwrap() as usize;
                match smooth::process(&frames, target, p["despill"] == "all", p["green_gaps"].as_bool().unwrap()) {
                    Err(e) if p["error"].as_str() == Some(e.as_str()) => None,
                    Err(e) => Some(format!("error {e:?}")),
                    Ok(_) if p.get("error").is_some() => Some("no error".into()),
                    Ok((_, k)) if k.to_bits() != p["scale"].as_f64().unwrap().to_bits() => Some(format!("scale {k}, Python {}", p["scale"])),
                    Ok((art, _)) => art.iter().enumerate().find_map(|(i, a)| {
                        let spec = &outs[format!("art{i}")];
                        let (h, w, _) = hwc(&shape(spec));
                        if (a.w, a.h) != (w, h) {
                            return Some(format!("art{i} is {} x {}, Python {w} x {h}", a.w, a.h));
                        }
                        check_u8(&a.px, spec).map(|d| format!("art{i}: {d}"))
                    }),
                }
            }
            other => panic!("unknown kind {other}"),
        };
        if let Some(d) = diff {
            failed.push(format!("{name}: {d}"));
        }
    }
    assert!(failed.is_empty(), "{} cases differ:\n{}", failed.len(), failed.join("\n"));
}
