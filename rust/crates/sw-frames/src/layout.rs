//! Cell layouts for clips (port of the clip half of `spritewaffle/frames/layout.py`): one crop and
//! paste for every frame of a set, the feet on the cell's centre line.

use serde_json::{json, Value};
use sw_pixel::Rgba;

/// Python's `round` of a float: to the nearest whole number, halves to even.
fn py_round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub scale: f64,
    /// x, y, w, h in the source frame.
    pub crop: (i64, i64, i64, i64),
    /// x, y in the cell.
    pub paste: (i64, i64),
    /// The feet in cell px (x may be .5: a pixel boundary).
    pub pivot: Option<(f64, f64)>,
}

impl Placement {
    pub fn as_json(&self) -> Value {
        let mut d = json!({"scale": self.scale, "crop": [self.crop.0, self.crop.1, self.crop.2, self.crop.3], "paste": [self.paste.0, self.paste.1]});
        if let Some((x, y)) = self.pivot {
            d["pivot"] = json!([x, y]);
        }
        d
    }
}

fn opaque(f: &Rgba, x: usize, y: usize) -> bool {
    f.px[(y * f.w + x) * 4 + 3] > 0
}

/// The box around the `on` pixels: x, y, w, h.
fn bbox(w: usize, h: usize, on: impl Fn(usize, usize) -> bool) -> Option<(i64, i64, i64, i64)> {
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if on(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
    }
    (x0 != usize::MAX).then(|| (x0 as i64, y0 as i64, (x1 - x0 + 1) as i64, (y1 - y0 + 1) as i64))
}

/// Where the character stands: the median over frames of the middle of the opaque columns in the lowest
/// 12% of the clip's union box (frames in the air have none there and are skipped).
pub fn feet_x(frames: &[Rgba], bb: (i64, i64, i64, i64)) -> f64 {
    let (x, y, w, h) = bb;
    let y0 = y + h - py_round(h as f64 * 0.12).max(2);
    let mut xs = Vec::new();
    for f in frames {
        let cols: Vec<i64> = (0..w).filter(|c| (y0.max(0)..y + h).any(|r| opaque(f, (x + c) as usize, r as usize))).collect();
        if let (Some(lo), Some(hi)) = (cols.first(), cols.last()) {
            xs.push(x as f64 + (lo + hi + 1) as f64 / 2.0);
        }
    }
    if xs.is_empty() { x as f64 + w as f64 / 2.0 } else { sw_pixel::np::median(&xs) }
}

/// Copy the placement's crop of `img` into a transparent cell.
pub fn place(img: &Rgba, p: &Placement, cell: (usize, usize)) -> Rgba {
    assert_eq!(p.scale, 1.0, "only unscaled placements are ported");
    place_any(img, p, cell).expect("an unscaled placement always places")
}

/// numpy's `a[start:stop]` bounds on a length `n` (negative counts from the end, out of range clamps).
fn np_slice(start: i64, stop: i64, n: usize) -> (usize, usize) {
    let n = n as i64;
    let fix = |v: i64| if v < 0 { (v + n).max(0) } else { v.min(n) };
    let (a, b) = (fix(start), fix(stop));
    (a as usize, b.max(a) as usize)
}

/// Python's `layout._place` for any placement, a recorded one included: the crop is cut as numpy slices
/// it, scaled by nearest neighbour when the scale is not 1, and pasted into a transparent cell. None where
/// OpenCV refuses (scaling an empty crop).
pub fn place_any(img: &Rgba, p: &Placement, cell: (usize, usize)) -> Option<Rgba> {
    let (cw, ch) = (cell.0 as i64, cell.1 as i64);
    let (x, y, w, h) = p.crop;
    let (x0, x1) = np_slice(x, x + w, img.w);
    let (y0, y1) = np_slice(y, y + h, img.h);
    let mut src = Rgba { w: x1 - x0, h: y1 - y0, px: Vec::with_capacity((x1 - x0) * (y1 - y0) * 4) };
    for row in y0..y1 {
        src.px.extend_from_slice(&img.px[(row * img.w + x0) * 4..(row * img.w + x1) * 4]);
    }
    if p.scale != 1.0 {
        if src.w == 0 || src.h == 0 {
            return None;
        }
        let size = |v: i64| ((v as f64 * p.scale).round_ties_even() as i64).max(1) as usize;
        src = sw_pixel::pipeline::resize_nearest(&src, size(w), size(h));
    }
    let mut out = Rgba { w: cell.0, h: cell.1, px: vec![0; cell.0 * cell.1 * 4] };
    let (px, py) = p.paste;
    let (sw, sh) = (src.w as i64, src.h as i64);
    let (dx0, dy0, dx1, dy1) = (px.max(0), py.max(0), (px + sw).min(cw), (py + sh).min(ch));
    if dx1 > dx0 && dy1 > dy0 {
        for dy in dy0..dy1 {
            let s = (((dy - py) * sw + (dx0 - px)) * 4) as usize;
            let d = ((dy * cw + dx0) * 4) as usize;
            let n = ((dx1 - dx0) * 4) as usize;
            out.px[d..d + n].copy_from_slice(&src.px[s..s + n]);
        }
    }
    Some(out)
}

