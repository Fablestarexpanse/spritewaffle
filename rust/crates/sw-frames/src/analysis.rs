//! Per-clip signals: silhouettes, motion energy, blur, frozen clip and loop point (port of
//! `spritewaffle/frames/analysis.py`).

use sw_pixel::chroma;

use crate::cv::{grey, laplacian_variance, np_sum, resize_area, Img};

/// A yes/no grid: the foreground of one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub on: Vec<bool>,
}

impl Mask {
    pub fn area(&self) -> usize {
        self.on.iter().filter(|v| **v).count()
    }
}

/// `min(1.0, max_side / max(h, w))`
fn factor(img: &Img, max_side: usize) -> f64 {
    (max_side as f64 / img.w.max(img.h) as f64).min(1.0)
}

/// The foreground of each frame, made smaller first (`max_side` 256): its alpha when it has one, else
/// the chroma key's.
pub fn silhouettes(frames: &[Img], max_side: usize) -> Vec<Mask> {
    frames.iter().map(|f| {
        let k = factor(f, max_side);
        let small = if k < 1.0 { resize_area(f, k) } else { f.clone() };
        let on = if small.cn == 4 {
            small.px.chunks_exact(4).map(|p| p[3] > 0).collect()
        } else {
            chroma::key(&small.rgb(), small.w, small.h, false).chunks_exact(4).map(|p| p[3] > 0).collect()
        };
        Mask { w: small.w, h: small.h, on }
    }).collect()
}

/// `energy[i]`: silhouette pixels changed between frame i and i + 1, over the mean area.
pub fn motion_energy(masks: &[Mask]) -> Vec<f64> {
    if masks.is_empty() {
        return Vec::new();
    }
    let mean = masks.iter().map(|m| m.area() as f64).sum::<f64>() / masks.len() as f64;
    let area = mean.max(1.0);
    masks.windows(2).map(|p| p[0].on.iter().zip(&p[1].on).filter(|(a, b)| a != b).count() as f64 / area).collect()
}

/// The mean absolute grey difference between each frame and the next (0..255), on frames made smaller
/// to `max_side` 128.
pub fn frame_diff(frames: &[Img]) -> Vec<f64> {
    let greys: Vec<(Vec<u8>, usize, usize)> = frames.iter().map(|f| {
        let rgb = if f.cn == 3 { f.clone() } else { Img::new(f.w, f.h, 3, f.rgb()) };
        let small = resize_area(&rgb, factor(&rgb, 128));
        (grey(&small), small.w, small.h)
    }).collect();
    greys.windows(2).map(|p| {
        let n = p[0].0.len().max(1);
        p[0].0.iter().zip(&p[1].0).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / n as f64
    }).collect()
}

/// Whether the clip is frozen: the mean frame-to-frame difference inside the box around every frame's
/// foreground is below `threshold` (1.5). Measured on the whole frame, a walk in place reads as frozen.
pub fn is_frozen(frames: &[Img], threshold: f64) -> (bool, f64) {
    if frames.len() < 2 {
        return (true, 0.0);
    }
    let masks = silhouettes(frames, 256);
    let (mw, mh) = (masks[0].w, masks[0].h);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for m in &masks {
        for y in 0..mh.min(m.h) {
            for x in 0..mw.min(m.w) {
                if m.on[y * m.w + x] {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
        }
    }
    let cropped: Vec<Img>;
    let frames = if x0 == usize::MAX {
        frames
    } else {
        // Python scales the box by the frame's height over the mask's height, for both axes
        let k = frames[0].h as f64 / mh as f64;
        let at = |v: usize| (v as f64 * k) as usize;
        cropped = frames.iter().map(|f| f.crop(at(x0), at(y0), at(x1 + 1), at(y1 + 1))).collect();
        &cropped
    };
    let d = frame_diff(frames);
    let mean = np_sum(&d) / d.len() as f64;
    (mean < threshold, mean)
}

/// The variance of the Laplacian of each frame's grey (low means motion blur).
pub fn sharpness(frames: &[Img]) -> Vec<f64> {
    frames.iter().map(|f| laplacian_variance(&grey(f), f.w, f.h)).collect()
}

/// 1 - IoU of two silhouettes.
pub fn mask_distance(a: &Mask, b: &Mask) -> f64 {
    let (mut both, mut either) = (0usize, 0usize);
    for (x, y) in a.on.iter().zip(&b.on) {
        both += (*x && *y) as usize;
        either += (*x || *y) as usize;
    }
    if either == 0 { 0.0 } else { 1.0 - both as f64 / either as f64 }
}

/// The end `e` (exclusive, after `start + min_len`) whose frame best matches `start`, so that `start..e`
/// played on repeat has the smallest seam; and that distance.
pub fn loop_point(masks: &[Mask], start: usize, min_len: usize) -> (usize, f64) {
    let (mut best, mut best_d) = (masks.len(), f64::INFINITY);
    for e in start + min_len..masks.len() {
        let d = mask_distance(&masks[start], &masks[e]);
        if d < best_d - 1e-9 {
            (best, best_d) = (e, d);
        }
    }
    (best, best_d)
}
