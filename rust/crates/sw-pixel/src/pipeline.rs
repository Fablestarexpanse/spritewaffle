//! Pixelizer: a batch of frames (one clip, or a job's stills) to pixel art on one grid with one palette
//! (port of `spritewaffle/pixel/pipeline.py`).

use crate::color::{hex_to_rgb, oklab_to_srgb_rows, srgb_to_oklab_rows};
use crate::grid::{self, Grid};
use crate::palette::{self, Cells};
use crate::{chroma, cleanup, np, quantize, Rgba};

/// The palette: a size to fit, or a fixed list of colours.
#[derive(Clone, Debug, PartialEq)]
pub enum Palette {
    Size(usize),
    Fixed(Vec<[u8; 3]>),
}

#[derive(Clone, Debug)]
pub struct Params {
    pub palette: Palette,
    /// Family: keep these colours exactly, fit up to half the size for the rest.
    pub base_palette: Option<Vec<[u8; 3]>>,
    /// Manual grid (source px per art px).
    pub pixel_size: Option<usize>,
    /// Sprite height in art px; used when no grid is detected.
    pub target_height: Option<usize>,
    /// "all" or "edge".
    pub despill_all: bool,
    pub green_gaps: bool,
    pub looped: bool,
    /// none | dark_1px | selout
    pub outline: String,
    /// A grid and nearest-neighbour pre-scale already chosen (Python's `locked_grid`): no detection, no
    /// fallback. Frame repair redoes one frame with the clip's recorded grid.
    pub locked_grid: Option<(Grid, f64)>,
}

impl Default for Params {
    fn default() -> Params {
        Params { palette: Palette::Size(16), base_palette: None, pixel_size: None, target_height: None,
                 despill_all: true, green_gaps: false, looped: false, outline: "none".into(), locked_grid: None }
    }
}

const ALPHA_THRESHOLD: f64 = 0.5;
const SPECK_PX: usize = 16;
const HYSTERESIS: f64 = 0.03;
const ORPHAN_DELTA: f64 = 0.1;
const SEED: u32 = 0;

pub struct Result {
    /// Per frame, `w` x `h` palette indices, -1 transparent.
    pub indices: Vec<Vec<i32>>,
    pub w: usize,
    pub h: usize,
    pub palette: Vec<[u8; 3]>,
    pub grid: Grid,
    /// Nearest-neighbour pre-scale applied before the grid (fallback only).
    pub resample: f64,
}

impl Result {
    pub fn rgba(&self, f: usize) -> Rgba {
        let mut px = vec![0u8; self.w * self.h * 4];
        for (i, &k) in self.indices[f].iter().enumerate() {
            if k >= 0 {
                let c = self.palette[k as usize];
                px[i * 4..i * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        Rgba { w: self.w, h: self.h, px }
    }
}

/// A frame as RGBA with hard alpha: RGB (or fully opaque RGBA) is keyed off the green, else the alpha
/// is cut at 128. Then specks below 16 px go.
pub fn ensure_rgba(f: &Rgba, despill_all: bool, green_gaps: bool) -> Rgba {
    let px = if f.px.chunks_exact(4).all(|p| p[3] == 255) {
        let rgb: Vec<u8> = f.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        chroma::key_with(&rgb, f.w, f.h, despill_all, green_gaps)
    } else {
        f.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], if p[3] >= 128 { 255 } else { 0 }]).collect()
    };
    Rgba { w: f.w, h: f.h, px: chroma::remove_specks(&px, f.w, f.h, SPECK_PX) }
}

/// No real grid: a pixel size that makes the median sprite `target_height` art px tall.
fn fallback_grid(frames: &[Rgba], target_height: Option<usize>) -> (Grid, f64) {
    let Some(target) = target_height.filter(|t| *t > 0) else { return (Grid::plain(1, "fallback"), 1.0) };
    let heights: Vec<f64> = frames.iter().filter_map(|f| {
        let rows: Vec<usize> = (0..f.h).filter(|y| (0..f.w).any(|x| f.px[(y * f.w + x) * 4 + 3] > 0)).collect();
        Some((rows.last()? - rows.first()? + 1) as f64)
    }).collect();
    let s_float = if heights.is_empty() { 1.0 } else { f64::max(1.0, np::median(&heights) / target as f64) };
    let s = (s_float.round_ties_even() as usize).max(1);
    (Grid::plain(s, "fallback"), s as f64 / s_float)
}

/// OpenCV's `resize(..., INTER_NEAREST)`: source pixel floor(x * src / dst).
pub fn resize_nearest(f: &Rgba, dw: usize, dh: usize) -> Rgba {
    let (ifx, ify) = (1.0 / (dw as f64 / f.w as f64), 1.0 / (dh as f64 / f.h as f64));
    let xs: Vec<usize> = (0..dw).map(|x| ((x as f64 * ifx).floor() as usize).min(f.w - 1)).collect();
    let mut px = Vec::with_capacity(dw * dh * 4);
    for y in 0..dh {
        let sy = ((y as f64 * ify).floor() as usize).min(f.h - 1);
        for &sx in &xs {
            let i = (sy * f.w + sx) * 4;
            px.extend_from_slice(&f.px[i..i + 4]);
        }
    }
    Rgba { w: dw, h: dh, px }
}

