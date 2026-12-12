//! Pixel-grid detection and dominant-colour downscaling (port of `spritewaffle/pixel/grid.py`).
//!
//! Detection: colour-edge energy per column/row (summed over all frames), non-max suppressed, then for
//! each candidate size s the share of edge energy that falls on one phase. A true grid of size s puts
//! ~all edges on one phase; the size with the largest excess over chance wins.

use crate::np;
use crate::Rgba;

#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub size: usize,
    /// Phase: the first cell boundary at x = ox (mod size).
    pub ox: usize,
    pub oy: usize,
    pub confident: bool,
    pub score: f64,
    /// detected | override | fallback
    pub source: &'static str,
}

impl Grid {
    pub fn plain(size: usize, source: &'static str) -> Grid {
        Grid { size, ox: 0, oy: 0, confident: source != "fallback", score: 0.0, source }
    }
}

/// Edge energy between neighbouring columns (`across` = true) or rows, summed over frames.
/// Per pixel: the colour difference of two opaque pixels, kept where it is a local peak along the line
/// and above max(24, 4 x the median of the non-zero differences).
pub fn edge_profile(frames: &[Rgba], across: bool) -> Vec<f64> {
    let min_edge = 24.0;
    let mut total: Vec<f64> = Vec::new();
    for f in frames {
        let (w, h) = (f.w, f.h);
        // d laid out as numpy's: across -> (h, w-1) rows; down -> transposed to (w, h-1)
        let (lines, len) = if across { (h, w.saturating_sub(1)) } else { (w, h.saturating_sub(1)) };
        let at = |x: usize, y: usize| &f.px[(y * w + x) * 4..(y * w + x) * 4 + 4];
        let mut d = vec![0.0f64; lines * len];
        for line in 0..lines {
            for k in 0..len {
                let (a, b) = if across { (at(k, line), at(k + 1, line)) } else { (at(line, k), at(line, k + 1)) };
                if a[3] > 0 && b[3] > 0 {
                    d[line * len + k] = (0..3).map(|c| (a[c] as f64 - b[c] as f64).abs()).fold(0.0, |s, v| s + v);
                }
            }
        }
        let positive: Vec<f64> = d.iter().copied().filter(|v| *v > 0.0).collect();
        let noise = if positive.is_empty() { 0.0 } else { np::median(&positive) };
        let floor = f64::max(min_edge, 4.0 * noise);
        let kept: Vec<f64> = (0..lines * len).map(|i| {
            let k = i % len;
            let left = if k == 0 { -1.0 } else { d[i - 1] };
            let right = if k + 1 == len { -1.0 } else { d[i + 1] };
            if d[i] >= left && d[i] > right && d[i] > floor { d[i] } else { 0.0 }
        }).collect();
        // summed over the lines: in order down the rows for columns; pairwise along each column for rows
        // (numpy's own order: the transposed array is summed along its memory)
        let e: Vec<f64> = (0..len).map(|k| {
            if across {
                np::sequential((0..lines).map(|l| kept[l * len + k]))
            } else {
                np::pairwise(&(0..lines).map(|l| kept[l * len + k]).collect::<Vec<_>>())
            }
        }).collect();
        if total.is_empty() {
            total = e;
        } else {
            for (t, v) in total.iter_mut().zip(e) {
                *t += v;
            }
        }
    }
    total
}

fn phase_scores(e: &[f64], s: usize) -> Vec<f64> {
    let n = e.len() / s * s;
    (0..s).map(|p| np::sequential((0..n / s).map(|r| e[r * s + p]))).collect()
}

/// Best phase energy over the mean of the other phases (about 1 when there is no grid).
fn peak_ratio(e: &[f64], s: usize) -> f64 {
    let ps = phase_scores(e, s);
    let best = np::argmax(&ps);
    let rest: Vec<f64> = ps.iter().enumerate().filter(|(i, _)| *i != best).map(|(_, v)| *v).collect();
    ps[best] / (np::sum(&rest) / rest.len() as f64 + 1e-9)
}

