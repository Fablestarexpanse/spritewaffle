//! OpenCV 4.10.0's DIS optical flow (`cv2.DISOpticalFlow_create(cv2.DISOPTICAL_FLOW_PRESET_MEDIUM)`) and its
//! variational refinement, written out from `modules/video/src/dis_flow.cpp` and `variational_refinement.cpp`
//! so the flow stage gets OpenCV's numbers to the last bit. The CPU code path (no OpenCL); where OpenCV's
//! 128-bit vector code sums floats in another order than its plain loops (8 x 8 patches, the data term's first
//! sums), that order is kept. Also the OpenCV calls DIS makes inside: area and linear resizes, the 3 x 3
//! gradient, the float remap and the 1-tap Sobel.
//!
//! The two OpenCV files carry this notice, kept here as it asks:
//!
//! ```text
//!                           License Agreement
//!                For Open Source Computer Vision Library
//!
//! Copyright (C) 2000-2008, Intel Corporation, all rights reserved.
//! Copyright (C) 2009, Willow Garage Inc., all rights reserved.
//! Third party copyrights are property of their respective owners.
//!
//! Redistribution and use in source and binary forms, with or without modification,
//! are permitted provided that the following conditions are met:
//!
//!   * Redistribution's of source code must retain the above copyright notice,
//!     this list of conditions and the following disclaimer.
//!
//!   * Redistribution's in binary form must reproduce the above copyright notice,
//!     this list of conditions and the following disclaimer in the documentation
//!     and/or other materials provided with the distribution.
//!
//!   * The name of the copyright holders may not be used to endorse or promote products
//!     derived from this software without specific prior written permission.
//!
//! This software is provided by the copyright holders and contributors "as is" and
//! any express or implied warranties, including, but not limited to, the implied
//! warranties of merchantability and fitness for a particular purpose are disclaimed.
//! In no event shall the Intel Corporation or contributors be liable for any direct,
//! indirect, incidental, special, exemplary, or consequential damages
//! (including, but not limited to, procurement of substitute goods or services;
//! loss of use, data, or profits; or business interruption) however caused
//! and on any theory of liability, whether in contract, strict liability,
//! or tort (including negligence or otherwise) arising in any way out of
//! the use of this software, even if advised of the possibility of such damage.
//! ```

use crate::cv::{self, Img};

const EPS: f32 = 0.001;
const INF: f32 = 1e10;
const BORDER: usize = 16;

/// A grey picture, one byte a pixel.
#[derive(Clone)]
struct Grey {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

/// One DIS object. Like OpenCV's, it keeps the scales and patch size a call chose (small pictures choose them
/// from their width) for the calls after it.
pub struct Dis {
    finest_scale: i32,
    coarsest_scale: i32,
    patch_size: usize,
    patch_stride: usize,
    grad_descent_iter: i32,
    refine_iter: usize,
}

impl Dis {
    /// `cv2.DISOpticalFlow_create(cv2.DISOPTICAL_FLOW_PRESET_MEDIUM)`.
    pub fn medium() -> Dis {
        Dis { finest_scale: 1, coarsest_scale: 10, patch_size: 8, patch_stride: 3, grad_descent_iter: 25, refine_iter: 5 }
    }

    /// `setVariationalRefinementIterations`.
    pub fn set_refine_iterations(&mut self, n: usize) {
        self.refine_iter = n;
    }

    fn auto_coarsest(&self, width: usize) -> i32 {
        ((2.0f32 * width as f32) / (5.0f32 * self.patch_size as f32)).log2().floor().max(0.0) as i32
    }

