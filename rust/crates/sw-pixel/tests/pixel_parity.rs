//! The pixelizer must give Python's pixel art: the same grid, palette and indices, to the bit.
//! Golden: `rust/parity/make_pixel_golden.py` (made-up clips). Each step is compared on its own, so a
//! difference shows where it starts.

use std::path::{Path, PathBuf};

use serde_json::Value;
use sw_pixel::palette::{self, Cells};
use sw_pixel::pipeline::{self, Palette, Params};
use sw_pixel::{grid, np, Rgba};

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/pixel")
}

/// A PNG as RGBA (an RGB file gets alpha 255).
fn read(path: &Path) -> Rgba {
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap())).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    let px = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        other => panic!("{other:?} in {}", path.display()),
    };
    Rgba { w: info.width as usize, h: info.height as usize, px }
}

fn sha(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}

fn triples(v: &Value) -> Vec<[f64; 3]> {
    v.as_array().unwrap().iter().map(|c| { let f = floats(c); [f[0], f[1], f[2]] }).collect()
}

fn params(kw: &Value) -> Params {
    let mut p = Params::default();
    p.palette = match &kw["palette"] {
        Value::Array(list) => Palette::Fixed(pipeline::colours(&list.iter().map(|c| c.as_str().unwrap().to_string()).collect::<Vec<_>>()).unwrap()),
        n => Palette::Size(n.as_u64().unwrap() as usize),
    };
    if let Some(base) = kw.get("base_palette") {
        p.base_palette = Some(pipeline::colours(&base.as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect::<Vec<_>>()).unwrap());
    }
    p.pixel_size = kw.get("pixel_size").and_then(Value::as_u64).map(|v| v as usize);
    p.target_height = kw.get("target_height").and_then(Value::as_u64).map(|v| v as usize);
    p.looped = kw.get("loop").and_then(Value::as_bool).unwrap_or(false);
    p.outline = kw.get("outline").and_then(Value::as_str).unwrap_or("none").into();
    p.despill_all = kw.get("despill").and_then(Value::as_str).unwrap_or("all") == "all";
    p.green_gaps = kw.get("green_gaps").and_then(Value::as_bool).unwrap_or(false);
    p
}

#[test]
fn every_clip_pixelizes_as_in_python() {
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(folder().join("pixel.json")).unwrap()).unwrap();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut paths: Vec<PathBuf> = std::fs::read_dir(folder().join(name)).unwrap().map(|e| e.unwrap().path()).collect();
        paths.sort();
        let frames: Vec<Rgba> = paths.iter().map(|p| read(p)).collect();
        let p = params(&case["params"]);

        let keyed: Vec<Rgba> = frames.iter().map(|f| pipeline::ensure_rgba(f, p.despill_all, p.green_gaps)).collect();
        for (i, (k, want)) in keyed.iter().zip(case["keyed"].as_array().unwrap()).enumerate() {
            assert_eq!(sha(&k.px), want.as_str().unwrap(), "{name}: keyed frame {i}");
        }
        assert_eq!(grid::edge_profile(&keyed, true), floats(&case["ex"]), "{name}: column edges");
        assert_eq!(grid::edge_profile(&keyed, false), floats(&case["ey"]), "{name}: row edges");
        let det = grid::detect(&keyed);
        let want = &case["detected"];
        assert_eq!((det.size as u64, det.ox as u64, det.oy as u64, det.score, det.confident),
                   (want["size"].as_u64().unwrap(), want["ox"].as_u64().unwrap(), want["oy"].as_u64().unwrap(), want["score"].as_f64().unwrap(), want["confident"].as_bool().unwrap()),
                   "{name}: detected grid");

        let res = pipeline::pixelize(&frames, &p).unwrap();
        let g = &case["grid"];
        assert_eq!((res.grid.size as u64, res.grid.ox as u64, res.grid.oy as u64, res.grid.source),
                   (g["size"].as_u64().unwrap(), g["ox"].as_u64().unwrap(), g["oy"].as_u64().unwrap(), g["source"].as_str().unwrap()), "{name}: grid");
        assert_eq!(res.resample, case["resample"].as_f64().unwrap(), "{name}: resample");
        assert_eq!((res.w as u64, res.h as u64), (case["w"].as_u64().unwrap(), case["h"].as_u64().unwrap()), "{name}: size");

        if let Some(small_hash) = case.get("small") {
            let mut scaled = keyed.clone();
            if (res.resample - 1.0).abs() > 0.01 {
                let (w, h) = (keyed[0].w as f64, keyed[0].h as f64);
                let size = (((w * res.resample).round_ties_even() as usize).max(1), ((h * res.resample).round_ties_even() as usize).max(1));
                scaled = keyed.iter().map(|f| pipeline::resize_nearest(f, size.0, size.1)).collect();
            }
            let small: Vec<Rgba> = scaled.iter().map(|f| grid::downscale(f, res.grid.size, res.grid.ox, res.grid.oy, 0.5)).collect();
            assert_eq!(sha(&small.iter().flat_map(|f| f.px.clone()).collect::<Vec<_>>()), small_hash.as_str().unwrap(), "{name}: downscaled cells");
            if let Some(sal) = case.get("saliency") {
                let alpha: Vec<Vec<bool>> = small.iter().map(|f| f.px.chunks_exact(4).map(|c| c[3] > 0).collect()).collect();
                let lab: Vec<Vec<[f64; 3]>> = small.iter().map(pipeline::frame_lab).collect();
                let cells = Cells { lab: &lab, alpha: &alpha, w: res.w, h: res.h };
                assert_eq!(palette::saliency_weights(&cells), floats(sal), "{name}: saliency weights");
                let Palette::Size(k) = p.palette else { unreachable!() };
                assert_eq!(palette::fit(&cells, k, true, 0), triples(&case["merged"]), "{name}: fitted palette (k-means {:?})", triples(&case["kmeans"]).len());
            }
        }
        let pal: Vec<Vec<u64>> = res.palette.iter().map(|c| c.iter().map(|v| *v as u64).collect()).collect();
        assert_eq!(serde_json::json!(pal), case["palette"], "{name}: palette");
        for (f, (got, want)) in res.indices.iter().zip(case["indices"].as_array().unwrap()).enumerate() {
            let want: Vec<i32> = want.as_array().unwrap().iter().map(|v| v.as_i64().unwrap() as i32).collect();
            let off = got.iter().zip(&want).filter(|(a, b)| a != b).count();
            assert_eq!(off, 0, "{name}: frame {f}: {off} of {} cells differ", want.len());
        }
        let _ = np::median(&[]);
    }
}