/// `clip(rint(oklab_to_srgb(lab)), 0, 255)` of a whole palette (one array, as Python converts it).
fn to_rgb(lab: &[[f64; 3]]) -> Vec<[u8; 3]> {
    oklab_to_srgb_rows(lab).into_iter().map(|c| c.map(|v| v.round_ties_even().clamp(0.0, 255.0) as u8)).collect()
}

/// Oklab of each frame's cells, converted as numpy converts an (F, h, w, 3) array: one matrix product
/// per row of `w` cells.
pub fn frame_lab(f: &Rgba) -> Vec<[f64; 3]> {
    let cells: Vec<[f64; 3]> = f.px.chunks_exact(4).map(|c| [c[0] as f64, c[1] as f64, c[2] as f64]).collect();
    cells.chunks(f.w.max(1)).flat_map(srgb_to_oklab_rows).collect()
}

pub fn pixelize(frames: &[Rgba], p: &Params) -> std::result::Result<Result, String> {
    assert!(!frames.is_empty(), "no frames to pixelize");
    let mut rgba: Vec<Rgba> = frames.iter().map(|f| ensure_rgba(f, p.despill_all, p.green_gaps)).collect();
    let (g, scale) = match (&p.locked_grid, p.pixel_size) {
        (Some((g, scale)), _) => (g.clone(), *scale),
        (None, Some(size)) => (Grid::plain(size, "override"), 1.0),
        (None, None) => {
            let g = grid::detect(&rgba);
            if g.confident { (g, 1.0) } else { fallback_grid(&rgba, p.target_height) }
        }
    };
    if (scale - 1.0).abs() > 0.01 {
        let (w, h) = (rgba[0].w, rgba[0].h);
        let size = (((w as f64 * scale).round_ties_even() as usize).max(1), ((h as f64 * scale).round_ties_even() as usize).max(1));
        rgba = rgba.iter().map(|f| resize_nearest(f, size.0, size.1)).collect();
    }
    let small: Vec<Rgba> = rgba.iter().map(|f| grid::downscale(f, g.size, g.ox, g.oy, ALPHA_THRESHOLD)).collect();
    let (w, h) = (small[0].w, small[0].h);
    let alpha: Vec<Vec<bool>> = small.iter().map(|f| f.px.chunks_exact(4).map(|c| c[3] > 0).collect()).collect();
    let lab: Vec<Vec<[f64; 3]>> = small.iter().map(frame_lab).collect();
    let any = alpha.iter().any(|a| a.iter().any(|v| *v));
    let cells = Cells { lab: &lab, alpha: &alpha, w, h };
    let as_lab = |cs: &[[u8; 3]]| -> Vec<[f64; 3]> { srgb_to_oklab_rows(&cs.iter().map(|c| c.map(|v| v as f64)).collect::<Vec<_>>()) };
    let pal_lab: Vec<[f64; 3]> = match (&p.palette, &p.base_palette) {
        (Palette::Fixed(cs), _) => as_lab(cs),
        (Palette::Size(n), Some(base)) if any && !base.is_empty() => palette::extend(&cells, &as_lab(base), (n / 2).max(1), true, SEED),
        (Palette::Size(n), _) if any => palette::fit(&cells, *n, true, SEED),
        _ => vec![[0.0; 3]],
    };
    let idx = quantize::assign(&lab, &alpha, &pal_lab, HYSTERESIS, p.looped);
    let idx: Vec<Vec<i32>> = idx.iter().map(|i| cleanup::remove_orphans(i, w, h, &pal_lab, ORPHAN_DELTA)).collect();
    let pal_rgb: Vec<[u8; 3]> = match (&p.palette, &p.base_palette) {
        (Palette::Fixed(cs), _) => cs.clone(),
        // base colours stay exact (no Oklab round trip)
        (Palette::Size(_), Some(base)) if any && !base.is_empty() => base.iter().copied().chain(to_rgb(&pal_lab[base.len()..])).collect(),
        _ => to_rgb(&pal_lab),
    };
    let idx = if p.outline == "none" { idx } else {
        idx.iter().map(|i| cleanup::outline(i, w, h, &pal_rgb, &p.outline)).collect::<std::result::Result<_, _>>()?
    };
    Ok(Result { indices: idx, w, h, palette: pal_rgb, grid: g, resample: scale })
}

/// `#rrggbb` (either case) to RGB.
pub fn colours(hex: &[String]) -> std::result::Result<Vec<[u8; 3]>, String> {
    hex.iter().map(|h| hex_to_rgb(h).ok_or_else(|| format!("{h} is not a #RRGGBB colour"))).collect()
}