    /// `dis.calc(i0, i1, None)`: for each pixel of `i0`, where it went in `i1` (u, v pairs, row by row).
    pub fn calc(&mut self, i0: &[u8], i1: &[u8], w: usize, h: usize) -> Result<Vec<f32>, String> {
        assert_eq!((i0.len(), i1.len()), (w * h, w * h));
        let ps = self.patch_size;
        let a = ((w.max(h) as f64 / (4.0 * ps as f64)).ln() / 2f64.ln() + 0.5) as i32;
        let b = (((w.min(h) / ps) as f64).ln() / 2f64.ln()) as i32;
        self.coarsest_scale = a.min(b);
        if self.coarsest_scale < 0 {
            return Err(format!("the clip is too small for optical flow ({w} x {h}): it needs a side of 12 pixels or more"));
        }
        if self.coarsest_scale < self.finest_scale {
            let (patch, drop) = match self.finest_scale {
                3 => (12, 4),
                4 => (12, 5),
                _ => (8, 2),
            };
            self.patch_size = patch;
            self.coarsest_scale = self.auto_coarsest(w);
            self.finest_scale = (self.coarsest_scale - drop).max(0);
        }
        let (finest, coarsest) = (self.finest_scale as usize, self.coarsest_scale as usize);
        let ps = self.patch_size;

        // the pyramid (prepareBuffers)
        let mut i0s: Vec<Option<Grey>> = vec![None; coarsest + 1];
        let mut i1s: Vec<Option<Grey>> = vec![None; coarsest + 1];
        for i in finest..=coarsest {
            let (src0, src1, dw, dh) = if i == finest {
                let f = 1usize << i;
                (Grey { w, h, px: i0.to_vec() }, Grey { w, h, px: i1.to_vec() }, w / f, h / f)
            } else {
                let p = i0s[i - 1].clone().unwrap();
                (p.clone(), i1s[i - 1].clone().unwrap(), p.w / 2, p.h / 2)
            };
            if dw < ps || dh < ps {
                return Err(format!("the clip is too small for optical flow ({w} x {h})"));
            }
            i0s[i] = Some(area(&src0, dw, dh));
            i1s[i] = Some(area(&src1, dw, dh));
        }

        let top = i0s[coarsest].as_ref().unwrap();
        let (mut ux, mut uy) = (vec![0f32; top.w * top.h], vec![0f32; top.w * top.h]);
        for i in (finest..=coarsest).rev() {
            let (g0, g1) = (i0s[i].as_ref().unwrap(), i1s[i].as_ref().unwrap());
            let (gx, gy) = spatial_gradient(&g0.px, g0.w, g0.h);
            let lv = Level {
                w: g0.w,
                h: g0.h,
                ws: 1 + (g0.w - ps) / self.patch_stride,
                hs: 1 + (g0.h - ps) / self.patch_stride,
                ps,
                stride: self.patch_stride,
                i0: &g0.px,
                i1: &g1.px,
                i1ext: border_replicate(&g1.px, g1.w, g1.h, BORDER),
                gx,
                gy,
            };
            let tensor = lv.structure_tensor();
            let (mut sx, mut sy) = (vec![0f32; lv.ws * lv.hs], vec![0f32; lv.ws * lv.hs]);
            let iters = (self.grad_descent_iter as f32 / 2.0).floor() as i32;
            let stripe = (lv.hs as f64 / 8.0).ceil() as usize;
            for s in 0..8 {
                lv.inverse_search(s * stripe, (s + 1) * stripe, &mut sx, &mut sy, &ux, &uy, &tensor, iters);
            }
            lv.densify(&sx, &sy, &mut ux, &mut uy);
            if self.refine_iter > 0 {
                refine(&g0.px, &g1.px, g0.w, g0.h, &mut ux, &mut uy, &Refine::dis(self.refine_iter))?;
            }
            if i > finest {
                let next = i0s[i - 1].as_ref().unwrap();
                ux = resize_linear(&ux, lv.w, lv.h, 1, next.w, next.h).into_iter().map(|v| v * 2.0 + 0.0).collect();
                uy = resize_linear(&uy, lv.w, lv.h, 1, next.w, next.h).into_iter().map(|v| v * 2.0 + 0.0).collect();
            }
        }
        let base = i0s[finest].as_ref().unwrap();
        let merged: Vec<f32> = ux.iter().zip(&uy).flat_map(|(a, b)| [*a, *b]).collect();
        let flow = resize_linear(&merged, base.w, base.h, 2, w, h);
        Ok(if finest == 0 { flow } else { flow.into_iter().map(|v| v * (1u32 << finest) as f32 + 0.0).collect() })
    }
}

fn area(g: &Grey, dw: usize, dh: usize) -> Grey {
    let out = cv::resize_area_to(&Img::new(g.w, g.h, 1, g.px.clone()), dw, dh);
    Grey { w: out.w, h: out.h, px: out.px }
}

/// `cv2.copyMakeBorder(..., cv2.BORDER_REPLICATE)` on all four sides.
fn border_replicate(px: &[u8], w: usize, h: usize, b: usize) -> Vec<u8> {
    let we = w + 2 * b;
    let mut out = Vec::with_capacity(we * (h + 2 * b));
    for y in 0..h + 2 * b {
        let row = &px[y.saturating_sub(b).min(h - 1) * w..][..w];
        out.extend(std::iter::repeat_n(row[0], b));
        out.extend_from_slice(row);
        out.extend(std::iter::repeat_n(row[w - 1], b));
    }
    out
}

/// `cv2.spatialGradient(grey)`: 3 x 3 Sobel in x and y as int16, the border reflected without repeating the edge.
pub fn spatial_gradient(px: &[u8], w: usize, h: usize) -> (Vec<i16>, Vec<i16>) {
    let reflect = |i: isize, n: usize| -> usize {
        let n = n as isize;
        if n == 1 {
            0
        } else if i < 0 {
            (-i) as usize
        } else if i >= n {
            (2 * n - 2 - i) as usize
        } else {
            i as usize
        }
    };
    let at = |y: isize, x: isize| px[reflect(y, h) * w + reflect(x, w)] as i32;
    let (mut dx, mut dy) = (vec![0i16; w * h], vec![0i16; w * h]);
    for y in 0..h as isize {
        for x in 0..w as isize {
            let gx = (at(y - 1, x + 1) + 2 * at(y, x + 1) + at(y + 1, x + 1)) - (at(y - 1, x - 1) + 2 * at(y, x - 1) + at(y + 1, x - 1));
            let gy = (at(y + 1, x - 1) + 2 * at(y + 1, x) + at(y + 1, x + 1)) - (at(y - 1, x - 1) + 2 * at(y - 1, x) + at(y - 1, x + 1));
            dx[y as usize * w + x as usize] = gx as i16;
            dy[y as usize * w + x as usize] = gy as i16;
        }
    }
    (dx, dy)
}

/// One axis of OpenCV's linear resize: the source index and the two weights for each destination index.
fn linear_tab(ssize: usize, dsize: usize, clip: bool) -> Vec<(i64, f32, f32)> {
    let scale = 1.0 / (dsize as f64 / ssize as f64);
    (0..dsize)
        .map(|d| {
            let f0 = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let mut s = f0.floor() as i64;
            let mut f = f0 - s as f32;
            if clip {
                if s < 0 {
                    (s, f) = (0, 0.0);
                }
                if s >= ssize as i64 - 1 {
                    (s, f) = (ssize as i64 - 1, 0.0);
                }
            }
            (s, 1.0 - f, f)
        })
        .collect()
}

/// `cv2.resize(float picture, (dw, dh), interpolation=cv2.INTER_LINEAR)` with `cn` channels. One channel goes
/// to Intel's IPP inside OpenCV's wheel (see `resize_linear_ipp`); two channels to OpenCV's own code: each row
/// mixed across, then two rows mixed down, in float.
pub fn resize_linear(src: &[f32], sw: usize, sh: usize, cn: usize, dw: usize, dh: usize) -> Vec<f32> {
    assert_eq!(src.len(), sw * sh * cn);
    if (sw, sh) == (dw, dh) {
        return src.to_vec();
    }
    if cn == 1 {
        return resize_linear_ipp(src, sw, sh, dw, dh);
    }
    let xtab = linear_tab(sw, dw, true);
    // the last destination column that still has a right neighbour inside (OpenCV's xmax)
    let xmax = xtab.iter().position(|&(s, _, _)| s + 1 >= sw as i64).unwrap_or(dw);
    let row = |y: usize| -> Vec<f32> {
        let s = &src[y * sw * cn..][..sw * cn];
        let mut out = vec![0f32; dw * cn];
        for (dx, &(sx, a0, a1)) in xtab.iter().enumerate() {
            for c in 0..cn {
                let i = sx as usize * cn + c;
                out[dx * cn + c] = if dx < xmax { s[i] * a0 + s[i + cn] * a1 } else { s[i] };
            }
        }
        out
    };
    let rows: Vec<Vec<f32>> = (0..sh).map(row).collect();
    let mut out = Vec::with_capacity(dw * dh * cn);
    for (sy, b0, b1) in linear_tab(sh, dh, false) {
        let r0 = &rows[sy.clamp(0, sh as i64 - 1) as usize];
        let r1 = &rows[(sy + 1).clamp(0, sh as i64 - 1) as usize];
        out.extend(r0.iter().zip(r1).map(|(a, b)| a * b0 + b * b1));
    }
    out
}

/// IPP's linear resize of a one-channel float picture (`ippiResizeLinear_32f_C1R`, the AVX2 code OpenCV 4.10's
/// wheel runs on this machine). IPP is closed, so this was worked out from cv2's output and checked on 1,500
/// random sizes, values and signed zeros (0 values differ; DECISIONS 2026-12-12):
/// - position `(d + 0.5) * (src / dst) - 0.5` in double, its fraction rounded to float;
/// - a mix is `a + (b - a) * f`: fused (one rounding) in IPP's vector blocks, plain float in the leftovers;
/// - the columns whose two source pixels are inside come in blocks of 8 and 4 (fused) and 0-3 leftovers;
///   columns past either edge copy the edge pixel;
/// - rows past either edge are one source row mixed across with every column fused (an edge column there
///   comes out as the pixel + 0, so -0 becomes 0); other rows mix two rows across, then down (fused but in
///   the leftover columns).
fn resize_linear_ipp(src: &[f32], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<f32> {
    let axis = |ss: usize, ds: usize| -> Vec<(i64, f32)> {
        let k = ss as f64 / ds as f64;
        (0..ds)
            .map(|d| {
                let x = (d as f64 + 0.5) * k - 0.5;
                let s = x.floor();
                (s as i64, (x - s) as f32)
            })
            .collect()
    };
    let lerp = |a: f32, b: f32, f: f32, fused: bool| if fused { (b - a).mul_add(f, a) } else { a + (b - a) * f };
    let (xs, ys) = (axis(sw, dw), axis(sh, dh));
    // 0: outside either edge, 1: in a vector block, 2: a leftover
    let inner: Vec<usize> = (0..dw).filter(|&c| xs[c].0 >= 0 && xs[c].0 < sw as i64 - 1).collect();
    let mut kind = vec![0u8; dw];
    for (n, &c) in inner.iter().enumerate() {
        kind[c] = if n < inner.len() / 4 * 4 { 1 } else { 2 };
    }
    let across = |r: usize, edge_row: bool| -> Vec<f32> {
        let row = &src[r * sw..][..sw];
        xs.iter()
            .enumerate()
            .map(|(c, &(s, f))| match kind[c] {
                0 => row[s.clamp(0, sw as i64 - 1) as usize],
                k => lerp(row[s as usize], row[s as usize + 1], f, edge_row || k == 1),
            })
            .collect()
    };
    let mut out = Vec::with_capacity(dw * dh);
    for &(s, f) in &ys {
        if s < 0 || s >= sh as i64 - 1 {
            let row = across(s.clamp(0, sh as i64 - 1) as usize, true);
            out.extend(row.iter().enumerate().map(|(c, &v)| if kind[c] == 0 { v + 0.0 } else { v }));
            continue;
        }
        let (r0, r1) = (across(s as usize, false), across(s as usize + 1, false));
        out.extend((0..dw).map(|c| lerp(r0[c], r1[c], f, kind[c] != 2)));
    }
    out
}

/// `cv2.remap(float picture, mx, my, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)`: the map rounded to
/// 1/32 pixel, weights from OpenCV's float table.
pub fn remap_linear(src: &[f32], w: usize, h: usize, mx: &[f32], my: &[f32]) -> Vec<f32> {
    let clip = |v: i32, n: usize| v.clamp(0, n as i32 - 1) as usize;
    mx.iter()
        .zip(my)
        .map(|(x, y)| {
            let (fx, fy) = ((x * 32.0).round_ties_even() as i32, (y * 32.0).round_ties_even() as i32);
            let (sx, sy) = (fx >> 5, fy >> 5);
            let (ax, ay) = ((fx & 31) as f32 * (1.0 / 32.0), (fy & 31) as f32 * (1.0 / 32.0));
            let wt = [(1.0 - ay) * (1.0 - ax), (1.0 - ay) * ax, ay * (1.0 - ax), ay * ax];
            let at = |yy: i32, xx: i32| src[clip(yy, h) * w + clip(xx, w)];
            at(sy, sx) * wt[0] + at(sy, sx + 1) * wt[1] + at(sy + 1, sx) * wt[2] + at(sy + 1, sx + 1) * wt[3]
        })
        .collect()
}

/// `cv2.Sobel(float, -1, 1, 0, ksize=1, borderType=BORDER_REPLICATE)` (x) or `0, 1` (y): the right (lower)
/// neighbour minus the left (upper) one.
fn sobel1(src: &[f32], w: usize, h: usize, x: bool) -> Vec<f32> {
    let mut out = vec![0f32; w * h];
    for i in 0..h {
        for j in 0..w {
            out[i * w + j] = if x {
                src[i * w + (j + 1).min(w - 1)] - src[i * w + j.saturating_sub(1)]
            } else {
                src[(i + 1).min(h - 1) * w + j] - src[i.saturating_sub(1) * w + j]
            };
        }
    }
    out
}

/// The 128-bit vector sum `v_reduce_sum` as OpenCV's wheel runs it: lanes 0 + 2 and 1 + 3, then those two
/// (measured: the SSE3 order, (0 + 1) + (2 + 3), differs in the last bit on most patches).
fn reduce(v: [f32; 4]) -> f32 {
    (v[0] + v[2]) + (v[1] + v[3])
}

/// One pyramid level of `DISOpticalFlowImpl`.
struct Level<'a> {
    w: usize,
    h: usize,
    ws: usize,
    hs: usize,
    ps: usize,
    stride: usize,
    i0: &'a [u8],
    i1: &'a [u8],
    i1ext: Vec<u8>,
    gx: Vec<i16>,
    gy: Vec<i16>,
}

/// The structure tensor's sums for each patch of the sparse grid.
struct Tensor {
    xx: Vec<f32>,
    yy: Vec<f32>,
    xy: Vec<f32>,
    x: Vec<f32>,
    y: Vec<f32>,
}

/// A patch of I0 against bilinearly sampled I1: where it starts in each and the four weights.
struct Patch {
    i0: usize,
    i1: usize,
    w: [f32; 4],
}

impl Level<'_> {
    /// `precomputeStructureTensor`: a box filter on the sparse grid, rows first.
    fn structure_tensor(&self) -> Tensor {
        let (w, h, ps, ws, st) = (self.w, self.h, self.ps, self.ws, self.stride);
        let mut aux = [vec![0f32; h * ws], vec![0f32; h * ws], vec![0f32; h * ws], vec![0f32; h * ws], vec![0f32; h * ws]];
        for i in 0..h {
            let (xr, yr) = (&self.gx[i * w..][..w], &self.gy[i * w..][..w]);
            let mut s = [0f32; 5];
            let terms = |j: usize| -> [i32; 5] {
                let (x, y) = (xr[j] as i32, yr[j] as i32);
                [x * x, y * y, x * y, x, y]
            };
            for j in 0..ps {
                let t = terms(j);
                for k in 0..5 {
                    s[k] += t[k] as f32;
                }
            }
            for k in 0..5 {
                aux[k][i * ws] = s[k];
            }
            let mut js = 1;
            for j in ps..w {
                let (t, o) = (terms(j), terms(j - ps));
                for k in 0..5 {
                    s[k] += (t[k] - o[k]) as f32;
                }
                if (j - ps + 1) % st == 0 {
                    for k in 0..5 {
                        aux[k][i * ws + js] = s[k];
                    }
                    js += 1;
                }
            }
        }
        let mut out = [vec![0f32; self.hs * ws], vec![0f32; self.hs * ws], vec![0f32; self.hs * ws], vec![0f32; self.hs * ws], vec![0f32; self.hs * ws]];
        let mut sum = vec![[0f32; 5]; ws];
        for i in 0..ps {
            for j in 0..ws {
                for k in 0..5 {
                    sum[j][k] += aux[k][i * ws + j];
                }
            }
        }
        for j in 0..ws {
            for k in 0..5 {
                out[k][j] = sum[j][k];
            }
        }
        let mut is = 1;
        for i in ps..h {
            for j in 0..ws {
                for k in 0..5 {
                    sum[j][k] += aux[k][i * ws + j] - aux[k][(i - ps) * ws + j];
                }
            }
            if (i - ps + 1) % st == 0 {
                for j in 0..ws {
                    for k in 0..5 {
                        out[k][is * ws + j] = sum[j][k];
                    }
                }
                is += 1;
            }
        }
        let [xx, yy, xy, x, y] = out;
        Tensor { xx, yy, xy, x, y }
    }

