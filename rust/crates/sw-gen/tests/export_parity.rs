//! The export stage on made-up jobs against Python's `stages.export` on the same jobs (golden written by
//! rust/parity/make_export_golden.py). Encoders differ in bytes, so every file is described by what it decodes
//! to, the same way the generator describes Python's: sheet JSON as text, receipts by their inputs and output
//! names, PNGs by their pixels, previews by each shown frame and its duration, `.aseprite` with its cels unzipped.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use sw_gen::{export, profile::Profile};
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

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// sha256 of shape (int64 h, w, 4) and the RGBA bytes, unseen colour zeroed (the generator's `rgba_digest`).
fn rgba_digest(w: usize, h: usize, px: &[u8]) -> String {
    let mut b: Vec<u8> = [h as i64, w as i64, 4].iter().flat_map(|v| v.to_le_bytes()).collect();
    b.extend(px.chunks_exact(4).flat_map(|p| if p[3] == 0 { [0, 0, 0, 0] } else { [p[0], p[1], p[2], p[3]] }));
    hex(&b)
}

fn push(shown: &mut Vec<(String, i64)>, d: String, ms: i64) {
    match shown.last_mut() {
        Some(last) if last.0 == d => last.1 += ms,
        _ => shown.push((d, ms)),
    }
}

fn shown_json(loop_: Option<u32>, shown: Vec<(String, i64)>) -> Value {
    json!({"loop": loop_, "frames": shown.into_iter().map(|(d, ms)| json!([d, ms])).collect::<Vec<_>>()})
}

fn gif_preview(path: &Path) -> Value {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut dec = opts.read_info(std::fs::File::open(path).unwrap()).unwrap();
    let (w, h) = (dec.width() as usize, dec.height() as usize);
    let mut canvas = vec![0u8; w * h * 4];
    let mut shown = vec![];
    while let Some(f) = dec.read_next_frame().unwrap() {
        let saved = canvas.clone();
        let (l, t, fw, fh) = (f.left as usize, f.top as usize, f.width as usize, f.height as usize);
        for y in 0..fh {
            for x in 0..fw {
                let s = (y * fw + x) * 4;
                if f.buffer[s + 3] > 0 {
                    let d = ((t + y) * w + l + x) * 4;
                    canvas[d..d + 4].copy_from_slice(&f.buffer[s..s + 4]);
                }
            }
        }
        push(&mut shown, rgba_digest(w, h, &canvas), f.delay as i64 * 10);
        match f.dispose {
            gif::DisposalMethod::Background => (0..fh).for_each(|y| canvas[((t + y) * w + l) * 4..((t + y) * w + l + fw) * 4].fill(0)),
            gif::DisposalMethod::Previous => canvas = saved,
            _ => {}
        }
    }
    let loop_ = match dec.repeat() {
        gif::Repeat::Infinite => Some(0),
        gif::Repeat::Finite(0) => None,
        gif::Repeat::Finite(n) => Some(n as u32),
    };
    shown_json(loop_, shown)
}

fn apng_preview(path: &Path) -> Value {
    let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = dec.read_info().unwrap();
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    let actl = reader.info().animation_control.unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let mut canvas = vec![0u8; w * h * 4];
    let mut shown = vec![];
    for i in 0..actl.num_frames {
        reader.next_frame(&mut buf).unwrap();
        let fc = reader.info().frame_control.unwrap();
        assert_eq!(reader.output_color_type().0, png::ColorType::Rgba);
        assert_eq!(fc.blend_op, png::BlendOp::Source, "only whole-frame replacement is composed here");
        let saved = canvas.clone();
        let (l, t, fw, fh) = (fc.x_offset as usize, fc.y_offset as usize, fc.width as usize, fc.height as usize);
        for y in 0..fh {
            canvas[((t + y) * w + l) * 4..((t + y) * w + l + fw) * 4].copy_from_slice(&buf[y * fw * 4..(y + 1) * fw * 4]);
        }
        let den = if fc.delay_den == 0 { 100.0 } else { fc.delay_den as f64 };
        push(&mut shown, rgba_digest(w, h, &canvas), (fc.delay_num as f64 / den * 1000.0).round_ties_even() as i64);
        match fc.dispose_op {
            png::DisposeOp::Background => (0..fh).for_each(|y| canvas[((t + y) * w + l) * 4..((t + y) * w + l + fw) * 4].fill(0)),
            png::DisposeOp::Previous if i > 0 => canvas = saved,
            png::DisposeOp::Previous => canvas.fill(0),
            png::DisposeOp::None => {}
        }
    }
    shown_json(Some(actl.num_plays), shown)
}

