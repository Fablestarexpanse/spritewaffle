//! Voxels from a 3D model (port of the parts of `stack/mesh3d.py` the stack build uses): a glTF binary read
//! (triangles, vertex colours), its surface sampled with numpy's seeded generator into a grid `height` voxels
//! tall, the inside filled, one-voxel strands trimmed, and the colours put on a pixel-art palette. Every draw
//! and sum is numpy's, in numpy's order: the voxels and the palette must be Python's to the bit.

use std::path::Path;

use serde_json::Value;
use sw_pixel::color::{hex_to_rgb, oklab_to_srgb_rows, srgb_to_oklab_rows};
use sw_pixel::nprand::Rng;
use sw_pixel::palette::{self, Cells};
use sw_pixel::np;

/// A voxel grid: `h` layers (0 = bottom), each `d` rows (0 = front) of `w`; `at(z, y, x)`.
pub struct Grid {
    pub h: usize,
    pub d: usize,
    pub w: usize,
    pub occ: Vec<bool>,
    pub col: Vec<[u8; 3]>,
}

impl Grid {
    pub fn at(&self, z: usize, y: usize, x: usize) -> usize {
        (z * self.d + y) * self.w + x
    }
}

/// A triangle mesh: positions, sRGB vertex colours, faces.
pub struct Mesh {
    pub pos: Vec<[f64; 3]>,
    pub col: Vec<[u8; 3]>,
    pub faces: Vec<[usize; 3]>,
}

