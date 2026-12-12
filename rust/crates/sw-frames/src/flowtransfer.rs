//! Pixel-exact motion transfer (port of `spritewaffle/frames/flowtransfer.py`): warp a target art sprite with a
//! driving clip's optical flow. Every output pixel is copied from the target sprite, so the palette and identity
//! are exactly the target's; motion comes from OpenCV's DIS flow (`dis`) of the driving clip, each frame back to
//! frame 0, inside the subject mask (chroma key). It can only move existing pixels.
//!
//! The arithmetic follows NumPy 2's types in the Python: the x coordinates are float64 (an anchor there is a
//! NumPy float64), the y coordinates float32 (Python floats there take the array's float32).

use crate::cv::{self, Img};
use crate::dis::Dis;

/// Maps source-frame pixel coordinates to target-art coordinates: art = (src - src_anchor) * k + art_anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alignment {
    pub k: f64,
    pub src_anchor: (f64, f64),
    pub art_anchor: (f64, f64),
}

/// A yes/no mask, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub on: Vec<bool>,
}

/// Bottom-centre of a silhouette and its height (`_bbox_anchor`).
fn bbox_anchor(m: &Mask) -> Result<((f64, f64), i64), String> {
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
    for (i, _) in m.on.iter().enumerate().filter(|(_, on)| **on) {
        let (x, y) = (i % m.w, i / m.w);
        (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
    }
    if x0 == usize::MAX {
        return Err("empty silhouette".into());
    }
    Ok((((x0 + x1 + 1) as f64 / 2.0, (y1 + 1) as f64), (y1 - y0 + 1) as i64))
}

/// `masks_of`: a frame's alpha, or for an RGB frame the chroma key's.
pub fn masks_of(frames: &[Img]) -> Vec<Mask> {
    frames
        .iter()
        .map(|f| {
            let alpha: Vec<bool> = if f.cn == 4 {
                f.px.chunks_exact(4).map(|p| p[3] > 0).collect()
            } else {
                sw_pixel::chroma::key(&f.rgb(), f.w, f.h, false).chunks_exact(4).map(|p| p[3] > 0).collect()
            };
            Mask { w: f.w, h: f.h, on: alpha }
        })
        .collect()
}

/// `align`.
pub fn align(src_mask0: &Mask, target_alpha: &Mask) -> Result<Alignment, String> {
    let (sa, sh) = bbox_anchor(src_mask0)?;
    let (ta, th) = bbox_anchor(target_alpha)?;
    Ok(Alignment { k: th as f64 / sh as f64, src_anchor: sa, art_anchor: ta })
}

/// `backward_flows`: for each frame, the displacement from each pixel to its match in frame 0 (frame 0: zeros),
/// on the grey frames with everything outside the mask black. One DIS object for the clip.
pub fn backward_flows(frames: &[Img], masks: &[Mask]) -> Result<Vec<Vec<f32>>, String> {
    let grey = |f: &Img, m: &Mask| -> Vec<u8> { cv::grey(f).into_iter().zip(&m.on).map(|(g, on)| if *on { g } else { 0 }).collect() };
    let (w, h) = (frames[0].w, frames[0].h);
    let g0 = grey(&frames[0], &masks[0]);
    let mut dis = Dis::medium();
    let mut out = vec![vec![0f32; w * h * 2]];
    for (f, m) in frames.iter().zip(masks).skip(1) {
        out.push(dis.calc(&grey(f, m), &g0, w, h)?);
    }
    Ok(out)
}

/// `cv2.distanceTransformWithLabels(src, DIST_L2, 5, labelType=DIST_LABEL_PIXEL)`'s labels, where `zero` marks
/// the pixels that are 0 in `src`: each such pixel's label is its number in scan order from 1, every other pixel
/// takes the label of the nearest by OpenCV's 5 x 5 chamfer (1, 1.4, 2.1969 in 16-bit fixed point), ties to
/// the neighbour OpenCV looks at first. 0 when there is no such pixel.
pub fn nearest_labels(zero: &[bool], w: usize, h: usize) -> Vec<i32> {
    let fix = |v: f32| (v as f64 * 65536.0).round_ties_even() as u32;
    let (hv, diag, long) = (fix(1.0), fix(1.4), fix(2.1969));
    let far = i32::MAX as u32;
    const B: usize = 2;
    let tw = w + 2 * B;
    let mut t = vec![far; tw * (h + 2 * B)];
    let mut labels = vec![0i32; w * h];
    let mut next = 1;
    for (i, z) in zero.iter().enumerate() {
        if *z {
            labels[i] = next;
            next += 1;
        }
    }
    // offsets (dy, dx, cost) in the order OpenCV tries them
    let forward = [(-2, -1, long), (-2, 1, long), (-1, -2, long), (-1, -1, diag), (-1, 0, hv), (-1, 1, diag), (-1, 2, long), (0, -1, hv)];
    let backward = [(2, 1, long), (2, -1, long), (1, 2, long), (1, 1, diag), (1, 0, hv), (1, -1, diag), (1, -2, long), (0, 1, hv)];
    let ti = |y: usize, x: usize, dy: isize, dx: isize| ((y + B) as isize + dy) as usize * tw + ((x + B) as isize + dx) as usize;
    let li = |y: usize, x: usize, dy: isize, dx: isize| (y as isize + dy) * w as isize + x as isize + dx;
    for y in 0..h {
        for x in 0..w {
            if zero[y * w + x] {
                t[ti(y, x, 0, 0)] = 0;
                continue;
            }
            let (mut t0, mut l0) = (far, 0);
            for (dy, dx, cost) in forward {
                let c = t[ti(y, x, dy, dx)] + cost;
                if t0 > c {
                    t0 = c;
                    l0 = labels[li(y, x, dy, dx) as usize];
                }
            }
            t[ti(y, x, 0, 0)] = t0;
            labels[y * w + x] = l0;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let (mut t0, mut l0) = (t[ti(y, x, 0, 0)], labels[y * w + x]);
            if t0 > hv {
                for (dy, dx, cost) in backward {
                    let c = t[ti(y, x, dy, dx)] + cost;
                    if t0 > c {
                        t0 = c;
                        l0 = labels[li(y, x, dy, dx) as usize];
                    }
                }
                t[ti(y, x, 0, 0)] = t0;
                labels[y * w + x] = l0;
            }
        }
    }
    labels
}

/// `_nearest_opaque`: for every pixel, the index (y * w + x) of the nearest opaque pixel; (0, 0) when none is.
pub fn nearest_opaque(alpha: &Mask) -> Vec<usize> {
    let labels = nearest_labels(&alpha.on, alpha.w, alpha.h);
    let opaque: Vec<usize> = (0..alpha.on.len()).filter(|&i| alpha.on[i]).collect();
    labels.into_iter().map(|l| if l > 0 { opaque[l as usize - 1] } else { 0 }).collect()
}

/// `cv2.dilate(mask, np.ones((3, 3)))`: on where any of the 3 x 3 around is on.
fn dilate3(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = (y.saturating_sub(1)..(y + 2).min(h)).any(|yy| (x.saturating_sub(1)..(x + 2).min(w)).any(|xx| m[yy * w + xx]));
        }
    }
    out
}