    /// INIT_BILINEAR_WEIGHTS: the patch at (i, j) moved by (u, v), clamped to I1's border.
    fn patch(&self, i: usize, j: usize, u: f32, v: f32) -> Patch {
        let (b, ps) = (BORDER as f32, self.ps as f32);
        let (lo, hi_i, hi_j) = (b - ps + 1.0, b + self.h as f32 - 1.0, b + self.w as f32 - 1.0);
        let ii = (i as f32 + v + b).max(lo).min(hi_i);
        let jj = (j as f32 + u + b).max(lo).min(hi_j);
        let (di, dj) = (ii - ii.floor(), jj - jj.floor());
        Patch {
            i0: i * self.w + j,
            i1: ii as usize * (self.w + 2 * BORDER) + jj as usize,
            w: [(1.0 - di) * (1.0 - dj), (1.0 - di) * dj, di * (1.0 - dj), di * dj],
        }
    }

    /// The difference at row r, column c of a patch: bilinear I1 minus I0.
    fn diff(&self, p: &Patch, r: usize, c: usize) -> f32 {
        let we = self.w + 2 * BORDER;
        let a = p.i1 + r * we + c;
        let s = &self.i1ext;
        p.w[0] * s[a] as f32 + p.w[1] * s[a + 1] as f32 + p.w[2] * s[a + we] as f32 + p.w[3] * s[a + we + 1] as f32
            - self.i0[p.i0 + r * self.w + c] as f32
    }

