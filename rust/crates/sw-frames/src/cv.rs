//! The OpenCV calls the stages make, written out so they give OpenCV's numbers:
//! `cv2.resize(..., interpolation=cv2.INTER_AREA)` to a smaller size, `cv2.cvtColor(RGB2GRAY)` and
//! `cv2.Laplacian(grey, CV_64F)` (3x3, border reflected without repeating the edge) for the clip signals;
//! for the sheet import, `INTER_LANCZOS4` on 8-bit pictures, a 3x3 Gaussian blur, a 3x3 dilation and the
//! labelling of 8-connected parts (`connectedComponentsWithStats`); for the sprite stack,
//! `getRotationMatrix2D` and `warpAffine(..., INTER_NEAREST, BORDER_CONSTANT)`.

use std::path::Path;

/// A picture: `cn` bytes a pixel (1 grey, 3 RGB, 4 RGBA), rows top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub cn: usize,
    pub px: Vec<u8>,
}

impl Img {
    pub fn new(w: usize, h: usize, cn: usize, px: Vec<u8>) -> Img {
        assert_eq!(px.len(), w * h * cn, "{w} x {h} x {cn} bytes");
        Img { w, h, cn, px }
    }

    /// The RGB bytes (alpha dropped).
    pub fn rgb(&self) -> Vec<u8> {
        match self.cn {
            3 => self.px.clone(),
            4 => self.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
            1 => self.px.iter().flat_map(|v| [*v; 3]).collect(),
            n => panic!("{n} channels"),
        }
    }

    /// Rows `y0..y1` and columns `x0..x1`.
    pub fn crop(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Img {
        let (x1, y1) = (x1.min(self.w), y1.min(self.h));
        let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0) * self.cn);
        for y in y0..y1 {
            px.extend_from_slice(&self.px[(y * self.w + x0) * self.cn..(y * self.w + x1) * self.cn]);
        }
        Img::new(x1 - x0, y1 - y0, self.cn, px)
    }

    /// A PNG as Pillow's `video.load` reads it: RGBA when the file has alpha, else RGB.
    pub fn read(path: &Path) -> Result<Img, String> {
        let bad = |e: &dyn std::fmt::Display| format!("cannot read the picture {}: {e}", path.display());
        let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
        // a palette picture with a transparent entry is mode "P" in Pillow: read as RGB, as Python does
        let palette = reader.info().color_type == png::ColorType::Indexed;
        let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
        let info = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
        buf.truncate(info.buffer_size());
        let (w, h) = (info.width as usize, info.height as usize);
        Ok(match info.color_type {
            png::ColorType::Rgba if palette => Img::new(w, h, 3, buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()),
            png::ColorType::Rgba => Img::new(w, h, 4, buf),
            png::ColorType::Rgb => Img::new(w, h, 3, buf),
            png::ColorType::Grayscale => Img::new(w, h, 3, buf.iter().flat_map(|v| [*v; 3]).collect()),
            png::ColorType::GrayscaleAlpha => Img::new(w, h, 3, buf.chunks_exact(2).flat_map(|p| [p[0]; 3]).collect()),
            png::ColorType::Indexed => return Err(bad(&"palette not expanded")),
        })
    }

    /// Write as an 8-bit RGB or RGBA PNG.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let bad = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        encoder.set_color(match self.cn {
            4 => png::ColorType::Rgba,
            3 => png::ColorType::Rgb,
            _ => png::ColorType::Grayscale,
        });
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| bad(&e))?;
        writer.write_image_data(&self.px).map_err(|e| bad(&e))?;
        writer.finish().map_err(|e| bad(&e))?;
        std::fs::write(path, out).map_err(|e| bad(&e))
    }
}