/// Estimate the integer pixel size and phase of pixel-art-like RGBA frames.
pub fn detect(frames: &[Rgba]) -> Grid {
    let (max_size, min_conf) = (32usize, 6.0);
    let (ex, ey) = (edge_profile(frames, true), edge_profile(frames, false));
    let (tx, ty) = (np::sum(&ex) + 1e-9, np::sum(&ey) + 1e-9);
    let max_size = max_size.min(ex.len() / 4).min(ey.len() / 4).max(2);
    let mut best = (2usize, f64::NEG_INFINITY);
    for s in 2..=max_size {
        let fx = phase_scores(&ex, s).iter().cloned().fold(f64::NEG_INFINITY, f64::max) / tx;
        let fy = phase_scores(&ey, s).iter().cloned().fold(f64::NEG_INFINITY, f64::max) / ty;
        let excess = (fx + fy) / 2.0 - 1.0 / s as f64;
        if excess > best.1 {
            best = (s, excess);
        }
    }
    let s = best.0;
    let conf = peak_ratio(&ex, s).min(peak_ratio(&ey, s));
    let ox = (np::argmax(&phase_scores(&ex, s)) + 1) % s;
    let oy = (np::argmax(&phase_scores(&ey, s)) + 1) % s;
    Grid { size: s, ox, oy, confident: conf >= min_conf, score: conf, source: "detected" }
}

/// Reduce each size x size cell to its dominant colour (mode of coarse colour bins, never a blend).
/// The outer ring of each cell is ignored when size >= 4 (blur mixes neighbours there). A cell is opaque
/// when at least `alpha_threshold` of its pixels are.
pub fn downscale(img: &Rgba, s: usize, ox: usize, oy: usize, alpha_threshold: f64) -> Rgba {
    let (bin_bits, refine) = (4i32, 20.0);
    let (px, py) = (ox % s, oy % s);
    let (lead_x, lead_y) = ((s - px) % s, (s - py) % s);
    let (w, h) = (img.w, img.h);
    let (big_h, big_w) = ((h + lead_y).div_ceil(s) * s, (w + lead_x).div_ceil(s) * s);
    let (ch, cw) = (big_h / s, big_w / s);
    let pixel = |x: usize, y: usize| -> [i32; 4] {
        // the padded picture: transparent black outside the frame
        if x < lead_x || y < lead_y || x - lead_x >= w || y - lead_y >= h {
            return [0; 4];
        }
        let i = ((y - lead_y) * w + x - lead_x) * 4;
        [img.px[i] as i32, img.px[i + 1] as i32, img.px[i + 2] as i32, img.px[i + 3] as i32]
    };
    let ring = if s >= 4 { 1 } else { 0 };
    let shift = 8 - bin_bits;
    let mut out = Rgba { w: cw, h: ch, px: vec![0; cw * ch * 4] };
    for cy in 0..ch {
        for cx in 0..cw {
            let mut cell: Vec<[i32; 4]> = Vec::with_capacity(s * s);
            for y in ring..s - ring {
                for x in ring..s - ring {
                    cell.push(pixel(cx * s + x, cy * s + y));
                }
            }
            let m = cell.len();
            let codes: Vec<i64> = cell.iter().enumerate().map(|(i, p)| {
                if p[3] > 0 {
                    (((p[0] >> shift) << (2 * bin_bits)) | ((p[1] >> shift) << bin_bits) | (p[2] >> shift)) as i64
                } else {
                    -1 - i as i64 // transparent pixels never form runs
                }
            }).collect();
            let mut srt = codes.clone();
            srt.sort();
            // the longest run of one code; the first on a tie (numpy's argmax over run lengths)
            let (mut mode, mut best_len, mut start) = (srt[0], 0usize, 0usize);
            for i in 0..m {
                if i > 0 && srt[i] != srt[i - 1] {
                    start = i;
                }
                let run = if srt[i] >= 0 { i - start + 1 } else { 0 };
                if run > best_len {
                    (mode, best_len) = (srt[i], run);
                }
            }
            let opaque: Vec<bool> = cell.iter().map(|p| p[3] > 0).collect();
            let sel: Vec<bool> = (0..m).map(|i| codes[i] == mode && opaque[i]).collect();
            let average = |pick: &[bool]| -> [f64; 3] {
                let n = pick.iter().filter(|v| **v).count().max(1) as f64;
                std::array::from_fn(|c| np::sequential((0..m).map(|i| if pick[i] { cell[i][c] as f64 } else { 0.0 })) / n)
            };
            let mean = average(&sel);
            let near: Vec<bool> = (0..m).map(|i| {
                sel[i] || (opaque[i] && (0..3).map(|c| (cell[i][c] as f64 - mean[c]).abs()).fold(0.0, f64::max) <= refine)
            }).collect();
            let col = average(&near);
            let share = np::sum(&opaque.iter().map(|o| *o as u8 as f64).collect::<Vec<_>>()) / m as f64;
            if share >= alpha_threshold {
                let o = (cy * cw + cx) * 4;
                for c in 0..3 {
                    out.px[o + c] = col[c].round_ties_even().clamp(0.0, 255.0) as u8;
                }
                out.px[o + 3] = 255;
            }
        }
    }
    out
}