    /// `processPatchMeanNorm` (with the gradient sums) or `computeSSDMeanNorm` (without): the mean-normalised
    /// SSD, and the gradient-weighted sums for the flow update.
    fn mean_norm(&self, p: &Patch, grad: Option<(f32, f32)>) -> (f32, f32, f32) {
        let (ps, w) = (self.ps, self.w);
        let n = (ps * ps) as f32;
        let (sum_diff, sum_sq, sum_x, sum_y);
        if ps == 8 {
            let (mut d, mut q, mut x, mut y) = ([0f32; 4], [0f32; 4], [0f32; 4], [0f32; 4]);
            for r in 0..8 {
                for k in 0..4 {
                    let (l, rr) = (self.diff(p, r, k), self.diff(p, r, k + 4));
                    q[k] += l * l + rr * rr;
                    d[k] += l + rr;
                    if grad.is_some() {
                        let g = p.i0 + r * w + k;
                        x[k] += l * self.gx[g] as f32 + rr * self.gx[g + 4] as f32;
                        y[k] += l * self.gy[g] as f32 + rr * self.gy[g + 4] as f32;
                    }
                }
            }
            (sum_diff, sum_sq, sum_x, sum_y) = (reduce(d), reduce(q), reduce(x), reduce(y));
        } else {
            let (mut d, mut q, mut x, mut y) = (0f32, 0f32, 0f32, 0f32);
            for r in 0..ps {
                for c in 0..ps {
                    let v = self.diff(p, r, c);
                    d += v;
                    q += v * v;
                    if grad.is_some() {
                        x += v * self.gx[p.i0 + r * w + c] as f32;
                        y += v * self.gy[p.i0 + r * w + c] as f32;
                    }
                }
            }
            (sum_diff, sum_sq, sum_x, sum_y) = (d, q, x, y);
        }
        let (gxs, gys) = grad.unwrap_or((0.0, 0.0));
        (sum_sq - sum_diff * sum_diff / n, sum_x - sum_diff * gxs / n, sum_y - sum_diff * gys / n)
    }