/// OpenCV's `cvRound`: to the nearest, a half to the even neighbour.
fn cv_round(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// `saturate_cast<uchar>(float)`.
fn to_u8(v: f32) -> u8 {
    v.round_ties_even().clamp(0.0, 255.0) as u8
}

/// `cv2.resize(img, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)` with `k <= 1`.
pub fn resize_area(img: &Img, k: f64) -> Img {
    let (dw, dh) = (cv_round(img.w as f64 * k) as usize, cv_round(img.h as f64 * k) as usize);
    if (dw, dh) == (img.w, img.h) {
        return img.clone();
    }
    area_scaled(img, dw, dh, 1.0 / k, 1.0 / k)
}

/// `cv2.resize(img, (dw, dh), interpolation=cv2.INTER_AREA)` to a size no larger than the picture.
pub fn resize_area_to(img: &Img, dw: usize, dh: usize) -> Img {
    if (dw, dh) == (img.w, img.h) {
        return img.clone();
    }
    area_scaled(img, dw, dh, 1.0 / (dw as f64 / img.w as f64), 1.0 / (dh as f64 / img.h as f64))
}

fn area_scaled(img: &Img, dw: usize, dh: usize, sx: f64, sy: f64) -> Img {
    let (wx, wy) = (cv_round(sx), cv_round(sy));
    if (sx - wx as f64).abs() < f64::EPSILON && (sy - wy as f64).abs() < f64::EPSILON {
        area_fast(img, dw, dh, wx as usize, wy as usize)
    } else {
        area(img, dw, dh, sx, sy)
    }
}

/// One source pixel's share of one destination pixel along an axis (OpenCV's `DecimateAlpha`).
struct Share {
    dst: usize,
    src: usize,
    alpha: f32,
}

/// OpenCV's `computeResizeAreaTab`.
fn shares(ssize: usize, dsize: usize, scale: f64) -> Vec<Share> {
    let mut tab = Vec::new();
    for dx in 0..dsize {
        let fsx1 = dx as f64 * scale;
        let fsx2 = fsx1 + scale;
        let cell = scale.min(ssize as f64 - fsx1);
        let sx2 = (fsx2.floor() as i64).min(ssize as i64 - 1);
        let sx1 = (fsx1.ceil() as i64).min(sx2);
        if sx1 as f64 - fsx1 > 1e-3 {
            tab.push(Share { dst: dx, src: (sx1 - 1) as usize, alpha: ((sx1 as f64 - fsx1) / cell) as f32 });
        }
        for sx in sx1..sx2 {
            tab.push(Share { dst: dx, src: sx as usize, alpha: (1.0 / cell) as f32 });
        }
        if fsx2 - sx2 as f64 > 1e-3 {
            tab.push(Share { dst: dx, src: sx2 as usize, alpha: ((fsx2 - sx2 as f64).min(1.0).min(cell) / cell) as f32 });
        }
    }
    tab
}

/// OpenCV's `ResizeArea_Invoker<uchar, float>`: rows are summed in float in the table's order.
fn area(img: &Img, dw: usize, dh: usize, scale_x: f64, scale_y: f64) -> Img {
    let cn = img.cn;
    let (xtab, ytab) = (shares(img.w, dw, scale_x), shares(img.h, dh, scale_y));
    let width = dw * cn;
    let mut out = vec![0u8; width * dh];
    let (mut buf, mut sum) = (vec![0f32; width], vec![0f32; width]);
    let mut prev = ytab.first().map_or(0, |s| s.dst);
    for y in &ytab {
        let row = &img.px[y.src * img.w * cn..];
        buf.iter_mut().for_each(|v| *v = 0.0);
        for x in &xtab {
            for c in 0..cn {
                buf[x.dst * cn + c] += row[x.src * cn + c] as f32 * x.alpha;
            }
        }
        if y.dst != prev {
            for dx in 0..width {
                out[prev * width + dx] = to_u8(sum[dx]);
                sum[dx] = y.alpha * buf[dx];
            }
            prev = y.dst;
        } else {
            for dx in 0..width {
                sum[dx] += y.alpha * buf[dx];
            }
        }
    }
    for dx in 0..width {
        out[prev * width + dx] = to_u8(sum[dx]);
    }
    Img::new(dw, dh, cn, out)
}

/// OpenCV's whole-number area resize (`resizeAreaFast_`): the mean of each block. For 2 x 2 blocks of 1, 3
/// or 4 channels OpenCV's vector code rounds a half up, `(sum + 2) >> 2`; otherwise `sum * (1/area)` rounded
/// to even. A block cut by the edge is the mean of what is inside.
fn area_fast(img: &Img, dw: usize, dh: usize, sx: usize, sy: usize) -> Img {
    let cn = img.cn;
    let mut out = vec![0u8; dw * dh * cn];
    let inv = 1.0f32 / (sx * sy) as f32;
    let shift = (sx, sy) == (2, 2) && matches!(cn, 1 | 3 | 4);
    for dy in 0..dh {
        for dx in 0..dw {
            for c in 0..cn {
                let (mut sum, mut count) = (0u32, 0u32);
                for y in dy * sy..(dy * sy + sy).min(img.h) {
                    for x in dx * sx..(dx * sx + sx).min(img.w) {
                        sum += img.px[(y * img.w + x) * cn + c] as u32;
                        count += 1;
                    }
                }
                out[(dy * dw + dx) * cn + c] = if count == 0 {
                    0
                } else if count as usize == sx * sy {
                    if shift { ((sum + 2) >> 2) as u8 } else { to_u8(sum as f32 * inv) }
                } else {
                    to_u8(sum as f32 / count as f32)
                };
            }
        }
    }
    Img::new(dw, dh, cn, out)
}

/// `cv2.resize(float picture, (dw, dh), interpolation=cv2.INTER_AREA)` with `cn` channels, row by row. OpenCV's
/// own code (cv2's IPP is not used for it: measured, 0 of 176 differ with IPP off). Whole-number shrinks take
/// the block mean, others the float area table, as the 8-bit `resize_area_to` without its rounding.
pub fn resize_area_f32(src: &[f32], w: usize, h: usize, cn: usize, dw: usize, dh: usize) -> Vec<f32> {
    assert_eq!(src.len(), w * h * cn);
    if (w, h) == (dw, dh) {
        return src.to_vec();
    }
    let (sx, sy) = (1.0 / (dw as f64 / w as f64), 1.0 / (dh as f64 / h as f64));
    let (wx, wy) = (cv_round(sx), cv_round(sy));
    if (sx - wx as f64).abs() < f64::EPSILON && (sy - wy as f64).abs() < f64::EPSILON {
        return area_fast_f32(src, w, h, cn, dw, dh, wx as usize, wy as usize);
    }
    let (xtab, ytab) = (shares(w, dw, sx), shares(h, dh, sy));
    let width = dw * cn;
    let mut out = vec![0f32; width * dh];
    let (mut buf, mut sum) = (vec![0f32; width], vec![0f32; width]);
    let mut prev = ytab.first().map_or(0, |s| s.dst);
    for y in &ytab {
        let row = &src[y.src * w * cn..];
        buf.iter_mut().for_each(|v| *v = 0.0);
        for x in &xtab {
            for c in 0..cn {
                buf[x.dst * cn + c] += row[x.src * cn + c] * x.alpha;
            }
        }
        if y.dst != prev {
            out[prev * width..][..width].copy_from_slice(&sum);
            for dx in 0..width {
                sum[dx] = y.alpha * buf[dx];
            }
            prev = y.dst;
        } else {
            for dx in 0..width {
                sum[dx] += y.alpha * buf[dx];
            }
        }
    }
    out[prev * width..][..width].copy_from_slice(&sum);
    out
}

/// OpenCV's whole-number float area resize: a full block is summed row by row in fours,
/// `0 + (a + b + c + d) + ...`, times 1/area; a block cut by the edge is its sum over its count. One channel
/// halved goes through OpenCV's vector code four columns at a time: `((a + b) + (c + d)) * 0.25`.
#[allow(clippy::too_many_arguments)]
fn area_fast_f32(src: &[f32], w: usize, h: usize, cn: usize, dw: usize, dh: usize, sx: usize, sy: usize) -> Vec<f32> {
    let mut out = vec![0f32; dw * dh * cn];
    let scale = 1.0f32 / (sx * sy) as f32;
    for dy in 0..dh {
        for dx in 0..dw {
            for c in 0..cn {
                let at = |y: usize, x: usize| src[(y * w + x) * cn + c];
                let full = dy * sy + sy <= h && dx * sx + sx <= w;
                let v = if full && (sx, sy, cn) == (2, 2, 1) && dx < w / 2 / 4 * 4 {
                    ((at(dy * 2, dx * 2) + at(dy * 2, dx * 2 + 1)) + (at(dy * 2 + 1, dx * 2) + at(dy * 2 + 1, dx * 2 + 1))) * 0.25
                } else if full {
                    let vals: Vec<f32> = (0..sy).flat_map(|j| (0..sx).map(move |i| (j, i))).map(|(j, i)| at(dy * sy + j, dx * sx + i)).collect();
                    let mut sum = 0f32;
                    let mut k = 0;
                    while k + 4 <= vals.len() {
                        sum += vals[k] + vals[k + 1] + vals[k + 2] + vals[k + 3];
                        k += 4;
                    }
                    for v in &vals[k..] {
                        sum += v;
                    }
                    sum * scale
                } else {
                    let (mut sum, mut count) = (0f32, 0u32);
                    for y in dy * sy..(dy * sy + sy).min(h) {
                        for x in dx * sx..(dx * sx + sx).min(w) {
                            sum += at(y, x);
                            count += 1;
                        }
                    }
                    if count == 0 { 0.0 } else { sum / count as f32 }
                };
                out[(dy * dw + dx) * cn + c] = v;
            }
        }
    }
    out
}

/// `cv2.resize(float picture, (dw, dh), interpolation=cv2.INTER_CUBIC)` with 1 or 3 channels, bit for bit
/// as the cv2 4.10 wheel gives it. Same size is a copy. With both source sides at least 4 pixels cv2 hands
/// the work to Intel IPP (closed source; measured on this machine: it runs whichever sides change, and the
/// thread count does not change its output), written out below from cv2's own results. Smaller pictures go
/// through OpenCV's own code.
pub fn resize_cubic_f32(src: &[f32], w: usize, h: usize, cn: usize, dw: usize, dh: usize) -> Vec<f32> {
    assert_eq!(src.len(), w * h * cn);
    assert!(cn == 1 || cn == 3, "cubic resize: 1 or 3 channels");
    if (w, h) == (dw, dh) {
        src.to_vec()
    } else if w >= 4 && h >= 4 {
        ipp_cubic(src, w, h, cn, dw, dh)
    } else {
        cv_cubic(src, w, h, cn, dw, dh)
    }
}

/// One output position of a cubic axis: taps `s-1..=s+2` (clamped: the border repeats) and their weights.
struct Tap {
    s: isize,
    c: [f32; 4],
}

fn clamp_tap(i: isize, n: usize) -> usize {
    i.clamp(0, n as isize - 1) as usize
}

/// IPP's axis: the position in double, the fraction rounded to float and then to a 2^-23 step, and Keys'
/// a = -0.75 weights worked out in double (the last one as 1 minus the others) and rounded to float.
fn ipp_axis(ss: usize, ds: usize) -> Vec<Tap> {
    let r = ss as f64 / ds as f64;
    (0..ds)
        .map(|d| {
            let x = (d as f64 + 0.5) * r - 0.5;
            let s = x.floor();
            let f = (((x - s) as f32) as f64 * 8_388_608.0).round_ties_even() / 8_388_608.0;
            let a = -0.75f64;
            let (x1, g) = (f + 1.0, 1.0 - f);
            let c0 = ((a * x1 - 5.0 * a) * x1 + 8.0 * a) * x1 - 4.0 * a;
            let c1 = ((a + 2.0) * f - (a + 3.0)) * f * f + 1.0;
            let c2 = ((a + 2.0) * g - (a + 3.0)) * g * g + 1.0;
            let c3 = 1.0 - (c0 + c1 + c2);
            Tap { s: s as isize, c: [c0 as f32, c1 as f32, c2 as f32, c3 as f32] }
        })
        .collect()
}

/// IPP's inner outputs: the positions whose four taps all lie inside the source. They are contiguous.
fn ipp_inner(taps: &[Tap], ss: usize) -> std::ops::Range<usize> {
    let inside = |t: &Tap| t.s >= 1 && t.s <= ss as isize - 3;
    let lo = taps.iter().position(inside).unwrap_or(taps.len());
    let hi = taps.iter().rposition(inside).map_or(lo, |i| i + 1);
    lo..hi
}

/// IPP's cubic, measured term by term. Across a source row: inner columns go in groups (4 columns for one
/// channel, 2 pixels for three) with one sum order, leftovers with another, and edge columns, like every
/// column of a border output row, with a third. Down: the inner columns' floats go 4 at a time with one
/// order, leftover floats with another, edge columns and border rows with a fused chain.
fn ipp_cubic(src: &[f32], w: usize, h: usize, cn: usize, dw: usize, dh: usize) -> Vec<f32> {
    let (xs, ys) = (ipp_axis(w, dw), ipp_axis(h, dh));
    let (xin, yin) = (ipp_inner(&xs, w), ipp_inner(&ys, h));
    let group = if cn == 1 { 4 } else { 2 };
    let xblock = xin.start + (xin.len() / group) * group;
    let across = |r: usize, border: bool| -> Vec<f32> {
        let row = &src[r * w * cn..][..w * cn];
        let mut out = vec![0f32; dw * cn];
        for (d, t) in xs.iter().enumerate() {
            let c = t.c;
            for ch in 0..cn {
                let v: [f32; 4] = std::array::from_fn(|k| row[clamp_tap(t.s - 1 + k as isize, w) * cn + ch]);
                let p: [f32; 4] = std::array::from_fn(|k| v[k] * c[k]);
                out[d * cn + ch] = if border || !xin.contains(&d) {
                    v[0].mul_add(c[0], p[2]) + v[3].mul_add(c[3], p[1])
                } else if d < xblock {
                    if cn == 1 { (p[0] + p[1]) + (p[2] + p[3]) } else { v[0].mul_add(c[0], p[3]) + v[1].mul_add(c[1], p[2]) }
                } else if cn == 1 {
                    v[0].mul_add(c[0], p[2]) + v[1].mul_add(c[1], p[3])
                } else {
                    v[1].mul_add(c[1], v[3].mul_add(c[3], v[0].mul_add(c[0], p[2])))
                };
            }
        }
        out
    };
    let inner_rows: Vec<Vec<f32>> = (0..h).map(|r| across(r, false)).collect();
    let (f0, nf) = (xin.start * cn, xin.len() * cn);
    let fblock = f0 + nf / 4 * 4;
    let width = dw * cn;
    let mut out = vec![0f32; width * dh];
    for (e, t) in ys.iter().enumerate() {
        let border = !yin.contains(&e);
        let taps: [usize; 4] = std::array::from_fn(|k| clamp_tap(t.s - 1 + k as isize, h));
        let border_rows: Vec<Vec<f32>> = if border { taps.iter().map(|&r| across(r, true)).collect() } else { Vec::new() };
        let rows: [&[f32]; 4] = std::array::from_fn(|k| if border { &border_rows[k][..] } else { &inner_rows[taps[k]][..] });
        let b = t.c;
        let dst = &mut out[e * width..][..width];
        for (i, o) in dst.iter_mut().enumerate() {
            let v: [f32; 4] = std::array::from_fn(|k| rows[k][i]);
            let q: [f32; 4] = std::array::from_fn(|k| v[k] * b[k]);
            *o = if border || i < f0 || i >= f0 + nf {
                v[3].mul_add(b[3], v[2].mul_add(b[2], v[0].mul_add(b[0], q[1])))
            } else if i < fblock {
                v[0].mul_add(b[0], q[1]) + v[2].mul_add(b[2], q[3])
            } else {
                (q[0] + q[1]) + (q[2] + q[3])
            };
        }
    }
    out
}

/// OpenCV's axis: the position in float, its float fraction, and the float weights of `interpolateCubic`.
fn cv_axis(ss: usize, ds: usize) -> Vec<Tap> {
    let scale = 1.0 / (ds as f64 / ss as f64);
    (0..ds)
        .map(|d| {
            let fx = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let s = fx.floor();
            let x = fx - s;
            let a = -0.75f32;
            let c0 = ((a * (x + 1.0) - 5.0 * a) * (x + 1.0) + 8.0 * a) * (x + 1.0) - 4.0 * a;
            let c1 = ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0;
            let c2 = ((a + 2.0) * (1.0 - x) - (a + 3.0)) * (1.0 - x) * (1.0 - x) + 1.0;
            let c3 = 1.0 - c0 - c1 - c2;
            Tap { s: s as isize, c: [c0, c1, c2, c3] }
        })
        .collect()
}

/// OpenCV's own cubic (`resizeGeneric_`): across in plain order; down, vector code four floats at a time
/// (`a + (b + (c + d))`), the rest plain.
fn cv_cubic(src: &[f32], w: usize, h: usize, cn: usize, dw: usize, dh: usize) -> Vec<f32> {
    let (xs, ys) = (cv_axis(w, dw), cv_axis(h, dh));
    let rows: Vec<Vec<f32>> = (0..h)
        .map(|r| {
            let row = &src[r * w * cn..][..w * cn];
            let mut out = vec![0f32; dw * cn];
            for (d, t) in xs.iter().enumerate() {
                for ch in 0..cn {
                    let p: [f32; 4] = std::array::from_fn(|k| row[clamp_tap(t.s - 1 + k as isize, w) * cn + ch] * t.c[k]);
                    out[d * cn + ch] = ((p[0] + p[1]) + p[2]) + p[3];
                }
            }
            out
        })
        .collect();
    let width = dw * cn;
    let vec_end = width / 4 * 4;
    let mut out = vec![0f32; width * dh];
    for (e, t) in ys.iter().enumerate() {
        let taps: [&[f32]; 4] = std::array::from_fn(|k| &rows[clamp_tap(t.s - 1 + k as isize, h)][..]);
        for (i, o) in out[e * width..][..width].iter_mut().enumerate() {
            let q: [f32; 4] = std::array::from_fn(|k| taps[k][i] * t.c[k]);
            *o = if i < vec_end { q[0] + (q[1] + (q[2] + q[3])) } else { ((q[0] + q[1]) + q[2]) + q[3] };
        }
    }
    out
}

/// `cv2.cvtColor(rgb, cv2.COLOR_RGB2GRAY)` on 8 bits: OpenCV 4's 15-bit fixed-point weights
/// (0.299, 0.587, 0.114 times 32768). The 14-bit ones of older OpenCV differ on about 1 pixel in 1000.
pub fn grey(img: &Img) -> Vec<u8> {
    img.px.chunks_exact(img.cn).map(|p| ((p[0] as u32 * 9798 + p[1] as u32 * 19235 + p[2] as u32 * 3735 + 16384) >> 15) as u8).collect()
}

/// The variance of `cv2.Laplacian(grey, cv2.CV_64F)` (aperture 1: the 4-neighbour kernel; the border is
/// reflected without repeating the edge pixel).
pub fn laplacian_variance(grey: &[u8], w: usize, h: usize) -> f64 {
    if w == 0 || h == 0 {
        return 0.0;
    }
    let reflect = |i: i64, n: usize| -> usize {
        if n == 1 {
            return 0;
        }
        let n = n as i64;
        (if i < 0 { -i } else if i >= n { 2 * n - 2 - i } else { i }) as usize
    };
    let at = |x: i64, y: i64| grey[reflect(y, h) * w + reflect(x, w)] as f64;
    let mut values = Vec::with_capacity(w * h);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            values.push(at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * at(x, y));
        }
    }
    let mean = np_sum(&values) / values.len() as f64;
    let squares: Vec<f64> = values.iter().map(|v| (v - mean) * (v - mean)).collect();
    np_sum(&squares) / values.len() as f64
}