fn le(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// One accessor's values as rows of `n` numbers: integers as they are, normalised integers divided by their
/// type's largest value in float32 (numpy's `astype(float32) / iinfo.max`).
fn accessor(js: &Value, bin: &[u8], i: &Value) -> Result<(Vec<f64>, usize), String> {
    let bad = || "the 3D model cannot be read: an accessor is broken".to_string();
    let a = &js["accessors"][i.as_u64().ok_or_else(bad)? as usize];
    let bv = &js["bufferViews"][a["bufferView"].as_u64().ok_or_else(bad)? as usize];
    let (size, kind) = match a["componentType"].as_u64() {
        Some(5120) => (1, 'i'),
        Some(5121) => (1, 'u'),
        Some(5122) => (2, 'i'),
        Some(5123) => (2, 'u'),
        Some(5125) => (4, 'u'),
        Some(5126) => (4, 'f'),
        _ => return Err(bad()),
    };
    let n = match a["type"].as_str() {
        Some("SCALAR") => 1,
        Some("VEC2") => 2,
        Some("VEC3") => 3,
        Some("VEC4") => 4,
        Some("MAT4") => 16,
        _ => return Err(bad()),
    };
    let count = a["count"].as_u64().ok_or_else(bad)? as usize;
    let start = bv["byteOffset"].as_u64().unwrap_or(0) as usize + a["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = match bv["byteStride"].as_u64().unwrap_or(0) as usize {
        0 => size * n,
        s => s,
    };
    let normalized = a["normalized"].as_bool().unwrap_or(false) && kind != 'f';
    let max = |v: f64| -> f32 {
        match (kind, size) {
            ('u', 1) => 255.0,
            ('u', 2) => 65535.0,
            ('u', _) => u32::MAX as f32,
            ('i', 1) => 127.0,
            ('i', _) => 32767.0,
            _ => v as f32,
        }
    };
    let mut out = Vec::with_capacity(count * n);
    for r in 0..count {
        for c in 0..n {
            let at = start + r * stride + c * size;
            let raw = bin.get(at..at + size).ok_or_else(bad)?;
            let v = match (kind, size) {
                ('u', 1) => raw[0] as f64,
                ('i', 1) => raw[0] as i8 as f64,
                ('u', 2) => u16::from_le_bytes([raw[0], raw[1]]) as f64,
                ('i', 2) => i16::from_le_bytes([raw[0], raw[1]]) as f64,
                ('u', 4) => u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as f64,
                _ => f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as f64,
            };
            out.push(if normalized { (v as f32 / max(v)) as f64 } else { v });
        }
    }
    Ok((out, n))
}

/// `mesh3d.read_glb`: every triangle primitive (mode 4) of every mesh; vertices without colours are mid grey.
/// glTF colours are linear: turned to sRGB, as 0..1 (or 0..255 when any is above 1.001).
pub fn read_glb(path: &Path, shown: &str) -> Result<Mesh, String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read {shown}: {e}"))?;
    if data.get(0..4) != Some(b"glTF") || le(&data, 4) != Some(2) {
        return Err(format!("{shown} is not a glTF 2 binary"));
    }
    let (mut off, mut js, mut bin) = (12usize, None, &[][..]);
    while off < data.len() {
        let (Some(len), Some(kind)) = (le(&data, off), data.get(off + 4..off + 8)) else { return Err(format!("{shown} is cut short")) };
        let chunk = &data[(off + 8).min(data.len())..(off + 8 + len as usize).min(data.len())];
        match kind {
            b"JSON" => js = Some(serde_json::from_slice::<Value>(chunk).map_err(|e| format!("{shown} cannot be read: {e}"))?),
            b"BIN\0" => bin = chunk,
            _ => {}
        }
        off += 8 + len as usize;
    }
    let js = js.ok_or_else(|| format!("{shown} has no JSON chunk"))?;
    let (mut pos, mut col, mut faces) = (Vec::new(), Vec::new(), Vec::new());
    for mesh in js["meshes"].as_array().into_iter().flatten() {
        for prim in mesh["primitives"].as_array().into_iter().flatten() {
            if prim["mode"].as_u64().unwrap_or(4) != 4 {
                continue;
            }
            let base = pos.len();
            let (p, n) = accessor(&js, bin, &prim["attributes"]["POSITION"])?;
            let p: Vec<[f64; 3]> = p.chunks_exact(n).map(|r| [r[0], r[1], r[2]]).collect();
            let c: Vec<[u8; 3]> = if prim["attributes"]["COLOR_0"].is_null() {
                vec![[128; 3]; p.len()]
            } else {
                let (c, n) = accessor(&js, bin, &prim["attributes"]["COLOR_0"])?;
                let mut rows: Vec<[f64; 3]> = c.chunks_exact(n).map(|r| [r[0], r[1], r[2]]).collect();
                if rows.iter().flatten().any(|v| *v > 1.001) {
                    rows.iter_mut().flatten().for_each(|v| *v /= 255.0);
                }
                let srgb = |v: f64| {
                    let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.clamp(0.0, 1.0).powf(1.0 / 2.4) - 0.055 };
                    (s * 255.0).round_ties_even().clamp(0.0, 255.0) as u8
                };
                rows.iter().map(|r| r.map(srgb)).collect()
            };
            let idx: Vec<usize> = if prim["indices"].is_null() {
                (0..p.len() / 3 * 3).collect()
            } else {
                accessor(&js, bin, &prim["indices"])?.0.iter().map(|v| *v as usize).collect()
            };
            if idx.len() % 3 != 0 || idx.iter().any(|i| *i >= p.len()) {
                return Err(format!("{shown} cannot be read: a primitive's indices are broken"));
            }
            faces.extend(idx.chunks_exact(3).map(|f| [f[0] + base, f[1] + base, f[2] + base]));
            pos.extend(p);
            col.extend(c);
        }
    }
    if pos.is_empty() {
        return Err(format!("{shown} has no triangle meshes"));
    }
    Ok(Mesh { pos, col, faces })
}

/// Why a voxelize cannot go on, with whether the queue would try again (Python's OverflowError) or not.
pub struct Refused(pub String, pub bool);