/// Real clips, on this machine only: `SW_PIXEL_REAL` names a file written by a scratch script that runs
/// Python's pixelizer on every clip's selected frames (a fitted palette, and the job's fixed one with an
/// outline and the green-gap key). Run with `cargo test --release -p sw-pixel -- --ignored real_clips`.
#[test]
#[ignore]
fn real_clips_pixelize_as_in_python() {
    let file = std::env::var("SW_PIXEL_REAL").expect("SW_PIXEL_REAL names Python's results on the real clips");
    let clips: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let (mut runs, mut off) = (0, Vec::new());
    for clip in clips.as_array().unwrap() {
        let frames: Vec<Rgba> = clip["frames"].as_array().unwrap().iter().map(|p| read(Path::new(p.as_str().unwrap()))).collect();
        for (name, run) in clip["runs"].as_object().unwrap() {
            let mut p = Params { target_height: Some(48), looped: clip["loop"].as_bool().unwrap(), ..Params::default() };
            if name == "fixed" {
                p.palette = Palette::Fixed(pipeline::colours(&clip["fixed"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect::<Vec<_>>()).unwrap());
                p.outline = "dark_1px".into();
                p.green_gaps = true;
            }
            let r = pipeline::pixelize(&frames, &p).unwrap();
            let idx: Vec<u8> = r.indices.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            let got = serde_json::json!({"grid": [r.grid.size, r.grid.ox, r.grid.oy, r.grid.source], "resample": r.resample,
                "palette": r.palette, "indices": sha(&idx), "shape": [r.indices.len(), r.h, r.w]});
            if &got != run {
                off.push(format!("{} ({name})", clip["frames"][0].as_str().unwrap()));
            }
            runs += 1;
        }
    }
    println!("{runs} runs on {} real clips", clips.as_array().unwrap().len());
    assert!(off.is_empty(), "{} differ:\n{}", off.len(), off.join("\n"));
}

/// Weighted k-means on random clouds, among them ones where only the fourth start finds Python's answer.
#[test]
fn kmeans_finds_what_python_finds() {
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(folder().join("kmeans.json")).unwrap()).unwrap();
    let cases = cases.as_array().unwrap();
    assert!(cases.iter().filter(|c| c["fourth_start_matters"] == true).count() >= 3, "the golden keeps clouds where every start counts");
    for (i, c) in cases.iter().enumerate() {
        let x = triples(&c["x"]);
        let got = palette::kmeans(&x, &floats(&c["w"]), c["k"].as_u64().unwrap() as usize, 0);
        assert_eq!(got, triples(&c["out"]), "cloud {i}");
    }
}
