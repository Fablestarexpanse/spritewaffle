//! The contact sheet: a numbered grid of a clip's frames, 8 across in 128 px boxes (port of
//! `spritewaffle/frames/contact.py`). Each frame is resized as Pillow resizes it (bilinear when it shrinks,
//! nearest when it grows), so the pictures are Pillow's. The numbers are drawn with a small built-in font:
//! Pillow draws them with its own TrueType font, so the label boxes are the one place the two differ.

use crate::cv::Img;

const PRECISION_BITS: u32 = 32 - 8 - 2;

/// Pillow's `precompute_coeffs` with the bilinear filter, made fixed-point as `normalize_coeffs_8bpc` does:
/// for each output pixel, the first input pixel and the weights.
fn coeffs(in_size: usize, out_size: usize) -> Vec<(usize, Vec<i64>)> {
    let scale = in_size as f64 / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = filterscale; // the bilinear filter's support is 1
    (0..out_size).map(|xx| {
        let center = (xx as f64 + 0.5) * scale;
        let ss = 1.0 / filterscale;
        let xmin = ((center - support + 0.5) as i64).max(0) as usize;
        let xmax = ((center + support + 0.5) as i64).min(in_size as i64) as usize - xmin;
        let w: Vec<f64> = (0..xmax).map(|x| (1.0 - (((x + xmin) as f64 - center + 0.5) * ss).abs()).max(0.0)).collect();
        let ww: f64 = w.iter().sum();
        let k = w.iter().map(|v| {
            let v = if ww != 0.0 { v / ww } else { *v };
            (if v < 0.0 { -0.5 + v * (1u64 << PRECISION_BITS) as f64 } else { 0.5 + v * (1u64 << PRECISION_BITS) as f64 }) as i64
        }).collect();
        (xmin, k)
    }).collect()
}

fn clip8(v: i64) -> u8 {
    (v >> PRECISION_BITS).clamp(0, 255) as u8
}

/// `Image.resize(size, Image.BILINEAR)` of an RGB picture: across, then down.
pub fn resize_bilinear(img: &Img, w: usize, h: usize) -> Img {
    let cn = img.cn;
    let mut across = img.clone();
    if w != img.w {
        let k = coeffs(img.w, w);
        let mut px = vec![0u8; w * img.h * cn];
        for y in 0..img.h {
            for (x, (xmin, kk)) in k.iter().enumerate() {
                for c in 0..cn {
                    let mut ss: i64 = 1 << (PRECISION_BITS - 1);
                    for (i, kv) in kk.iter().enumerate() {
                        ss += img.px[(y * img.w + xmin + i) * cn + c] as i64 * kv;
                    }
                    px[(y * w + x) * cn + c] = clip8(ss);
                }
            }
        }
        across = Img::new(w, img.h, cn, px);
    }
    if h == across.h {
        return across;
    }
    let k = coeffs(across.h, h);
    let mut px = vec![0u8; w * h * cn];
    for (y, (ymin, kk)) in k.iter().enumerate() {
        for x in 0..w {
            for c in 0..cn {
                let mut ss: i64 = 1 << (PRECISION_BITS - 1);
                for (i, kv) in kk.iter().enumerate() {
                    ss += across.px[((ymin + i) * w + x) * cn + c] as i64 * kv;
                }
                px[(y * w + x) * cn + c] = clip8(ss);
            }
        }
    }
    Img::new(w, h, cn, px)
}

/// `Image.resize(size, Image.NEAREST)`: Pillow's `ImagingScaleAffine`, which steps a double from the first
/// pixel's centre and takes the input pixel it lands in.
pub fn resize_nearest(img: &Img, w: usize, h: usize) -> Img {
    let (ax, ay) = (img.w as f64 / w as f64, img.h as f64 / h as f64);
    let coord = |v: f64| if v < 0.0 { usize::MAX } else { v as usize };
    let mut xo = ax * 0.5;
    let xin: Vec<usize> = (0..w).map(|_| {
        let v = coord(xo);
        xo += ax;
        v
    }).collect();
    let cn = img.cn;
    let mut px = vec![0u8; w * h * cn];
    let mut yo = ay * 0.5;
    for y in 0..h {
        let yi = coord(yo);
        yo += ay;
        if yi >= img.h {
            continue;
        }
        for (x, &xi) in xin.iter().enumerate() {
            if xi < img.w {
                px[(y * w + x) * cn..(y * w + x + 1) * cn].copy_from_slice(&img.px[(yi * img.w + xi) * cn..(yi * img.w + xi + 1) * cn]);
            }
        }
    }
    Img::new(w, h, cn, px)
}

/// 3 x 5 digits, one row a byte (bit 2 = left column).
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 1, 1], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
];

/// The label boxes, `(x0, y0, x1, y1)` inclusive, as `contact.py` draws them: where the sheets may differ.
pub fn label_boxes(n: usize, cols: usize, cell: usize) -> Vec<(usize, usize, usize, usize)> {
    (0..n).map(|i| {
        let (x, y) = ((i % cols) * cell, (i / cols) * cell);
        (x, y, x + 8 * i.to_string().len() + 4, y + 14)
    }).collect()
}

/// `contact.contact_sheet(frames)`: RGB frames in a grid of 8 across, each fitted into a 128 px box (aspect
/// kept, centred) on dark grey, its number top-left in yellow on black.
pub fn contact_sheet(frames: &[Img]) -> Img {
    let (cols, cell) = (8, 128);
    let rows = frames.len().div_ceil(cols);
    let (sw, sh) = (cols * cell, rows * cell);
    let mut px: Vec<u8> = std::iter::repeat_n([40u8, 40, 40], sw * sh).flatten().collect();
    let mut put = |x: usize, y: usize, c: [u8; 3]| {
        if x < sw && y < sh {
            px[(y * sw + x) * 3..(y * sw + x) * 3 + 3].copy_from_slice(&c);
        }
    };
    for (i, f) in frames.iter().enumerate() {
        let rgb = Img::new(f.w, f.h, 3, f.rgb());
        let k = (cell as f64 / rgb.w as f64).min(cell as f64 / rgb.h as f64);
        let (tw, th) = (((rgb.w as f64 * k) as usize).max(1), ((rgb.h as f64 * k) as usize).max(1));
        let thumb = if k >= 1.0 { resize_nearest(&rgb, tw, th) } else { resize_bilinear(&rgb, tw, th) };
        let (x, y) = ((i % cols) * cell, (i / cols) * cell);
        let (ox, oy) = (x + (cell - tw.min(cell)) / 2, y + (cell - th.min(cell)) / 2);
        for ty in 0..th {
            for tx in 0..tw {
                let p = &thumb.px[(ty * tw + tx) * 3..(ty * tw + tx) * 3 + 3];
                put(ox + tx, oy + ty, [p[0], p[1], p[2]]);
            }
        }
        let (bx0, by0, bx1, by1) = label_boxes(i + 1, cols, cell)[i];
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                put(bx, by, [0, 0, 0]);
            }
        }
        for (d, ch) in i.to_string().bytes().enumerate() {
            let glyph = DIGITS[(ch - b'0') as usize];
            for (gy, row) in glyph.iter().enumerate() {
                for gx in 0..3 {
                    if row & (4 >> gx) != 0 {
                        for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            put(x + 3 + d * 8 + gx * 2 + sx, y + 2 + gy * 2 + sy, [255, 255, 0]);
                        }
                    }
                }
            }
        }
    }
    Img::new(sw, sh, 3, px)
}