/// `mesh3d.voxelize(..., height, samples_per_voxel=6, seed=0)`: the surface sampled into voxels (glTF y up;
/// depth row 0 = the front, +z), each surface voxel the mean colour of its samples; what cannot be reached
/// from outside is inside; inside voxels take the colour of the voxel above them.
pub fn voxelize(m: &Mesh, height: usize) -> Result<Grid, Refused> {
    let axis = |k: usize, f: fn(f64, f64) -> f64| m.pos.iter().map(|p| p[k]).fold(m.pos[0][k], f);
    let lo = [axis(0, f64::min), axis(1, f64::min), axis(2, f64::min)];
    let hi = [axis(0, f64::max), axis(1, f64::max), axis(2, f64::max)];
    let vs = (hi[1] - lo[1]) / height as f64;
    if vs == 0.0 {
        // numpy divides by zero; Python stops on the width
        return Err(if hi[0] - lo[0] > 0.0 { Refused("cannot convert float infinity to integer".into(), true) }
                   else { Refused("cannot convert float NaN to integer".into(), false) });
    }
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let area: Vec<f64> = m.faces.iter().map(|f| {
        let (a, b, c) = (m.pos[f[0]], m.pos[f[1]], m.pos[f[2]]);
        let (u, v) = (sub(b, a), sub(c, a));
        let x = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        0.5 * (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()
    }).collect();
    let total = np::pairwise(&area);
    if !(total > 0.0) || !total.is_finite() {
        return Err(Refused("probabilities contain NaN".into(), false));
    }
    let want = total / (vs * vs) * 6.0;
    let n = (if want > 50_000.0 { want } else { 50_000.0 }).min(6_000_000.0) as usize;
    let p: Vec<f64> = area.iter().map(|a| a / total).collect();
    let mut rng = Rng::new(0);
    let tri = rng.choice_n(&p, n);
    let mut u: Vec<f64> = (0..n).map(|_| rng.random()).collect();
    let mut v: Vec<f64> = (0..n).map(|_| rng.random()).collect();
    for i in 0..n {
        if u[i] + v[i] > 1.0 {
            (u[i], v[i]) = (1.0 - u[i], 1.0 - v[i]);
        }
    }
    let w_n = ((hi[0] - lo[0]) / vs).ceil() as usize + 1;
    let d_n = ((hi[2] - lo[2]) / vs).ceil() as usize + 1;
    let h_n = height;
    let cells = h_n * d_n * w_n;
    let (mut cnt, mut acc) = (vec![0u32; cells], vec![[0.0f64; 3]; cells]);
    let cell = |v: f64, top: usize| (v as i64).clamp(0, top as i64 - 1) as usize;
    for i in 0..n {
        let f = m.faces[tri[i]];
        let w = 1.0 - u[i] - v[i];
        let mix = |a: [f64; 3], b: [f64; 3], c: [f64; 3], k: usize| a[k] * w + b[k] * u[i] + c[k] * v[i];
        let (a, b, c) = (m.pos[f[0]], m.pos[f[1]], m.pos[f[2]]);
        let pt = [mix(a, b, c, 0), mix(a, b, c, 1), mix(a, b, c, 2)];
        let rgb = |k: usize| m.col[k].map(|x| x as f64);
        let (ca, cb, cc) = (rgb(f[0]), rgb(f[1]), rgb(f[2]));
        let ix = cell((pt[0] - lo[0]) / vs, w_n);
        let iy = cell((pt[1] - lo[1]) / vs, h_n);
        let iz = cell((hi[2] - pt[2]) / vs, d_n);
        let flat = (iy * d_n + iz) * w_n + ix;
        cnt[flat] += 1;
        for k in 0..3 {
            acc[flat][k] += mix(ca, cb, cc, k);
        }
    }
    let surf: Vec<bool> = cnt.iter().map(|c| *c > 0).collect();
    let mut colour: Vec<[f64; 3]> = acc.iter().zip(&cnt).map(|(a, c)| if *c > 0 { a.map(|v| v / *c as f64) } else { [0.0; 3] }).collect();
    // outside: every cell reachable from the padded border without crossing the surface (6 neighbours)
    let (ph, pd, pw) = (h_n + 2, d_n + 2, w_n + 2);
    let pad = |z: usize, y: usize, x: usize| (z * pd + y) * pw + x;
    let solid = |z: usize, y: usize, x: usize| z >= 1 && y >= 1 && x >= 1 && z <= h_n && y <= d_n && x <= w_n && surf[((z - 1) * d_n + y - 1) * w_n + x - 1];
    let mut outside = vec![false; ph * pd * pw];
    let mut todo = Vec::new();
    for z in 0..ph {
        for y in 0..pd {
            for x in 0..pw {
                if z == 0 || y == 0 || x == 0 || z == ph - 1 || y == pd - 1 || x == pw - 1 {
                    outside[pad(z, y, x)] = true;
                    todo.push((z, y, x));
                }
            }
        }
    }
    while let Some((z, y, x)) = todo.pop() {
        let next = [(z.wrapping_sub(1), y, x), (z + 1, y, x), (z, y.wrapping_sub(1), x), (z, y + 1, x), (z, y, x.wrapping_sub(1)), (z, y, x + 1)];
        for (a, b, c) in next {
            if a < ph && b < pd && c < pw && !outside[pad(a, b, c)] && !solid(a, b, c) {
                outside[pad(a, b, c)] = true;
                todo.push((a, b, c));
            }
        }
    }
    let mut g = Grid { h: h_n, d: d_n, w: w_n, occ: vec![false; cells], col: vec![[0; 3]; cells] };
    for z in 0..h_n {
        for y in 0..d_n {
            for x in 0..w_n {
                let i = g.at(z, y, x);
                g.occ[i] = !outside[pad(z + 1, y + 1, x + 1)];
            }
        }
    }
    for z in (0..h_n.saturating_sub(1)).rev() {
        for i in z * d_n * w_n..(z + 1) * d_n * w_n {
            if g.occ[i] && !surf[i] && g.occ[i + d_n * w_n] {
                colour[i] = colour[i + d_n * w_n];
            }
        }
    }
    g.col = colour.iter().map(|c| c.map(|v| v.clamp(0.0, 255.0) as u8)).collect();
    Ok(g)
}

/// `mesh3d.trim_strands(occ, passes=2)`: a voxel with at most one occupied neighbour in its own layer and
/// nothing directly above or below it goes. Gives how many went.
pub fn trim_strands(g: &mut Grid) -> usize {
    let (h, d, w) = (g.h, g.d, g.w);
    let layer = d * w;
    let held: Vec<bool> = (0..g.occ.len()).map(|i| (i + layer < g.occ.len() && g.occ[i + layer]) || (i >= layer && g.occ[i - layer])).collect();
    let before = g.occ.iter().filter(|o| **o).count();
    for _ in 0..2 {
        let o = &g.occ;
        let near = |z: usize, y: usize, x: usize| {
            let at = |yy: usize, xx: usize| (o[(z * d + yy) * w + xx]) as u8;
            (if y > 0 { at(y - 1, x) } else { 0 }) + (if y + 1 < d { at(y + 1, x) } else { 0 })
                + (if x > 0 { at(y, x - 1) } else { 0 }) + (if x + 1 < w { at(y, x + 1) } else { 0 })
        };
        let mut cut = Vec::new();
        for z in 0..h {
            for y in 0..d {
                for x in 0..w {
                    let i = (z * d + y) * w + x;
                    if o[i] && near(z, y, x) <= 1 && !held[i] {
                        cut.push(i);
                    }
                }
            }
        }
        if cut.is_empty() {
            break;
        }
        cut.into_iter().for_each(|i| g.occ[i] = false);
    }
    before - g.occ.iter().filter(|o| **o).count()
}

/// `mesh3d.quantize`: every voxel's colour to the nearest (Oklab) colour of the fixed palette when there is one,
/// else of `k` colours fitted on the occupied voxels (as one row of cells, one frame). Empty voxels are 0.
/// Gives the palette.
pub fn quantize(g: &mut Grid, k: usize, fixed: Option<&[String]>) -> Result<Vec<[u8; 3]>, String> {
    let lab = srgb_to_oklab_rows(&g.col.iter().map(|c| c.map(|v| v as f64)).collect::<Vec<_>>());
    let (pal, pal_lab) = match fixed.filter(|f| !f.is_empty()) {
        Some(list) => {
            let pal: Vec<[u8; 3]> = list.iter().map(|h| hex_to_rgb(h).ok_or_else(|| format!("'{h}' is not a #rrggbb colour"))).collect::<Result<_, _>>()?;
            let pal_lab = srgb_to_oklab_rows(&pal.iter().map(|c| c.map(|v| v as f64)).collect::<Vec<_>>());
            (pal, pal_lab)
        }
        None => {
            let (lab_f, alpha_f) = ([lab.clone()], [g.occ.clone()]);
            let pal_lab = palette::fit(&Cells { lab: &lab_f, alpha: &alpha_f, w: lab.len(), h: 1 }, k, true, 0);
            let pal = oklab_to_srgb_rows(&pal_lab).iter().map(|c| c.map(|v| v.round_ties_even().clamp(0.0, 255.0) as u8)).collect();
            (pal, pal_lab)
        }
    };
    for (i, c) in lab.iter().enumerate() {
        g.col[i] = if g.occ[i] {
            let d: Vec<f64> = pal_lab.iter().map(|p| np::sq3(*c, *p)).collect();
            pal[np::argmin(&d)]
        } else {
            [0; 3]
        };
    }
    Ok(pal)
}