pub use sw_pixel::np::sum as np_sum;

/// `cv2.dilate(mask, np.ones((3, 3)))`: on where any of the 3 x 3 around is on.
pub fn dilate3(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = (y.saturating_sub(1)..(y + 2).min(h)).any(|yy| (x.saturating_sub(1)..(x + 2).min(w)).any(|xx| m[yy * w + xx]));
        }
    }
    out
}

/// OpenCV's `interpolateLanczos4`: the 8 weights for taps `s-3..=s+4` at fraction `x`.
fn lanczos4_weights(x: f32) -> [f32; 8] {
    const S45: f64 = std::f64::consts::FRAC_1_SQRT_2;
    const CS: [[f64; 2]; 8] = [[1.0, 0.0], [-S45, -S45], [0.0, 1.0], [S45, -S45], [-1.0, 0.0], [S45, S45], [0.0, -1.0], [-S45, S45]];
    let y0 = f64::from(-(x + 3.0)) * std::f64::consts::PI * 0.25;
    let (s0, c0) = (y0.sin(), y0.cos());
    let mut c = [0f32; 8];
    let mut sum = 0f32;
    for (i, ci) in c.iter_mut().enumerate() {
        let y0_ = x + 3.0 - i as f32;
        *ci = if y0_.abs() >= 1e-6 {
            let y = f64::from(-y0_) * std::f64::consts::PI * 0.25;
            ((CS[i][0] * s0 + CS[i][1] * c0) / (y * y)) as f32
        } else {
            1e30
        };
        sum += *ci;
    }
    let inv = 1.0 / sum;
    c.map(|v| v * inv)
}