    fn ssd(&self, i: usize, j: usize, u: f32, v: f32) -> f32 {
        self.mean_norm(&self.patch(i, j, u, v), None).0
    }

    /// `PatchInverseSearch_ParBody` for one stripe of patch rows: two sweeps (down-right, then up-left), each
    /// patch starting from the best of its own and its already-visited neighbours' vectors, then gradient descent.
    #[allow(clippy::too_many_arguments)]
    fn inverse_search(&self, from: usize, to: usize, sx: &mut [f32], sy: &mut [f32], ux: &[f32], uy: &[f32], t: &Tensor, inner: i32) {
        let (ws, hs, st, ps) = (self.ws as isize, self.hs, self.stride as isize, self.ps);
        let half = ps / 2;
        for iter in 0..2 {
            let (dir, start_is, end_is, start_js, end_js) = if iter % 2 == 0 {
                (1isize, from.min(hs) as isize, to.min(hs) as isize, 0isize, ws)
            } else {
                (-1, to.min(hs) as isize - 1, from.min(hs) as isize - 1, ws - 1, -1)
            };
            let mut i = start_is * st;
            let start_j = if dir == 1 { 0 } else { (ws - 1) * st };
            let mut is = start_is;
            while dir * is < dir * end_is {
                let mut j = start_j;
                let mut js = start_js;
                while dir * js < dir * end_js {
                    let k = (is * ws + js) as usize;
                    let (iu, ju) = (i as usize, j as usize);
                    if iter == 0 {
                        sx[k] = ux[(iu + half) * self.w + ju + half];
                        sy[k] = uy[(iu + half) * self.w + ju + half];
                    }
                    let mut min_ssd = self.ssd(iu, ju, sx[k], sy[k]);
                    if dir * js > dir * start_js {
                        let n = (is * ws + js - dir) as usize;
                        let c = self.ssd(iu, ju, sx[n], sy[n]);
                        if c < min_ssd {
                            min_ssd = c;
                            (sx[k], sy[k]) = (sx[n], sy[n]);
                        }
                    }
                    if dir * is > dir * start_is {
                        let n = ((is - dir) * ws + js) as usize;
                        let c = self.ssd(iu, ju, sx[n], sy[n]);
                        if c < min_ssd {
                            (sx[k], sy[k]) = (sx[n], sy[n]);
                        }
                    }
                    let (mut cu, mut cv) = (sx[k], sy[k]);
                    let mut det = t.xx[k] * t.yy[k] - t.xy[k] * t.xy[k];
                    if det.abs() < EPS {
                        det = EPS;
                    }
                    let (h11, h12, h22) = (t.yy[k] / det, -t.xy[k] / det, t.xx[k] / det);
                    let mut prev = INF;
                    for _ in 0..inner {
                        let (ssd, du, dv) = self.mean_norm(&self.patch(iu, ju, cu, cv), Some((t.x[k], t.y[k])));
                        cu -= h11 * du + h12 * dv;
                        cv -= h12 * du + h22 * dv;
                        if ssd >= prev {
                            break;
                        }
                        prev = ssd;
                    }
                    let (a, b) = ((cu - sx[k]) as f64, (cv - sy[k]) as f64);
                    if (a * a + b * b).sqrt() <= ps as f64 {
                        (sx[k], sy[k]) = (cu, cv);
                    }
                    j += dir * st;
                    js += dir;
                }
                i += dir * st;
                is += dir;
            }
        }
    }

