//! The DIS optical flow port against OpenCV 4.10 (golden from `rust/parity/make_dis_golden.py`): every value
//! bit for bit, the sign of zero included.

use std::path::{Path, PathBuf};

use serde_json::Value;
use sw_frames::cv::{self, Img};
use sw_frames::dis;

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/dis")
}

fn bytes(spec: &Value) -> Vec<u8> {
    std::fs::read(golden().join(spec[0].as_str().unwrap())).unwrap()
}

fn shape(spec: &Value) -> Vec<usize> {
    spec[2].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect()
}

fn f32s(spec: &Value) -> Vec<f32> {
    bytes(spec).chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn i32s(spec: &Value) -> Vec<i32> {
    bytes(spec).chunks_exact(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

fn i16s(spec: &Value) -> Vec<i16> {
    bytes(spec).chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

/// The first differing value, as "index: ours vs OpenCV's", and how many differ.
fn first_diff<T: PartialEq + std::fmt::Debug + Copy>(ours: &[T], theirs: &[T], same: impl Fn(T, T) -> bool) -> Option<String> {
    assert_eq!(ours.len(), theirs.len(), "lengths");
    let bad: Vec<usize> = (0..ours.len()).filter(|&i| !same(ours[i], theirs[i])).collect();
    bad.first().map(|&i| format!("{} of {} differ; first at {i}: {:?} vs {:?}", bad.len(), ours.len(), ours[i], theirs[i]))
}

fn bits(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

#[test]
fn dis_matches_opencv() {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(golden().join("cases.json")).unwrap()).unwrap();
    let cases = manifest["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 40);
    let mut failures = Vec::new();
    for case in cases {
        let (kind, name, ins, outs, params) = (case["kind"].as_str().unwrap(), case["name"].as_str().unwrap(), &case["inputs"], &case["outputs"], &case["params"]);
        let diff = match kind {
            "resize_area" => {
                let s = shape(&ins["src"]);
                let (dw, dh) = (params["w"].as_u64().unwrap() as usize, params["h"].as_u64().unwrap() as usize);
                let out = cv::resize_area_to(&Img::new(s[1], s[0], 1, bytes(&ins["src"])), dw, dh);
                first_diff(&out.px, &bytes(&outs["dst"]), |a, b| a == b)
            }
            "gradient" => {
                let s = shape(&ins["src"]);
                let (dx, dy) = dis::spatial_gradient(&bytes(&ins["src"]), s[1], s[0]);
                first_diff(&dx, &i16s(&outs["dx"]), |a, b| a == b).or_else(|| first_diff(&dy, &i16s(&outs["dy"]), |a, b| a == b))
            }
            "linear" => {
                let s = shape(&ins["src"]);
                let cn = s.get(2).copied().unwrap_or(1);
                let (dw, dh) = (params["w"].as_u64().unwrap() as usize, params["h"].as_u64().unwrap() as usize);
                let out = dis::resize_linear(&f32s(&ins["src"]), s[1], s[0], cn, dw, dh);
                first_diff(&out, &f32s(&outs["dst"]), bits)
            }
            "remap" => {
                let s = shape(&ins["src"]);
                let out = dis::remap_linear(&f32s(&ins["src"]), s[1], s[0], &f32s(&ins["mx"]), &f32s(&ins["my"]));
                first_diff(&out, &f32s(&outs["dst"]), bits)
            }
            "refine" => {
                let s = shape(&ins["i0"]);
                let (mut u, mut v) = (f32s(&ins["u"]), f32s(&ins["v"]));
                let mut p = dis::Refine::dis(5);
                p.epsilon = params["epsilon"].as_f64().unwrap() as f32;
                dis::refine(&bytes(&ins["i0"]), &bytes(&ins["i1"]), s[1], s[0], &mut u, &mut v, &p).unwrap();
                first_diff(&u, &f32s(&outs["u"]), bits).or_else(|| first_diff(&v, &f32s(&outs["v"]), bits))
            }
            "dis" => {
                let s = shape(&ins["frames"]);
                let (n, h, w) = (s[0], s[1], s[2]);
                let frames = bytes(&ins["frames"]);
                let mut d = dis::Dis::medium();
                d.set_refine_iterations(params["refine"].as_u64().unwrap() as usize);
                let mut flows = Vec::new();
                for f in 1..n {
                    flows.extend(d.calc(&frames[f * w * h..][..w * h], &frames[..w * h], w, h).unwrap());
                }
                first_diff(&flows, &f32s(&outs["flows"]), bits)
            }
            "nearest" => {
                let s = shape(&ins["on"]);
                let on: Vec<bool> = bytes(&ins["on"]).iter().map(|b| *b > 0).collect();
                first_diff(&sw_frames::flowtransfer::nearest_labels(&on, s[1], s[0]), &i32s(&outs["labels"]), |a, b| a == b)
            }
            "warp" => {
                use sw_frames::cv::Img;
                use sw_frames::flowtransfer as ft;
                let s = shape(&ins["clip"]);
                let (n, h, w, cn) = (s[0], s[1], s[2], s[3]);
                let px = bytes(&ins["clip"]);
                let clip: Vec<Img> = (0..n).map(|i| Img::new(w, h, cn, px[i * w * h * cn..][..w * h * cn].to_vec())).collect();
                let t = shape(&ins["target"]);
                let target = Img::new(t[1], t[0], 4, bytes(&ins["target"]));
                let canvas = case["params"]["canvas"].as_array().map(|c| (c[0].as_u64().unwrap() as usize, c[1].as_u64().unwrap() as usize));
                let masks = ft::masks_of(&clip);
                let flows = ft::backward_flows(&clip, &masks).unwrap();
                let ours: Vec<u8> = ft::warp(&target, &masks, &flows, canvas).unwrap().into_iter().flat_map(|f| f.px).collect();
                first_diff(&ours, &bytes(&outs["frames"]), |a, b| a == b)
            }
            other => panic!("unknown kind {other}"),
        };
        if let Some(d) = diff {
            failures.push(format!("{name}: {d}"));
        }
    }
    assert!(failures.is_empty(), "{} cases differ:\n{}", failures.len(), failures.join("\n"));
}

/// Pictures where OpenCV reads outside its own buffers (and crashes) are refused.
#[test]
fn too_small_is_refused() {
    let mut d = dis::Dis::medium();
    let px = vec![0u8; 40 * 12];
    assert_eq!(d.calc(&px, &px, 40, 12).unwrap_err(), "the clip is too small for optical flow (40 x 12)");
    let px = vec![0u8; 7 * 30];
    assert!(dis::Dis::medium().calc(&px, &px, 7, 30).unwrap_err().contains("12 pixels"));
}