/// One axis of OpenCV's fixed-point Lanczos-4: per output, the first tap and the 8 weights in 1/2048ths.
fn lanczos4_axis(ss: usize, ds: usize) -> Vec<(isize, [i32; 8])> {
    let scale = 1.0 / (ds as f64 / ss as f64);
    (0..ds)
        .map(|d| {
            let f = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let s = f.floor();
            let w = lanczos4_weights(f - s);
            (s as isize - 3, w.map(|v| (v * 2048.0).round_ties_even().clamp(-32768.0, 32767.0) as i32))
        })
        .collect()
}

/// `cv2.resize(img, (dw, dh), interpolation=cv2.INTER_LANCZOS4)` of an 8-bit picture (any channel count):
/// across in whole numbers, then down, rounded off 22 bits. Edges repeat. The same size is a copy.
pub fn resize_lanczos4(img: &Img, dw: usize, dh: usize) -> Img {
    if (dw, dh) == (img.w, img.h) {
        return img.clone();
    }
    let (w, h, cn) = (img.w, img.h, img.cn);
    let (xs, ys) = (lanczos4_axis(w, dw), lanczos4_axis(h, dh));
    let clamp = |i: isize, n: usize| i.clamp(0, n as isize - 1) as usize;
    let across: Vec<i32> = (0..h)
        .flat_map(|y| {
            let row = &img.px[y * w * cn..(y + 1) * w * cn];
            xs.iter().flat_map(move |(s, k)| (0..cn).map(move |c| (0..8).map(|j| i32::from(row[clamp(s + j as isize, w) * cn + c]) * k[j]).sum::<i32>()))
        })
        .collect();
    let row_len = dw * cn;
    let mut px = Vec::with_capacity(dh * row_len);
    for (s, k) in &ys {
        let rows: Vec<usize> = (0..8).map(|j| clamp(s + j as isize, h) * row_len).collect();
        for x in 0..row_len {
            let v: i64 = (0..8).map(|j| i64::from(across[rows[j] + x]) * i64::from(k[j])).sum();
            px.push(((v + (1 << 21)) >> 22).clamp(0, 255) as u8);
        }
    }
    Img::new(dw, dh, cn, px)
}

