//! The files of one exported animation (port of `export/sheet.py` and the writer half of
//! `export/aseprite.py`): the PNG strip, one PNG per frame, `<name>.json`, the GIF and APNG previews, and the
//! `.aseprite` file. PNG, GIF and zlib bytes differ from Pillow's and zlib's; what they decode to is the same.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sw_job::pyjson::dumps;
use sw_pixel::Rgba;

use crate::pixel::write_png;

/// Bottom-centre of the union of every frame's opaque pixels, `[x, y]` (`sheet.feet_pivot`).
pub fn feet_pivot(cells: &[Rgba]) -> [i64; 2] {
    let (w, h) = (cells[0].w, cells[0].h);
    let (mut x0, mut x1, mut y1, mut any) = (usize::MAX, 0, 0, false);
    for y in 0..h {
        for x in 0..w {
            if cells.iter().any(|c| c.px[(y * w + x) * 4 + 3] > 0) {
                (x0, x1, y1, any) = (x0.min(x), x1.max(x), y1.max(y), true);
            }
        }
    }
    if !any {
        return [(w / 2) as i64, h as i64];
    }
    [((x0 + x1 + 1) / 2) as i64, (y1 + 1) as i64]
}

fn scaled(c: &Rgba, k: usize) -> Rgba {
    let (w, h) = (c.w * k, c.h * k);
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let i = ((y / k) * c.w + x / k) * 4;
            px.extend_from_slice(&c.px[i..i + 4]);
        }
    }
    Rgba { w, h, px }
}

fn strip(cells: &[Rgba]) -> Rgba {
    let (w, h) = (cells[0].w, cells[0].h);
    let mut px = Vec::with_capacity(w * h * 4 * cells.len());
    for y in 0..h {
        for c in cells {
            px.extend_from_slice(&c.px[y * w * 4..(y + 1) * w * 4]);
        }
    }
    Rgba { w: w * cells.len(), h, px }
}

