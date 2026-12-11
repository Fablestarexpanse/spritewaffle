//! How a facing compares with the anchor and with the picture it was drawn from (ports of
//! `generate.drift`, `generate.turned_from` and `frames.layout.asymmetry`). The numbers decide what is
//! mirrored and what a person is warned about, so they must be Python's, to the last printed digit.

use std::path::Path;

use sw_pixel::{chroma, color};

use crate::still::read_rgb;

/// A keyed picture: RGBA bytes with hard alpha.
pub struct Rgba {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Rgba {
    /// A still from disk, keyed with despill on the edge band only (Python's `_rgba`).
    pub fn keyed(path: &Path) -> Result<Rgba, String> {
        let (w, h, rgb) = read_rgb(path)?;
        Ok(Rgba { px: chroma::key(&rgb, w, h, false), w, h })
    }

    fn opaque(&self, x: usize, y: usize) -> bool {
        self.px[(y * self.w + x) * 4 + 3] > 0
    }

    /// (x, y, width, height) of the opaque pixels.
    fn bbox(&self) -> Option<(usize, usize, usize, usize)> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..self.h {
            for x in 0..self.w {
                if self.opaque(x, y) {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
        (x0 != usize::MAX).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
    }
}

/// Python's `round(value, digits)`: the nearest decimal of the exact binary value.
pub fn round(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

const BINS: usize = 6;

/// The colour histogram of the opaque pixels (Oklab, 6 bins a channel, sums to 1) and the silhouette's height.
fn histogram(img: &Rgba) -> (Vec<f64>, usize) {
    let mut h = vec![0.0; BINS * BINS * BINS];
    let (mut n, mut top, mut bottom) = (0usize, usize::MAX, 0);
    for y in 0..img.h {
        for x in 0..img.w {
            if !img.opaque(x, y) {
                continue;
            }
            let p = &img.px[(y * img.w + x) * 4..];
            let lab = color::srgb_to_oklab([p[0] as f64, p[1] as f64, p[2] as f64]);
            let q = |v: f64, lo: f64, hi: f64| (((v - lo) / (hi - lo) * BINS as f64) as i64).clamp(0, BINS as i64 - 1) as usize;
            h[q(lab[0], 0.0, 1.0) * BINS * BINS + q(lab[1], -0.4, 0.4) * BINS + q(lab[2], -0.4, 0.4)] += 1.0;
            n += 1;
            (top, bottom) = (top.min(y), bottom.max(y));
        }
    }
    if n == 0 {
        return (h, 0);
    }
    h.iter_mut().for_each(|v| *v /= n as f64);
    (h, bottom - top + 1)
}

/// How far a facing strays from the anchor: (colour-distribution distance 0..1, silhouette height ratio).
pub fn drift(anchor: &Rgba, facing: &Rgba) -> (f64, f64) {
    let (ha, la) = histogram(anchor);
    let (hb, lb) = histogram(facing);
    let color = ha.iter().zip(&hb).map(|(a, b)| (a - b).abs()).sum::<f64>() / 2.0;
    (round(color, 3), if la > 0 { round(lb as f64 / la as f64, 3) } else { 0.0 })
}

/// Pillow's coefficients for a box filter along one axis: for each output pixel, the first input pixel
/// and the fixed-point weights of the run it averages (`precompute_coeffs` and `normalize_coeffs_8bpc`).
fn box_coeffs(input: usize, output: usize) -> Vec<(usize, Vec<i64>)> {
    let scale = input as f64 / output as f64;
    let filterscale = scale.max(1.0);
    let support = 0.5 * filterscale;
    let ss = 1.0 / filterscale;
    (0..output).map(|xx| {
        let center = (xx as f64 + 0.5) * scale;
        let xmin = ((center - support + 0.5) as i64).max(0) as usize;
        let xmax = ((center + support + 0.5) as i64).min(input as i64) as usize;
        let weights: Vec<f64> = (xmin..xmax).map(|x| {
            let at = (x as f64 - center + 0.5) * ss;
            if at > -0.5 && at <= 0.5 { 1.0 } else { 0.0 }
        }).collect();
        let total: f64 = weights.iter().sum();
        let fixed = weights.iter().map(|w| {
            let w = if total != 0.0 { w / total } else { *w };
            (if w < 0.0 { -0.5 + w * (1u64 << 22) as f64 } else { 0.5 + w * (1u64 << 22) as f64 }) as i64
        }).collect();
        (xmin, fixed)
    }).collect()
}

/// Pillow's `resize(..., Image.BOX)` of an RGBA picture: premultiply, average along x then y in
/// fixed point, un-premultiply.
fn resize_box(src: &[u8], w: usize, h: usize, ow: usize, oh: usize) -> Vec<u8> {
    let pre: Vec<u8> = src.chunks_exact(4).flat_map(|p| {
        let m = |c: u8| { let t = c as u32 * p[3] as u32 + 128; (((t >> 8) + t) >> 8) as u8 };
        [m(p[0]), m(p[1]), m(p[2]), p[3]]
    }).collect();
    let clip = |v: i64| (v >> 22).clamp(0, 255) as u8;
    let across = box_coeffs(w, ow);
    let mut wide = vec![0u8; ow * h * 4];
    for y in 0..h {
        for (x, (first, weights)) in across.iter().enumerate() {
            for c in 0..4 {
                let sum: i64 = weights.iter().enumerate().map(|(i, k)| pre[(y * w + first + i) * 4 + c] as i64 * k).sum();
                wide[(y * ow + x) * 4 + c] = clip(sum + (1 << 21));
            }
        }
    }
    let down = box_coeffs(h, oh);
    let mut out = vec![0u8; ow * oh * 4];
    for (y, (first, weights)) in down.iter().enumerate() {
        for x in 0..ow {
            for c in 0..4 {
                let sum: i64 = weights.iter().enumerate().map(|(i, k)| wide[((first + i) * ow + x) * 4 + c] as i64 * k).sum();
                out[(y * ow + x) * 4 + c] = clip(sum + (1 << 21));
            }
        }
    }
    for p in out.chunks_exact_mut(4) {
        if p[3] != 0 && p[3] != 255 {
            for c in 0..3 {
                p[c] = (255 * p[c] as u32 / p[3] as u32).min(255) as u8;
            }
        }
    }
    out
}

const NORM: (usize, usize) = (64, 96);

/// The sprite cropped to its opaque pixels and scaled to 64 x 96; all clear when there is none.
fn normed(img: &Rgba) -> Vec<u8> {
    let Some((x, y, w, h)) = img.bbox() else { return vec![0; NORM.0 * NORM.1 * 4] };
    let crop: Vec<u8> = (y..y + h).flat_map(|row| img.px[(row * img.w + x) * 4..(row * img.w + x + w) * 4].iter().copied()).collect();
    resize_box(&crop, w, h, NORM.0, NORM.1)
}

/// How different a facing is from the picture it was drawn from: the mean RGB difference of the two
/// sprites, each cropped and scaled to 64 x 96. Measured in Python (2026-11-20): facings that did not
/// turn score 7-13, real turns 22-86.
pub fn turned_from(facing: &Rgba, reference: &Rgba) -> f64 {
    let (a, b) = (normed(facing), normed(reference));
    let (mut sum, mut n) = (0.0, 0usize);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if p[3] == 0 && q[3] == 0 {
            continue;
        }
        for c in 0..3 {
            let (u, v) = (if p[3] > 0 { p[c] as f64 } else { 0.0 }, if q[3] > 0 { q[c] as f64 } else { 0.0 });
            sum += (u - v).abs();
        }
        n += 3;
    }
    if n == 0 { 0.0 } else { sum / n as f64 }
}

/// A facing below this is a copy of its reference, not a turn.
pub const COPY_DIFF: f64 = 15.0;

/// The sprite against its own mirror about the box's centre: (1 - IoU of the silhouette and its flip,
/// mean colour difference of the two halves 0..1, whether that counts as lopsided).
pub fn asymmetry(img: &Rgba) -> (f64, f64, bool) {
    let Some((x0, y0, w, h)) = img.bbox() else { return (0.0, 0.0, false) };
    let (mut both, mut either) = (0usize, 0usize);
    let half = w / 2;
    let (mut sum, mut n) = (0.0, 0usize);
    for y in y0..y0 + h {
        for i in 0..w {
            let (here, there) = (img.opaque(x0 + i, y), img.opaque(x0 + w - 1 - i, y));
            both += (here && there) as usize;
            either += (here || there) as usize;
            if i < half && here && there {
                let (p, q) = (&img.px[(y * img.w + x0 + i) * 4..], &img.px[(y * img.w + x0 + w - 1 - i) * 4..]);
                sum += (0..3).map(|c| (p[c] as f64 - q[c] as f64).abs()).sum::<f64>();
                n += 3;
            }
        }
    }
    let silhouette = 1.0 - both as f64 / either.max(1) as f64;
    let color = if n > 0 { sum / n as f64 / 255.0 } else { 0.0 };
    (silhouette, color, silhouette > 0.12 || color > 0.08)
}