/// `cv2.getGaussianKernel(3, 0.6)` as float: the centre and side weights (measured from cv2).
const GAUSS06: (f32, f32) = (0.667_243, 0.166_378_51);

/// `cv2.GaussianBlur(src, (3, 3), 0.6)` of a float picture (one channel), border reflected without repeating
/// the edge. Across, then down; OpenCV's 8-wide vector loop fuses one multiply-add, its leftovers do not. (On a 0/1
/// mask, the only input it gets, every product across is exact, so only the fusing down shows; the goldens pin that.)
pub fn gaussian3_06(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    assert_eq!(src.len(), w * h);
    let (kc, ks) = GAUSS06;
    let reflect = |i: isize, n: usize| -> usize {
        if n == 1 {
            0
        } else if i < 0 {
            (-i) as usize
        } else if i as usize >= n {
            2 * n - 2 - i as usize
        } else {
            i as usize
        }
    };
    let lanes = |n: usize| n / 8 * 8;
    let mut across = vec![0f32; w * h];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        for x in 0..w {
            let (c, sides) = (row[x], row[reflect(x as isize - 1, w)] + row[reflect(x as isize + 1, w)]);
            across[y * w + x] = if x < lanes(w) { c.mul_add(kc, sides * ks) } else { c * kc + sides * ks };
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let (up, down) = (reflect(y as isize - 1, h) * w, reflect(y as isize + 1, h) * w);
        for x in 0..w {
            let (c, sides) = (across[y * w + x], across[up + x] + across[down + x]);
            out[y * w + x] = if x < lanes(w) { sides.mul_add(ks, c * kc) } else { sides * ks + c * kc };
        }
    }
    out
}

