//! A drawing turned into an anchor must be the picture Python's `redraw._anchor_picture` makes.
//! Golden files: `rust/parity/make_put_golden.py`.

use std::path::Path;

use serde_json::Value;
use sw_edit::anchor::{anchor_png, anchor_rgb, ANCHOR};
use sw_edit::{Doc, Op};

fn rgb_of(png_bytes: &[u8]) -> Vec<u8> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height, info.color_type, info.bit_depth), (ANCHOR, ANCHOR, png::ColorType::Rgb, png::BitDepth::Eight));
    buf.truncate(info.buffer_size());
    buf
}

fn doc(case: &Value) -> Doc {
    let mut doc = Doc::new(case["width"].as_u64().unwrap() as u32, case["height"].as_u64().unwrap() as u32).unwrap();
    for p in case["pixels"].as_array().unwrap() {
        let n: Vec<i64> = p.as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
        let colour = [n[2] as u8, n[3] as u8, n[4] as u8, n[5] as u8];
        let op = Op::Stroke { points: vec![[n[0] as i32, n[1] as i32]], colour, size: 1, pixel_perfect: false, mirror: Default::default() };
        doc.apply(&op, "test").unwrap();
    }
    doc
}

#[test]
fn a_drawing_becomes_the_anchor_python_makes() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(golden.join("anchors.json")).unwrap()).unwrap();
    let cases = cases.as_object().unwrap();
    assert_eq!(cases.len(), 3);
    for (name, case) in cases {
        let doc = doc(case);
        let (rgb, zoom) = anchor_rgb(&doc).unwrap();
        assert_eq!(zoom as u64, case["zoom"].as_u64().unwrap(), "{name}: zoom");
        let want = rgb_of(&std::fs::read(golden.join(format!("anchor_{name}.png"))).unwrap());
        let differ = rgb.chunks(3).zip(want.chunks(3)).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{name}: {differ} pixels differ from Python");
        assert_eq!(rgb_of(&anchor_png(&doc).unwrap().0), rgb, "{name}: the PNG holds the same picture");
    }
}

#[test]
fn an_empty_or_oversized_drawing_is_refused() {
    assert!(anchor_rgb(&Doc::new(8, 8).unwrap()).unwrap_err().starts_with("the drawing is empty"));
    let mut tall = Doc::new(4, 1000).unwrap();
    tall.apply(&Op::Fill { at: [0, 0], colour: [1, 2, 3, 255], everywhere: false }, "test").unwrap();
    assert_eq!(anchor_rgb(&tall).unwrap_err(), "the drawn figure is 4 x 1000; an anchor takes at most 1843 x 921");
}