    /// `Densification_ParBody`: each pixel's flow is the average of the overlapping patches' vectors, each
    /// weighted by how well it matches that pixel.
    fn densify(&self, sx: &[f32], sy: &[f32], ux: &mut [f32], uy: &mut [f32]) {
        let (w, h, ps, st, ws) = (self.w as isize, self.h as isize, self.ps as isize, self.stride as isize, self.ws as isize);
        let (mut start_is, mut end_is) = (0isize, -1isize);
        for i in 0..h {
            if i % st == 0 && i + ps <= h {
                end_is += 1;
            }
            if i - ps >= 0 && (i - ps) % st == 0 && start_is < end_is {
                start_is += 1;
            }
            let (mut start_js, mut end_js) = (0isize, -1isize);
            for j in 0..w {
                if j % st == 0 && j + ps <= w {
                    end_js += 1;
                }
                if j - ps >= 0 && (j - ps) % st == 0 && start_js < end_js {
                    start_js += 1;
                }
                let (mut sc, mut su, mut sv) = (0f32, 0f32, 0f32);
                for is in start_is..=end_is {
                    for js in start_js..=end_js {
                        let k = (is * ws + js) as usize;
                        let jm = (j as f32 + sx[k]).max(0.0).min(w as f32 - 1.0 - EPS);
                        let im = (i as f32 + sy[k]).max(0.0).min(h as f32 - 1.0 - EPS);
                        let (jl, il) = (jm as usize, im as usize);
                        let (ju, iu) = (jl + 1, il + 1);
                        let px = |y: usize, x: usize| self.i1[y * w as usize + x] as f32;
                        let diff = (jm - jl as f32) * (im - il as f32) * px(iu, ju)
                            + (ju as f32 - jm) * (im - il as f32) * px(iu, jl)
                            + (jm - jl as f32) * (iu as f32 - im) * px(il, ju)
                            + (ju as f32 - jm) * (iu as f32 - im) * px(il, jl)
                            - self.i0[(i * w + j) as usize] as f32;
                        let coef = 1.0 / diff.abs().max(1.0);
                        su += coef * sx[k];
                        sv += coef * sy[k];
                        sc += coef;
                    }
                }
                ux[(i * w + j) as usize] = su / sc;
                uy[(i * w + j) as usize] = sv / sc;
            }
        }
    }
}

/// `cv2.VariationalRefinement`'s settings.
pub struct Refine {
    pub fixed_point_iterations: usize,
    pub sor_iterations: usize,
    pub omega: f32,
    pub alpha: f32,
    pub delta: f32,
    pub gamma: f32,
    pub zeta: f32,
    pub epsilon: f32,
}

impl Refine {
    /// As DIS sets them.
    pub fn dis(iterations: usize) -> Refine {
        Refine { fixed_point_iterations: iterations, sor_iterations: 5, omega: 1.6, alpha: 20.0, delta: 5.0, gamma: 10.0, zeta: 0.1, epsilon: 0.01 }
    }
}

/// OpenCV's red-black layout of a float picture: the pixels whose row + column is even ("red") and odd
/// ("black") in two buffers, each with a repeated border all round.
#[derive(Clone)]
struct Rb {
    red: Vec<f32>,
    black: Vec<f32>,
    bw: usize,
    rows: usize,
    red_even: usize,
    red_odd: usize,
    black_even: usize,
    black_odd: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Colour {
    Red,
    Black,
}

impl Rb {
    fn new(w: usize, h: usize) -> Rb {
        let bw = w.div_ceil(2) + 2;
        let (re, ro, be, bo) = if w % 2 == 0 { (bw - 2, bw - 2, bw - 2, bw - 2) } else { (bw - 2, bw - 3, bw - 3, bw - 2) };
        Rb { red: vec![0.0; (h + 2) * bw], black: vec![0.0; (h + 2) * bw], bw, rows: h + 2, red_even: re, red_odd: ro, black_even: be, black_odd: bo }
    }

    fn buf(&self, c: Colour) -> &Vec<f32> {
        if c == Colour::Red { &self.red } else { &self.black }
    }

    fn buf_mut(&mut self, c: Colour) -> &mut Vec<f32> {
        if c == Colour::Red { &mut self.red } else { &mut self.black }
    }

    /// Row length of colour `c` on picture row `i`.
    fn len(&self, c: Colour, i: usize) -> usize {
        match (c, i % 2) {
            (Colour::Red, 0) => self.red_even,
            (Colour::Red, _) => self.red_odd,
            (Colour::Black, 0) => self.black_even,
            (Colour::Black, _) => self.black_odd,
        }
    }

    /// `splitCheckerboard`.
    fn split(w: usize, h: usize, src: &[f32]) -> Rb {
        let mut d = Rb::new(w, h);
        let bw = d.bw;
        for i in 0..h {
            let s = &src[i * w..][..w];
            let base = (i + 1) * bw;
            d.red[base] = s[0];
            d.black[base] = s[0];
            let mut bj = 1;
            let mut j = 0;
            let even = i % 2 == 0;
            while j + 1 < w {
                let (a, b) = (s[j], s[j + 1]);
                if even {
                    (d.red[base + bj], d.black[base + bj]) = (a, b);
                } else {
                    (d.black[base + bj], d.red[base + bj]) = (a, b);
                }
                bj += 1;
                j += 2;
            }
            if j < w {
                d.red[base + bj] = s[j];
                d.black[base + bj] = s[j];
            } else {
                j -= 1;
            }
            d.red[base + bw - 1] = s[j];
            d.black[base + bw - 1] = s[j];
        }
        d.top_bottom();
        d
    }

    fn top_bottom(&mut self) {
        let (bw, last) = (self.bw, self.rows - 1);
        for (dst, src) in [(last, last - 1), (0, 1)] {
            let (r, b) = (self.black[src * bw..][..bw].to_vec(), self.red[src * bw..][..bw].to_vec());
            self.red[dst * bw..][..bw].copy_from_slice(&r);
            self.black[dst * bw..][..bw].copy_from_slice(&b);
        }
    }