/// One 8-connected part (`connectedComponentsWithStats`): its box, pixel count and centre.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    pub area: usize,
    pub centre: (f64, f64),
}

/// `cv2.connectedComponentsWithStats(mask, connectivity=8)` without the background: a label per pixel (0
/// off, 1.. on) and the parts. OpenCV numbers parts by the first 2 x 2 block (rows of blocks, top to bottom,
/// then left to right) holding one of their pixels; measured on random masks, small and large.
pub fn components8(on: &[bool], w: usize, h: usize) -> (Vec<u32>, Vec<Part>) {
    assert_eq!(on.len(), w * h);
    let mut labels = vec![0u32; w * h];
    let mut found: Vec<((usize, usize), Part, (f64, f64))> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !on[start] || labels[start] != 0 {
            continue;
        }
        let id = found.len() as u32 + 1;
        let (mut x0, mut y0, mut x1, mut y1, mut area, mut sx, mut sy) = (w, h, 0, 0, 0usize, 0u64, 0u64);
        let mut first = (usize::MAX, usize::MAX);
        labels[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            area += 1;
            sx += x as u64;
            sy += y as u64;
            first = first.min((y / 2, x / 2));
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let n = ny * w + nx;
                    if on[n] && labels[n] == 0 {
                        labels[n] = id;
                        stack.push(n);
                    }
                }
            }
        }
        let part = Part { left: x0, top: y0, width: x1 - x0 + 1, height: y1 - y0 + 1, area, centre: (0.0, 0.0) };
        found.push((first, part, (sx as f64, sy as f64)));
    }
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_by_key(|&i| found[i].0);
    let mut renumber = vec![0u32; found.len() + 1];
    for (new, &old) in order.iter().enumerate() {
        renumber[old + 1] = new as u32 + 1;
    }
    for l in labels.iter_mut() {
        *l = renumber[*l as usize];
    }
    let parts = order
        .into_iter()
        .map(|i| {
            let (_, p, (sx, sy)) = &found[i];
            Part { centre: (sx / p.area as f64, sy / p.area as f64), ..p.clone() }
        })
        .collect();
    (labels, parts)
}

