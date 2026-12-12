//! Post-processing for the painted styles (hand-painted, anime cel, comic ink): no grid, no palette (port of
//! `spritewaffle/pixel/smooth.py`). Chroma key and despill as the pixel path, specks removed, then ONE scale
//! for the whole clip (median sprite height to the target height). The resize works on premultiplied colour
//! so the soft edge keeps no green fringe. Arithmetic is float32 as NumPy 2 does it (Python numbers act as
//! float32 next to float32 arrays), rounding half to even.

use sw_pixel::{chroma, Rgba};

use crate::cv;

/// Specks smaller than this many pixels are dropped after the key.
pub const SPECK_PX: usize = 16;

/// Rows from the first to the last with any alpha; 0 for an empty frame.
fn height(img: &Rgba) -> usize {
    let rows: Vec<usize> = (0..img.h).filter(|&y| (0..img.w).any(|x| img.px[(y * img.w + x) * 4 + 3] > 0)).collect();
    rows.last().map_or(0, |last| last - rows[0] + 1)
}

/// An opaque frame is keyed; a frame with alpha of its own is kept as it is. Then specks go.
pub fn key_frame(frame: &Rgba, despill_all: bool, green_gaps: bool, speck_px: usize) -> Rgba {
    let px = if frame.px.chunks_exact(4).all(|p| p[3] == 255) {
        let rgb: Vec<u8> = frame.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        chroma::key_with(&rgb, frame.w, frame.h, despill_all, green_gaps)
    } else {
        frame.px.clone()
    };
    let px = if speck_px > 0 { chroma::remove_specks(&px, frame.w, frame.h, speck_px) } else { px };
    Rgba { w: frame.w, h: frame.h, px }
}

/// One keyed frame scaled by `scale`: area when shrinking, cubic when growing, on premultiplied colour;
/// colour is un-premultiplied where alpha is above 0.001, and alpha below 0.03 drops to 0.
pub fn scale_frame(frame: &Rgba, scale: f64) -> Rgba {
    let (w, h) = (frame.w, frame.h);
    let size = |n: usize| ((n as f64 * scale).round_ties_even() as usize).max(1);
    let (dw, dh) = (size(w), size(h));
    let alpha: Vec<f32> = frame.px.chunks_exact(4).map(|p| p[3] as f32 / 255.0).collect();
    let pre: Vec<f32> = frame.px.chunks_exact(4).zip(&alpha).flat_map(|(p, a)| [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a]).collect();
    let resize = if scale < 1.0 { cv::resize_area_f32 } else { cv::resize_cubic_f32 };
    let pre = resize(&pre, w, h, 3, dw, dh);
    let alpha = resize(&alpha, w, h, 1, dw, dh);
    let mut px = Vec::with_capacity(dw * dh * 4);
    for (i, a) in alpha.iter().enumerate() {
        let a = a.clamp(0.0, 1.0);
        for c in 0..3 {
            let v = if a > 1e-3 { pre[i * 3 + c] / a.max(1e-3) } else { 0.0 };
            px.push(v.clamp(0.0, 255.0).round_ties_even() as u8);
        }
        let a = if a < 0.03 { 0.0 } else { a };
        px.push((a * 255.0).round_ties_even() as u8);
    }
    Rgba { w: dw, h: dh, px }
}

/// Opaque or RGBA frames to RGBA frames scaled so the median sprite is `target_height` pixels tall; also
/// the scale.
pub fn process(frames: &[Rgba], target_height: usize, despill_all: bool, green_gaps: bool) -> Result<(Vec<Rgba>, f64), String> {
    let keyed: Vec<Rgba> = frames.iter().map(|f| key_frame(f, despill_all, green_gaps, SPECK_PX)).collect();
    let mut heights: Vec<usize> = keyed.iter().map(height).filter(|&h| h > 0).collect();
    if heights.is_empty() {
        return Err("no sprite found in the frames (nothing left after the chroma key)".into());
    }
    heights.sort_unstable();
    let n = heights.len();
    let median = if n % 2 == 1 { heights[n / 2] as f64 } else { (heights[n / 2 - 1] + heights[n / 2]) as f64 / 2.0 };
    let k = target_height as f64 / median;
    Ok((keyed.iter().map(|f| scale_frame(f, k)).collect(), k))
}