    /// `mergeCheckerboard`.
    fn merge(&self, w: usize, h: usize) -> Vec<f32> {
        let mut out = vec![0f32; w * h];
        for i in 0..h {
            let base = (i + 1) * self.bw;
            let (first, second) = if i % 2 == 0 { (&self.red, &self.black) } else { (&self.black, &self.red) };
            let mut bj = 1;
            let mut j = 0;
            while j + 1 < w {
                out[i * w + j] = first[base + bj];
                out[i * w + j + 1] = second[base + bj];
                bj += 1;
                j += 2;
            }
            if j < w {
                out[i * w + j] = first[base + bj];
            }
        }
        out
    }

    /// `updateRepeatedBorders`.
    fn repeat_borders(&mut self) {
        let bw = self.bw;
        for i in 0..self.rows - 2 {
            let base = (i + 1) * bw;
            if i % 2 == 0 {
                self.black[base] = self.red[base + 1];
                if self.red_even > self.black_even {
                    self.black[base + self.black_even + 1] = self.red[base + self.red_even];
                } else {
                    self.red[base + self.red_even + 1] = self.black[base + self.black_even];
                }
            } else {
                self.red[base] = self.black[base + 1];
                if self.red_odd < self.black_odd {
                    self.red[base + self.red_odd + 1] = self.black[base + self.black_odd];
                } else {
                    self.black[base + self.black_odd + 1] = self.red[base + self.red_odd];
                }
            }
        }
        self.top_bottom();
    }
}

fn other(c: Colour) -> Colour {
    if c == Colour::Red { Colour::Black } else { Colour::Red }
}

/// Offset of the "next" element (right neighbour, other colour) on picture row i, from the row start.
fn next_offset(c: Colour, i: usize) -> usize {
    match (c, i % 2) {
        (Colour::Red, 0) | (Colour::Black, 1) => 1,
        _ => 2,
    }
}

/// `VariationalRefinement.calcUV(i0, i1, u, v)` on 8-bit pictures: refines the flow (u, v) in place.
pub fn refine(i0: &[u8], i1: &[u8], w: usize, h: usize, u: &mut [f32], v: &mut [f32], p: &Refine) -> Result<(), String> {
    // prepareBuffers
    let mx: Vec<f32> = (0..w * h).map(|k| (k % w) as f32 + u[k]).collect();
    let my: Vec<f32> = (0..w * h).map(|k| (k / w) as f32 + v[k]).collect();
    let i1f: Vec<f32> = i1.iter().map(|&b| b as f32).collect();
    let warped = remap_linear(&i1f, w, h, &mx, &my);
    let avg: Vec<f32> = i0.iter().zip(&warped).map(|(&a, &b)| a as f32 * 0.5 + b * 0.5 + 0.0).collect();
    let iz: Vec<f32> = warped.iter().zip(i0).map(|(&b, &a)| b - a as f32).collect();
    let ix = sobel1(&avg, w, h, true);
    let iy = sobel1(&avg, w, h, false);
    let ixz = sobel1(&iz, w, h, true);
    let iyz = sobel1(&iz, w, h, false);
    let ixx = sobel1(&ix, w, h, true);
    let ixy = sobel1(&ix, w, h, false);
    let iyy = sobel1(&iy, w, h, false);
    let split = |a: &[f32]| Rb::split(w, h, a);
    let (ix, iy, iz, ixx, ixy, iyy, ixz, iyz) = (split(&ix), split(&iy), split(&iz), split(&ixx), split(&ixy), split(&iyy), split(&ixz), split(&iyz));
    let blank = Rb::new(w, h);
    let (mut a11, mut a12, mut a22, mut b1, mut b2, mut weights) = (blank.clone(), blank.clone(), blank.clone(), blank.clone(), blank.clone(), blank.clone());

    // calcUV
    let (wu, wv) = (split(u), split(v));
    let (mut tu, mut tv) = (wu.clone(), wv.clone());
    let (mut du, mut dv) = (blank.clone(), blank.clone());
    let bw = blank.bw;
    let zeta2 = p.zeta * p.zeta;
    let eps2 = p.epsilon * p.epsilon;
    let (gamma2, delta2, alpha2) = (p.gamma / 2.0, p.delta / 2.0, p.alpha / 2.0);
    for _ in 0..p.fixed_point_iterations {
        // ComputeDataTerm_ParBody, red then black
        for c in [Colour::Red, Colour::Black] {
            for i in 0..h {
                let o = (i + 1) * bw + 1;
                let len = ix.len(c, i);
                let simd = if len >= 4 { (len - 4) / 4 * 4 + 4 } else { 0 };
                for j in 0..len {
                    let k = o + j;
                    let g = |b: &Rb| b.buf(c)[k];
                    let (x, y, z, ddu, ddv) = (g(&ix), g(&iy), g(&iz), g(&du), g(&dv));
                    let norm = x * x + y * y + zeta2;
                    let ik1z = z + x * ddu + y * ddv;
                    let wt = (delta2 / (ik1z * ik1z / norm + eps2).sqrt()) / norm;
                    let mut p11 = wt * (x * x) + zeta2;
                    let mut p12 = wt * (x * y);
                    let mut p22 = wt * (y * y) + zeta2;
                    let (mut q1, mut q2) = if j < simd { (0.0 - wt * (z * x), 0.0 - wt * (z * y)) } else { (-wt * (z * x), -wt * (z * y)) };
                    let (xx, xy, yy, xz, yz) = (g(&ixx), g(&ixy), g(&iyy), g(&ixz), g(&iyz));
                    let n1 = xx * xx + xy * xy + zeta2;
                    let n2 = yy * yy + xy * xy + zeta2;
                    let zx = xz + xx * ddu + xy * ddv;
                    let zy = yz + xy * ddu + yy * ddv;
                    let wt = gamma2 / (zx * zx / n1 + zy * zy / n2 + eps2).sqrt();
                    p11 += wt * (xx * xx / n1 + xy * xy / n2);
                    p12 += wt * (xx * xy / n1 + xy * yy / n2);
                    p22 += wt * (xy * xy / n1 + yy * yy / n2);
                    q1 -= wt * (xx * xz / n1 + xy * yz / n2);
                    q2 -= wt * (xy * xz / n1 + yy * yz / n2);
                    a11.buf_mut(c)[k] = p11;
                    a12.buf_mut(c)[k] = p12;
                    a22.buf_mut(c)[k] = p22;
                    b1.buf_mut(c)[k] = q1;
                    b2.buf_mut(c)[k] = q2;
                }
            }
        }
        // ComputeSmoothnessTermHorPass_ParBody, red then black
        for c in [Colour::Red, Colour::Black] {
            let n = other(c);
            for i in 0..h {
                let o = (i + 1) * bw + 1;
                let on = (i + 1) * bw + next_offset(c, i);
                let or = (i + 2) * bw + 1;
                let len = a11.len(c, i);
                let differ = a11.len(c, 0) != a11.len(c, 1);
                let touches = if i % 2 == 0 { differ == (c == Colour::Red) } else { differ != (c == Colour::Red) };
                for j in 0..len {
                    let (cu, cv) = (tu.buf(c)[o + j], tv.buf(c)[o + j]);
                    let ux = tu.buf(n)[on + j] - cu;
                    let vx = tv.buf(n)[on + j] - cv;
                    let uy = tu.buf(n)[or + j] - cu;
                    let vy = tv.buf(n)[or + j] - cv;
                    let wt = alpha2 / (ux * ux + vx * vx + uy * uy + vy * vy + eps2).sqrt();
                    weights.buf_mut(c)[o + j] = wt;
                    if j + 1 == len && touches {
                        continue;
                    }
                    let ux = wt * (wu.buf(n)[on + j] - wu.buf(c)[o + j]);
                    let vx = wt * (wv.buf(n)[on + j] - wv.buf(c)[o + j]);
                    b1.buf_mut(c)[o + j] += ux;
                    a11.buf_mut(c)[o + j] += wt;
                    b2.buf_mut(c)[o + j] += vx;
                    a22.buf_mut(c)[o + j] += wt;
                    b1.buf_mut(n)[on + j] -= ux;
                    a11.buf_mut(n)[on + j] += wt;
                    b2.buf_mut(n)[on + j] -= vx;
                    a22.buf_mut(n)[on + j] += wt;
                }
            }
        }
        // ComputeSmoothnessTermVertPass_ParBody (all rows but the last), red then black
        for c in [Colour::Red, Colour::Black] {
            let n = other(c);
            for i in 0..h.saturating_sub(1) {
                let o = (i + 1) * bw + 1;
                let or = (i + 2) * bw + 1;
                for j in 0..a11.len(c, i) {
                    let wt = weights.buf(c)[o + j];
                    let uy = wt * (wu.buf(n)[or + j] - wu.buf(c)[o + j]);
                    let vy = wt * (wv.buf(n)[or + j] - wv.buf(c)[o + j]);
                    b1.buf_mut(c)[o + j] += uy;
                    a11.buf_mut(c)[o + j] += wt;
                    b2.buf_mut(c)[o + j] += vy;
                    a22.buf_mut(c)[o + j] += wt;
                    b1.buf_mut(n)[or + j] -= uy;
                    a11.buf_mut(n)[or + j] += wt;
                    b2.buf_mut(n)[or + j] -= vy;
                    a22.buf_mut(n)[or + j] += wt;
                }
            }
        }
        // RedBlackSOR_ParBody
        for _ in 0..p.sor_iterations {
            for c in [Colour::Red, Colour::Black] {
                let n = other(c);
                for i in 0..h {
                    let o = (i + 1) * bw + 1;
                    let on = (i + 1) * bw + next_offset(c, i);
                    let or = (i + 2) * bw + 1;
                    let op = i * bw + 1;
                    for j in 0..a11.len(c, i) {
                        let (wn, w0, wp) = (weights.buf(n), weights.buf(c), weights.buf(n));
                        let su = wn[on + j - 1] * du.buf(n)[on + j - 1] + w0[o + j] * du.buf(n)[on + j] + wp[op + j] * du.buf(n)[op + j]
                            + w0[o + j] * du.buf(n)[or + j];
                        let sv = wn[on + j - 1] * dv.buf(n)[on + j - 1] + w0[o + j] * dv.buf(n)[on + j] + wp[op + j] * dv.buf(n)[op + j]
                            + w0[o + j] * dv.buf(n)[or + j];
                        let k = o + j;
                        let (pu, pv) = (du.buf(c)[k], dv.buf(c)[k]);
                        let nu = pu + p.omega * ((su + b1.buf(c)[k] - pv * a12.buf(c)[k]) / a11.buf(c)[k] - pu);
                        du.buf_mut(c)[k] = nu;
                        let nv = pv + p.omega * ((sv + b2.buf(c)[k] - nu * a12.buf(c)[k]) / a22.buf(c)[k] - pv);
                        dv.buf_mut(c)[k] = nv;
                    }
                }
            }
        }
        for (t, base, d) in [(&mut tu, &wu, &du), (&mut tv, &wv, &dv)] {
            for (x, (a, b)) in t.red.iter_mut().zip(base.red.iter().zip(&d.red)) {
                *x = a + b;
            }
            for (x, (a, b)) in t.black.iter_mut().zip(base.black.iter().zip(&d.black)) {
                *x = a + b;
            }
            t.repeat_borders();
        }
    }
    u.copy_from_slice(&tu.merge(w, h));
    v.copy_from_slice(&tv.merge(w, h));
    Ok(())
}