/// Video frames: ONE crop and paste for every frame (no per-frame recentring, so no fake motion). The
/// crop is the union box of all frames; its bottom sits 1 px above the cell bottom and the feet sit on
/// the cell's centre line, unless that would cut a wide action off: then it moves just enough to fit
/// and the pivot says where the feet are.
pub fn preserve_canvas(frames: &[Rgba], cell: (usize, usize)) -> (Vec<Rgba>, Vec<Placement>) {
    let (scale, foot_margin) = (1.0f64, 1i64);
    let (fw, fh) = (frames[0].w, frames[0].h);
    let bb = bbox(fw, fh, |x, y| frames.iter().any(|f| opaque(f, x, y))).unwrap_or((0, 0, fw as i64, fh as i64));
    let (cw, ch) = (cell.0 as i64, cell.1 as i64);
    let (w, h) = (py_round(bb.2 as f64 * scale), py_round(bb.3 as f64 * scale));
    let feet = (feet_x(frames, bb) - bb.0 as f64) * scale;
    let mut px = py_round(cw as f64 / 2.0 - feet);
    let mut pivot_x = cw as f64 / 2.0;
    let m = if w <= cw - 2 { 1 } else { 0 };
    if w <= cw && !(m <= px && px <= cw - w - m) {
        px = px.max(m).min(cw - w - m);
        pivot_x = py_round(px as f64 + feet) as f64;
    }
    let p = Placement { scale, crop: bb, paste: (px, ch - foot_margin - h), pivot: Some((pivot_x, (ch - foot_margin) as f64)) };
    let cells = frames.iter().map(|f| place(f, &p, cell)).collect();
    (cells, vec![p; frames.len()])
}

/// Where this frame touches the ground: x = the middle of the opaque columns in its lowest 12%, y = the
/// bottom edge of its lowest opaque row. None for an empty frame.
pub fn foot_point(f: &Rgba) -> Option<[f64; 2]> {
    let (x, y, w, h) = bbox(f.w, f.h, |x, y| opaque(f, x, y))?;
    let y0 = y + h - py_round(h as f64 * 0.12).max(1);
    let cols: Vec<i64> = (0..w).filter(|c| (y0..y + h).any(|r| opaque(f, (x + c) as usize, r as usize))).collect();
    let mid = x as f64 + (cols[0] + cols[cols.len() - 1] + 1) as f64 / 2.0;
    Some([(mid * 10.0).round_ties_even() / 10.0, (y + h) as f64])
}

/// numpy's `np.save` of whole numbers as int64 (`<i8`), version 1.0.
pub fn npy_i64(shape: &[usize], values: &[i64]) -> Vec<u8> {
    assert_eq!(shape.iter().product::<usize>(), values.len(), "shape and values differ");
    let dims = match shape {
        [one] => format!("({one},)"),
        _ => format!("({})", shape.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(", ")),
    };
    let mut header = format!("{{'descr': '<i8', 'fortran_order': False, 'shape': {dims}, }}");
    // magic (6) + version (2) + length (2) + header + '\n' is a multiple of 64
    let total = 10 + header.len() + 1;
    header.push_str(&" ".repeat((64 - total % 64) % 64));
    header.push('\n');
    let mut out = b"\x93NUMPY\x01\x00".to_vec();
    out.extend_from_slice(&(header.len() as u16).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}