fn round_half_even(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// What `export_png` is given besides the frames.
pub struct Sheet {
    pub fps: i64,
    pub looped: bool,
    pub events: Vec<Value>,
    pub preview_scale: usize,
    pub pivot: Option<Value>,
    pub durations_ms: Option<Vec<i64>>,
    pub frame_ids: Vec<String>,
    pub playback_range: Option<(usize, usize)>,
    pub preview_once: bool,
    pub tags: Vec<Value>,
    pub pose_markers: Vec<Value>,
}

/// The written files: the frame PNGs, then strip, json, gif and apng (Python's order).
pub struct Written {
    pub frames: Vec<PathBuf>,
    pub files: Vec<(&'static str, PathBuf)>,
}

/// `sheet.export_png`: frames -> `<name>.png`, `frames/<name>_NNN.png`, `<name>.json`, `<name>_preview.gif`
/// and `<name>_preview.png`.
pub fn export_png(out: &Path, name: &str, cells: &[Rgba], s: &Sheet) -> Result<Written, String> {
    std::fs::create_dir_all(out.join("frames")).map_err(|e| format!("cannot make {}: {e}", out.display()))?;
    let (n, w, h) = (cells.len(), cells[0].w, cells[0].h);
    let paths = [("strip", out.join(format!("{name}.png"))), ("json", out.join(format!("{name}.json"))),
                 ("gif", out.join(format!("{name}_preview.gif"))), ("apng", out.join(format!("{name}_preview.png")))];
    write_png(&paths[0].1, &strip(cells))?;
    let mut frames = Vec::with_capacity(n);
    for (i, c) in cells.iter().enumerate() {
        let p = out.join("frames").join(format!("{name}_{i:03}.png"));
        write_png(&p, c)?;
        frames.push(p);
    }
    let dur = round_half_even(1000.0 / s.fps as f64);
    let durations = s.durations_ms.clone().unwrap_or_else(|| vec![dur; n]);
    let pivot = s.pivot.clone().unwrap_or_else(|| json!(feet_pivot(cells)));
    let p = |i: usize| pivot[i].as_f64().ok_or("the pivot is not two numbers");
    let pivot_norm = json!([p(0)? / w as f64, 1.0 - p(1)? / h as f64]);
    let rows: Vec<Value> = (0..n).map(|i| {
        let mut row = json!({"index": i, "rect": [i * w, 0, w, h], "duration_ms": durations[i]});
        if !s.frame_ids.is_empty() {
            row["frame_id"] = json!(s.frame_ids[i]);
        }
        row
    }).collect();
    let mut meta = json!({"name": name, "cell": [w, h], "frame_count": n, "fps": s.fps, "loop": s.looped, "pivot": pivot,
                          "pivot_norm": pivot_norm, "frames": rows, "events": s.events});
    if let Some((a, b)) = s.playback_range {
        meta["playback_range"] = json!([a, b]);
    }
    if !s.tags.is_empty() {
        meta["tags"] = json!(s.tags);
    }
    if !s.pose_markers.is_empty() {
        meta["pose_markers"] = json!(s.pose_markers);
    }
    std::fs::write(&paths[1].1, dumps(&meta, Some(2))).map_err(|e| format!("cannot write {}: {e}", paths[1].1.display()))?;

    let (start, end) = s.playback_range.unwrap_or((0, n - 1));
    let preview: Vec<Rgba> = cells[start..=end].iter().map(|c| scaled(c, s.preview_scale)).collect();
    let times = &durations[start..=end];
    write_apng(&paths[3].1, &preview, times, if s.preview_once { 1 } else { 0 })?;
    write_gif(&paths[2].1, &preview, times, !s.preview_once)?;
    Ok(Written { frames, files: paths.into_iter().collect() })
}

/// An animated PNG: every frame whole, cleared after it shows (Pillow's `disposal=1`). `plays` 0 = forever.
fn write_apng(path: &Path, frames: &[Rgba], durations: &[i64], plays: u32) -> Result<(), String> {
    let bad = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| bad(&e))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), frames[0].w as u32, frames[0].h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_animated(frames.len() as u32, plays).map_err(|e| bad(&e))?;
    enc.set_dispose_op(png::DisposeOp::Background).map_err(|e| bad(&e))?;
    enc.set_blend_op(png::BlendOp::Source).map_err(|e| bad(&e))?;
    let mut writer = enc.write_header().map_err(|e| bad(&e))?;
    for (f, ms) in frames.iter().zip(durations) {
        writer.set_frame_delay(*ms as u16, 1000).map_err(|e| bad(&e))?;
        writer.write_image_data(&f.px).map_err(|e| bad(&e))?;
    }
    writer.finish().map_err(|e| bad(&e))
}

/// A frame as the GIF shows it: fully transparent pixels all alike.
fn visible(f: &Rgba) -> Vec<u8> {
    f.px.chunks_exact(4).flat_map(|p| if p[3] == 0 { [0, 0, 0, 0] } else { [p[0], p[1], p[2], 255] }).collect()
}

/// Up to 255 colours for a frame, and each pixel's index into them (255 = transparent): the exact colours
/// when there are few enough (Pillow's median cut gives the same), else a median cut of the opaque pixels.
fn quantize(f: &Rgba) -> (Vec<[u8; 3]>, Vec<u8>) {
    let opaque: Vec<[u8; 3]> = f.px.chunks_exact(4).filter(|p| p[3] > 0).map(|p| [p[0], p[1], p[2]]).collect();
    let mut colours = opaque.clone();
    colours.sort_unstable();
    colours.dedup();
    let palette = if colours.len() <= 255 { colours } else { median_cut(opaque, 255) };
    let mut cache = std::collections::HashMap::new();
    let index = f.px.chunks_exact(4).map(|p| {
        if p[3] == 0 {
            return 255;
        }
        let c = [p[0], p[1], p[2]];
        *cache.entry(c).or_insert_with(|| {
            let d = |q: &[u8; 3]| (0..3).map(|k| (q[k] as i32 - c[k] as i32).pow(2)).sum::<i32>();
            (0..palette.len()).min_by_key(|&i| d(&palette[i])).unwrap_or(0) as u8
        })
    }).collect();
    (palette, index)
}

