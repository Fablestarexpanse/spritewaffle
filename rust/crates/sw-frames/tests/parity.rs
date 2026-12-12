//! Python is the reference. `rust/parity/make_frames_golden.py` writes the pictures, the clips and
//! Python's numbers for them; these tests refuse any difference.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sw_frames::analysis::{frame_diff, is_frozen, motion_energy, sharpness, silhouettes};
use sw_frames::cv::{grey, laplacian_variance, resize_area, Img};
use sw_frames::picker::{self, Picked};

fn golden() -> (PathBuf, Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden");
    let v = serde_json::from_str(&std::fs::read_to_string(dir.join("frames.json")).unwrap()).unwrap();
    (dir, v)
}

#[test]
fn area_resize_grey_and_laplacian_are_opencvs() {
    let (dir, g) = golden();
    for case in g["cv"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let img = Img::read(&dir.join("cv").join(format!("{name}.png"))).unwrap();
        let want = Img::read(&dir.join("cv").join(format!("{name}.small.png"))).unwrap();
        let got = resize_area(&img, case["k"].as_f64().unwrap());
        assert_eq!((got.w, got.h, got.cn), (want.w, want.h, want.cn), "{name}: size");
        let off = got.px.iter().zip(&want.px).filter(|(a, b)| a != b).count();
        assert_eq!(off, 0, "{name}: {off} of {} bytes differ from cv2.resize", want.px.len());

        let rgb = Img::new(img.w, img.h, 3, img.rgb());
        let want_grey = Img::read(&dir.join("cv").join(format!("{name}.grey.png"))).unwrap();
        let g = grey(&rgb);
        assert!(g.iter().zip(want_grey.px.chunks_exact(3)).all(|(a, b)| *a == b[0]), "{name}: grey");
        assert_eq!(laplacian_variance(&g, img.w, img.h), case["laplacian_var"].as_f64().unwrap(), "{name}: Laplacian variance");
    }
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}

fn as_json(p: &Picked) -> Value {
    json!({
        "start": p.start, "end": p.end, "loop_seam": p.loop_seam,
        "keys": p.keys.iter().map(|(k, why)| json!([k, why])).collect::<Vec<_>>(),
        "sets": p.sets.iter().map(|(n, s)| json!([n, s.indices, s.reasons])).collect::<Vec<_>>(),
        "dropped": p.dropped.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
        "warnings": p.warnings,
    })
}

#[test]
fn clip_signals_and_picks_match_python() {
    let (dir, g) = golden();
    for clip in g["clips"].as_array().unwrap() {
        let name = clip["name"].as_str().unwrap();
        let folder = dir.join("clips").join(name);
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).collect();
        paths.sort();
        let frames: Vec<Img> = paths.iter().map(|p| Img::read(p).unwrap()).collect();
        assert_eq!(frames.len() as u64, clip["n"].as_u64().unwrap());

        let masks = silhouettes(&frames, 256);
        assert_eq!(json!([masks[0].w, masks[0].h]), clip["mask_size"], "{name}");
        assert_eq!(json!(masks.iter().map(|m| m.area()).collect::<Vec<_>>()), clip["areas"], "{name}: silhouette areas");
        assert_eq!(motion_energy(&masks), floats(&clip["energy"]), "{name}: motion energy");
        assert_eq!(frame_diff(&frames), floats(&clip["frame_diff"]), "{name}: frame difference");
        assert_eq!(sharpness(&frames), floats(&clip["sharpness"]), "{name}: sharpness");
        let (frozen, diff) = is_frozen(&frames, 1.5);
        assert_eq!(json!([frozen, diff]), clip["frozen"], "{name}: frozen");

        let analysed = picker::analyse(&frames);
        let bad: BTreeMap<String, Value> = analysed.bad.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        assert_eq!(json!(bad), clip["bad"], "{name}: dropped frames");
        for (key, looped, manual) in [("loop", true, None), ("once", false, None), ("manual", false, Some("3, 1,7-9, 999"))] {
            let got = picker::select(&analysed, &[12, 24], looped, manual).unwrap();
            assert_eq!(as_json(&got), clip[key], "{name}: {key}");
        }
    }
}

#[test]
fn frame_lists_are_read_as_python_reads_them() {
    let (_, g) = golden();
    for case in g["parse"].as_array().unwrap() {
        assert_eq!(json!(picker::parse_indices(case[0].as_str().unwrap()).unwrap()), case[1], "{}", case[0]);
    }
    assert_eq!(picker::parse_indices("1,x").unwrap_err(), "\"x\" is not a frame number or a range like 24-48");
    assert_eq!(picker::parse_indices("3-a").unwrap_err(), "\"3-a\" is not a frame number or a range like 24-48");
}

/// Real clips, on this machine only: `SW_FRAMES_REAL` names a file written by a scratch script that runs
/// Python's picker on every extracted clip in the jobs folder. Run with
/// `cargo test --release -p sw-frames -- --ignored real_clips`.
#[test]
#[ignore]
fn real_clips_pick_what_python_picks() {
    let file = std::env::var("SW_FRAMES_REAL").expect("SW_FRAMES_REAL names Python's picks on the real clips");
    let clips: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut off = Vec::new();
    for clip in clips.as_array().unwrap() {
        let dir = PathBuf::from(clip["dir"].as_str().unwrap());
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
        paths.sort();
        let frames: Vec<Img> = paths.iter().map(|p| Img::read(p).unwrap()).collect();
        let analysed = picker::analyse(&frames);
        let mut wrong = Vec::new();
        if analysed.energy != floats(&clip["energy"]) { wrong.push("energy"); }
        if sharpness(&frames) != floats(&clip["sharpness"]) { wrong.push("sharpness"); }
        let (frozen, diff) = is_frozen(&frames, 1.5);
        if json!([frozen, diff]) != clip["frozen"] { wrong.push("frozen"); }
        for (key, looped) in [("loop", true), ("once", false)] {
            if as_json(&picker::select(&analysed, &[12, 24], looped, None).unwrap()) != clip[key] { wrong.push(key); }
        }
        if !wrong.is_empty() {
            off.push(format!("{}: {}", dir.display(), wrong.join(", ")));
        }
    }
    println!("{} real clips checked", clips.as_array().unwrap().len());
    assert!(off.is_empty(), "{} differ:\n{}", off.len(), off.join("\n"));
}