/// `warp`: animate `target` (RGBA art) with the motion of the driving clip whose masks and backward flows are
/// given. Frames are RGBA on `canvas` (w, h; default the target's size), every opaque pixel copied from the
/// target; opacity follows the target's own silhouette, and inside the driver's silhouette 1-pixel gaps next to
/// hits are filled from the nearest opaque target pixel.
pub fn warp(target: &Img, masks: &[Mask], flows: &[Vec<f32>], canvas: Option<(usize, usize)>) -> Result<Vec<Img>, String> {
    assert_eq!(target.cn, 4, "the target is RGBA");
    let (tw, th) = (target.w, target.h);
    let t_alpha = Mask { w: tw, h: th, on: target.px.chunks_exact(4).map(|p| p[3] > 0).collect() };
    let al = align(&masks[0], &t_alpha)?;
    let (cw, ch) = canvas.unwrap_or((tw, th));
    let near_t = nearest_opaque(&t_alpha);
    let (sw, sh) = (masks[0].w, masks[0].h);
    // art pixel centres -> source coordinates (x in float64, y in float32)
    let (k32, art_y, src_y) = (al.k as f32, al.art_anchor.1 as f32, al.src_anchor.1 as f32);
    let sx: Vec<f64> = (0..cw).map(|x| ((x as f32 + 0.5) as f64 - al.art_anchor.0) / al.k + al.src_anchor.0).collect();
    let sy: Vec<f32> = (0..ch).map(|y| ((y as f32 + 0.5) - art_y) / k32 + src_y).collect();
    let sxi: Vec<usize> = sx.iter().map(|&v| (v.trunc() as i64).clamp(0, sw as i64 - 1) as usize).collect();
    let syi: Vec<usize> = sy.iter().map(|&v| (v.trunc() as i64).clamp(0, sh as i64 - 1) as usize).collect();
    let inside = |x: usize, y: usize| sx[x] >= 0.0 && sx[x] < sw as f64 && sy[y] >= 0.0 && sy[y] < sh as f32;
    let mut out = Vec::with_capacity(masks.len());
    for (m, fl) in masks.iter().zip(flows) {
        let near_m = nearest_opaque(m);
        let mut hit = vec![false; cw * ch];
        let mut from = vec![0usize; cw * ch];
        for y in 0..ch {
            for x in 0..cw {
                // the flow of the nearest subject pixel, followed back to frame 0, then into art coordinates
                let f = near_m[syi[y] * sw + sxi[x]];
                let qx = (sx[x] + fl[f * 2] as f64 - al.src_anchor.0) * al.k + al.art_anchor.0;
                let qy = (sy[y] + fl[f * 2 + 1] - src_y) * k32 + art_y;
                let valid = inside(x, y) && qx >= 0.0 && qx < tw as f64 && qy >= 0.0 && qy < th as f32;
                let qxi = (qx.floor() as i64).clamp(0, tw as i64 - 1) as usize;
                let qyi = (qy.floor() as i64).clamp(0, th as i64 - 1) as usize;
                from[y * cw + x] = qyi * tw + qxi;
                hit[y * cw + x] = valid && t_alpha.on[qyi * tw + qxi];
            }
        }
        let near = dilate3(&hit, cw, ch);
        let mut px = vec![0u8; cw * ch * 4];
        for y in 0..ch {
            for x in 0..cw {
                let i = y * cw + x;
                let src = if hit[i] {
                    from[i]
                } else if inside(x, y) && m.on[syi[y] * sw + sxi[x]] && near[i] {
                    near_t[from[i]]
                } else {
                    continue;
                };
                px[i * 4..i * 4 + 4].copy_from_slice(&target.px[src * 4..src * 4 + 4]);
            }
        }
        out.push(Img::new(cw, ch, 4, px));
    }
    Ok(out)
}