/// Split the box with the widest channel at its median until there are `k` boxes; each box's mean colour.
fn median_cut(pixels: Vec<[u8; 3]>, k: usize) -> Vec<[u8; 3]> {
    let spread = |b: &[[u8; 3]]| (0..3).map(|c| {
        let (lo, hi) = b.iter().fold((255u8, 0u8), |(lo, hi), p| (lo.min(p[c]), hi.max(p[c])));
        (hi.saturating_sub(lo), c)
    }).max().unwrap_or((0, 0));
    let mut boxes = vec![pixels];
    while boxes.len() < k {
        let Some((i, (width, channel))) = boxes.iter().enumerate().filter(|(_, b)| b.len() > 1).map(|(i, b)| (i, spread(b))).max_by_key(|(_, s)| s.0) else { break };
        if width == 0 {
            break;
        }
        let mut b = boxes.swap_remove(i);
        b.sort_unstable_by_key(|p| p[channel]);
        let upper = b.split_off(b.len() / 2);
        boxes.push(b);
        boxes.push(upper);
    }
    boxes.iter().map(|b| {
        let n = b.len() as u64;
        let mean = |c: usize| ((b.iter().map(|p| p[c] as u64).sum::<u64>() + n / 2) / n) as u8;
        [mean(0), mean(1), mean(2)]
    }).collect()
}

/// The GIF preview: index 255 transparent, each frame cleared after it shows (`disposal=2`), consecutive
/// frames that look the same merged into one, as Pillow writes them. Delays in centiseconds, rounded down.
pub(crate) fn write_gif(path: &Path, frames: &[Rgba], durations: &[i64], looped: bool) -> Result<(), String> {
    let mut merged: Vec<(Vec<u8>, &Rgba, i64)> = Vec::new();
    for (f, ms) in frames.iter().zip(durations) {
        let v = visible(f);
        match merged.last_mut() {
            Some(last) if last.0 == v => last.2 += ms,
            _ => merged.push((v, f, *ms)),
        }
    }
    let bad = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| bad(&e))?;
    let (w, h) = (frames[0].w as u16, frames[0].h as u16);
    let mut enc = gif::Encoder::new(std::io::BufWriter::new(file), w, h, &[]).map_err(|e| bad(&e))?;
    if looped {
        enc.set_repeat(gif::Repeat::Infinite).map_err(|e| bad(&e))?;
    }
    for (_, f, ms) in merged {
        let (palette, index) = quantize(f);
        let mut table = vec![0u8; 768];
        for (i, c) in palette.iter().enumerate() {
            table[i * 3..i * 3 + 3].copy_from_slice(c);
        }
        let frame = gif::Frame { width: w, height: h, delay: (ms / 10) as u16, dispose: gif::DisposalMethod::Background,
                                 transparent: Some(255), palette: Some(table), buffer: index.into(), ..gif::Frame::default() };
        enc.write_frame(&frame).map_err(|e| bad(&e))?;
    }
    Ok(())
}

// ---- .aseprite (export/aseprite.py) ----

/// One animation tag: name, first and last frame, and 0 = loop forever or 1 = play once.
pub type AseTag = (String, i64, i64, u16);

/// `aseprite.animation_tags`: the whole animation, then each named tag.
pub fn animation_tags(name: &str, start: i64, end: i64, looped: bool, named: &[Value]) -> Vec<AseTag> {
    let mut tags = vec![(name.to_string(), start, end, if looped { 0 } else { 1 })];
    tags.extend(named.iter().map(|t| (t["aseprite_tag"].as_str().unwrap_or_default().to_string(), t["start"].as_i64().unwrap_or(0),
                                       t["end"].as_i64().unwrap_or(0), if crate::timeline::truthy(&t["loop"]) { 0 } else { 1 })));
    tags
}