fn aseprite_digest(path: &Path) -> String {
    let b = std::fs::read(path).unwrap();
    let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as usize;
    let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize;
    let mut out = b[4..128].to_vec();
    let mut o = 128;
    for _ in 0..u16_at(6) {
        let end = o + u32_at(o);
        out.extend_from_slice(&b[o + 4..o + 16]);
        let mut c = o + 16;
        while c < end {
            let (size, kind) = (u32_at(c), u16_at(c + 4));
            let data = &b[c + 6..c + size];
            out.extend_from_slice(&(kind as u16).to_le_bytes());
            if kind == 0x2005 {
                out.extend_from_slice(&data[..20]);
                out.extend(miniz_oxide::inflate::decompress_to_vec_zlib(&data[20..]).unwrap());
            } else {
                out.extend_from_slice(data);
            }
            c += size;
        }
        o = end;
    }
    hex(&out)
}

fn describe(root: &Path, base: &Path, out: &mut BTreeMap<String, Value>) {
    for e in std::fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            describe(&p, base, out);
            continue;
        }
        let rel = p.strip_prefix(base).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let name = rel.rsplit('/').next().unwrap().to_string();
        let v = if name.ends_with(".receipt") {
            let r: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            let mut r = r.as_object().unwrap().clone();
            let mut keys: Vec<String> = r["outputs"].as_object().unwrap().keys().cloned().collect();
            keys.sort();
            r.insert("outputs".into(), json!(keys));
            Value::Object(r)
        } else if name.ends_with(".lock") {
            json!("lock")
        } else if name.ends_with(".json") {
            json!(std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n"))
        } else if name.ends_with("_preview.gif") {
            gif_preview(&p)
        } else if name.ends_with("_preview.png") {
            apng_preview(&p)
        } else if name.ends_with(".png") {
            let img = sw_gen::pixel::read_png(&p).unwrap();
            json!(format!("pixels {}", rgba_digest(img.w, img.h, &img.px)))
        } else if name.ends_with(".aseprite") {
            json!(format!("aseprite {}", aseprite_digest(&p)))
        } else {
            panic!("unexpected file {rel}")
        };
        out.insert(rel, v);
    }
}

/// The painted style has more than 255 colours: Pillow's GIF is lossy there, so only its timing is compared.
fn timing_only(preview: &Value) -> Value {
    json!({"loop": preview["loop"], "ms": preview["frames"].as_array().unwrap().iter().map(|f| f[1].clone()).collect::<Vec<_>>()})
}

#[test]
fn export_writes_what_python_writes() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/export");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("export.json")).unwrap()).unwrap();
    let profile = Profile { name: "std-24".into(), cell_size: 32, sprite_height_px: 24, ..Profile::default() };
    let mut mismatches = vec![];
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw_export_parity_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        copy_tree(&golden_dir.join(name).join("assets"), &tmp.join("assets"));
        let job = Job::open(tmp.join("assets").join(case["job"].as_str().unwrap())).unwrap();
        let args: Map<String, Value> = case["args"].as_object().unwrap().clone();
        let got = export::export(&job, &profile, &args);
        match (&got, case.get("error")) {
            (Err(e), Some(want)) => assert_eq!(&json!(e.message), want, "{name}: the error"),
            (Ok(written), None) => {
                let keys: Map<String, Value> = written.as_object().unwrap().iter().map(|(k, v)| {
                    let mut files: Vec<&String> = v.as_object().unwrap().keys().collect();
                    files.sort();
                    (k.clone(), json!(files))
                }).collect();
                assert_eq!(Value::Object(keys), case["written"], "{name}: the result");
                let meta: Value = serde_json::from_str(&std::fs::read_to_string(job.root.join("job.json")).unwrap()).unwrap();
                let mut entry = meta["stages"][format!("export:{}/{}", args["facing"].as_str().unwrap(), args["action"].as_str().unwrap())].clone();
                entry.as_object_mut().unwrap().remove("time");
                assert_eq!(entry, case["stage"], "{name}: the stage entry");
            }
            (got, want) => panic!("{name}: got {:?}, Python {want:?}", got.as_ref().map_err(|e| &e.message)),
        }
        let mut files = BTreeMap::new();
        let out = job.root.join("06_export");
        if out.exists() {
            describe(&out, &out, &mut files);
        }
        let want: BTreeMap<String, Value> = case["files"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let names = |m: &BTreeMap<String, Value>| m.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&files), names(&want), "{name}: the files");
        for (rel, v) in &want {
            let mut got = files[rel].clone();
            let mut v = v.clone();
            if rel.ends_with("_preview.gif") {
                let apng = &want[&rel.replace(".gif", ".png")];
                let same = |a: &Value, b: &Value| a["frames"].as_array().unwrap().iter().map(|f| &f[0]).eq(b["frames"].as_array().unwrap().iter().map(|f| &f[0]));
                if !same(&v, apng) {
                    (got, v) = (timing_only(&got), timing_only(&v));
                }
            }
            if got != v {
                mismatches.push(format!("{name}: {rel}\n  rust   {got}\n  python {v}"));
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
    assert!(mismatches.is_empty(), "{} files differ:\n{}", mismatches.len(), mismatches.join("\n"));
}