/// `cv2.getRotationMatrix2D(centre, angle, 1.0)`: the centre is a float32 point, the angle turned to radians
/// as `angle * (pi / 180)` (measured: `(angle * pi) / 180` differs in the last bit at 202.5 degrees).
/// Row-major 2 x 3.
pub fn rotation_matrix(cx: f64, cy: f64, angle: f64) -> [f64; 6] {
    let (cx, cy) = (cx as f32 as f64, cy as f32 as f64);
    let t = angle * (std::f64::consts::PI / 180.0);
    let (a, b) = (t.cos(), t.sin());
    [a, b, (1.0 - a) * cx - b * cy, -b, a, b * cx + (1.0 - a) * cy]
}

/// `cv2.warpAffine(src, m, (dw, dh), flags=INTER_NEAREST, borderMode=BORDER_CONSTANT, borderValue=0)`: the
/// matrix inverted as OpenCV inverts it, then each output pixel's source found in fixed point (10 fraction
/// bits, `cvRound` of the row start and of each column step, half a pixel added, shifted down); outside the
/// source is 0. Measured equal to OpenCV 4.10 with and without its optimised code.
pub fn warp_affine_nearest(src: &Img, m: &[f64; 6], dw: usize, dh: usize) -> Img {
    let mut m = *m;
    let d = m[0] * m[4] - m[1] * m[3];
    let d = if d != 0.0 { 1.0 / d } else { 0.0 };
    let (a11, a22) = (m[4] * d, m[0] * d);
    m[0] = a11;
    m[1] *= -d;
    m[3] *= -d;
    m[4] = a22;
    let (b1, b2) = (-m[0] * m[2] - m[1] * m[5], -m[3] * m[2] - m[4] * m[5]);
    m[2] = b1;
    m[5] = b2;
    let round = |v: f64| v.round_ties_even() as i32;
    let ad: Vec<i32> = (0..dw).map(|x| round(m[0] * x as f64 * 1024.0)).collect();
    let bd: Vec<i32> = (0..dw).map(|x| round(m[3] * x as f64 * 1024.0)).collect();
    let cn = src.cn;
    let mut px = vec![0u8; dw * dh * cn];
    for y in 0..dh {
        let x0 = round((m[1] * y as f64 + m[2]) * 1024.0) + 512;
        let y0 = round((m[4] * y as f64 + m[5]) * 1024.0) + 512;
        for x in 0..dw {
            let (sx, sy) = ((x0 + ad[x]) >> 10, (y0 + bd[x]) >> 10);
            if sx >= 0 && sy >= 0 && (sx as usize) < src.w && (sy as usize) < src.h {
                let s = (sy as usize * src.w + sx as usize) * cn;
                px[(y * dw + x) * cn..(y * dw + x + 1) * cn].copy_from_slice(&src.px[s..s + cn]);
            }
        }
    }
    Img::new(dw, dh, cn, px)
}