fn string(s: &str) -> Vec<u8> {
    let mut b = (s.len() as u16).to_le_bytes().to_vec();
    b.extend_from_slice(s.as_bytes());
    b
}

fn chunk(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut b = ((data.len() + 6) as u32).to_le_bytes().to_vec();
    b.extend_from_slice(&kind.to_le_bytes());
    b.extend_from_slice(data);
    b
}

fn u16_of(v: i64, what: &str) -> Result<[u8; 2], String> {
    u16::try_from(v).map(u16::to_le_bytes).map_err(|_| format!("{what} {v} does not fit an .aseprite file"))
}

/// Write an `.aseprite` file: 8-bit indexed (`palette` given; cels hold index+1, 0 = transparent) or 32-bit RGBA.
/// One layer `sprite`, one zlib cel per frame, the tags and one `pivot` slice on frame 0.
pub fn write_aseprite(path: &Path, cels: &[Vec<u8>], w: usize, h: usize, palette: Option<&[[u8; 3]]>, durations: &[i64],
                      tags: &[AseTag], pivot: (i64, i64)) -> Result<PathBuf, String> {
    if tags.len() > 65_535 {
        return Err("The Aseprite bundle exceeds the animation tag limit.".into());
    }
    let mut body = Vec::new();
    for (i, cel) in cels.iter().enumerate() {
        let mut chunks = Vec::new();
        if i == 0 {
            let mut profile = vec![1, 0, 0, 0, 0, 0, 0, 0];
            profile.extend([0; 8]);
            chunks.push(chunk(0x2007, &profile));
            if let Some(pal) = palette {
                let rgba: Vec<[u8; 4]> = std::iter::once([0, 0, 0, 0]).chain(pal.iter().map(|c| [c[0], c[1], c[2], 255])).collect();
                let n = rgba.len();
                let mut old = vec![1, 0, 0, (n % 256) as u8];
                old.extend(rgba.iter().flat_map(|c| [c[0], c[1], c[2]]));
                let mut new = Vec::new();
                for v in [n as u32, 0, n as u32 - 1] {
                    new.extend(v.to_le_bytes());
                }
                new.extend([0; 8]);
                new.extend(rgba.iter().flat_map(|c| [0, 0, c[0], c[1], c[2], c[3]]));
                chunks.push(chunk(0x0004, &old));
                chunks.push(chunk(0x2019, &new));
            }
            let mut layer = vec![3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0];
            layer.extend(string("sprite"));
            chunks.push(chunk(0x2004, &layer));
            if !tags.is_empty() {
                let mut data = (tags.len() as u16).to_le_bytes().to_vec();
                data.extend([0; 8]);
                for (name, start, end, repeat) in tags {
                    data.extend(u16_of(*start, "tag frame")?);
                    data.extend(u16_of(*end, "tag frame")?);
                    data.push(0); // forward
                    data.extend(repeat.to_le_bytes());
                    data.extend([0; 6]);
                    data.extend([0, 0, 0, 0]);
                    data.extend(string(name));
                }
                chunks.push(chunk(0x2018, &data));
            }
            let mut slice = Vec::new();
            for v in [1u32, 2, 0] {
                slice.extend(v.to_le_bytes());
            }
            slice.extend(string("pivot"));
            slice.extend(0u32.to_le_bytes());
            slice.extend(0i32.to_le_bytes());
            slice.extend(0i32.to_le_bytes());
            slice.extend((w as u32).to_le_bytes());
            slice.extend((h as u32).to_le_bytes());
            slice.extend((pivot.0 as i32).to_le_bytes());
            slice.extend((pivot.1 as i32).to_le_bytes());
            chunks.push(chunk(0x2022, &slice));
        }
        let mut c = vec![0, 0, 0, 0, 0, 0, 255, 2, 0, 0, 0, 0, 0, 0, 0, 0];
        c.extend((w as u16).to_le_bytes());
        c.extend((h as u16).to_le_bytes());
        c.extend(miniz_oxide::deflate::compress_to_vec_zlib(cel, 9));
        chunks.push(chunk(0x2005, &c));
        let n = chunks.len();
        let joined: Vec<u8> = chunks.concat();
        body.extend(((joined.len() + 16) as u32).to_le_bytes());
        body.extend(0xF1FAu16.to_le_bytes());
        body.extend((n.min(0xFFFF) as u16).to_le_bytes());
        body.extend(u16_of(durations[i], "frame duration")?);
        body.extend([0, 0]);
        body.extend((n as u32).to_le_bytes());
        body.extend(joined);
    }
    let depth: u16 = if palette.is_some() { 8 } else { 32 };
    let ncolors = palette.map_or(0, |p| p.len() + 1) as u16;
    let mut head = Vec::with_capacity(128);
    head.extend(((128 + body.len()) as u32).to_le_bytes());
    head.extend(0xA5E0u16.to_le_bytes());
    for v in [cels.len() as u16, w as u16, h as u16, depth] {
        head.extend(v.to_le_bytes());
    }
    head.extend(1u32.to_le_bytes());
    head.extend(100u16.to_le_bytes());
    head.extend([0; 8]);
    head.push(0); // transparent index
    head.extend([0; 3]);
    head.extend(ncolors.to_le_bytes());
    head.extend([1, 1, 0, 0, 0, 0, 16, 0, 16, 0]);
    head.resize(128, 0);
    head.extend(body);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    std::fs::write(path, head).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path.to_path_buf())
}

// ---- indices.npy ----

/// A NumPy `.npy` file of whole numbers: its shape and values. None when it holds anything else.
pub fn read_npy_ints(path: &Path) -> Result<Option<(Vec<usize>, Vec<i64>)>, String> {
    let b = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let bad = || format!("{} is not a NumPy file", path.display());
    if b.len() < 10 || &b[..6] != b"\x93NUMPY" {
        return Err(bad());
    }
    let (len, at) = if b[6] == 1 { (u16::from_le_bytes([b[8], b[9]]) as usize, 10) } else { (u32::from_le_bytes([b[8], b[9], b[10], b[11]]) as usize, 12) };
    let header = std::str::from_utf8(b.get(at..at + len).ok_or_else(bad)?).map_err(|_| bad())?;
    let field = |key: &str| header.split(&format!("'{key}':")).nth(1).map(str::trim_start);
    let descr = field("descr").and_then(|d| d.strip_prefix('\'')).and_then(|d| d.split('\'').next()).ok_or_else(bad)?;
    if field("fortran_order").is_some_and(|f| f.starts_with("True")) {
        return Ok(None);
    }
    let shape_text = field("shape").and_then(|s| s.strip_prefix('(')).and_then(|s| s.split(')').next()).ok_or_else(bad)?;
    let shape: Vec<usize> = shape_text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(|s| s.parse().map_err(|_| bad())).collect::<Result<_, _>>()?;
    let (order, kind, size) = (descr.as_bytes()[0], descr.as_bytes().get(1).copied(), descr[2..].parse::<usize>().unwrap_or(0));
    if !matches!(kind, Some(b'i' | b'u')) || ![1, 2, 4, 8].contains(&size) {
        return Ok(None);
    }
    let data = &b[at + len..];
    let count: usize = shape.iter().product();
    if data.len() < count * size {
        return Err(bad());
    }
    let values = data.chunks_exact(size).take(count).map(|c| {
        let mut v = [0u8; 8];
        if order == b'>' {
            v[8 - size..].copy_from_slice(c);
            v.reverse();
        } else {
            v[..size].copy_from_slice(c);
        }
        let neg = kind == Some(b'i') && v[size - 1] & 0x80 != 0;
        if neg {
            v[size..].fill(0xFF);
        }
        i64::from_le_bytes(v)
    }).collect();
    Ok(Some((shape, values)))
}
