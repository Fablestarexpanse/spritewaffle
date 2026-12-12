//! Conservative chroma key for flat #00FF00 backgrounds (rule 11). Port of `spritewaffle/pixel/chroma.py`
//! with `clean_holes` on (as every stage calls it); `green_gaps` on request (the pixel stage).
//!
//! 1. Background colour = median of the border if it is near #00FF00 (handles video compression).
//! 2. Key near-background pixels that are connected to the border (loose tolerance).
//! 3. Key enclosed pixels only if they are near-exact background (strict tolerance), e.g. gaps between legs.
//! 4. Clean enclosed gaps the strict tolerance misses, in passes (see `clean_holes`).
//! 5. Despill: clamp G down to max(R, B) in a thin band along the keyed edge, or on every opaque pixel.
//!
//! A pixel is never removed just because it contains green.
//!
//! The Python code leans on OpenCV (connected components, 3x3 morphology). Those are written out here.
//! Components are numbered in reading order of their first pixel. OpenCV numbers 8-connected ones in a
//! slightly different order; that can only matter when the two largest opaque parts of a picture have
//! exactly the same number of pixels.

const LOOSE_TOL: f64 = 70.0;
const STRICT_TOL: f64 = 30.0;
const DESPILL_PX: usize = 2;
const PASSES: usize = 4;

/// A picture-sized grid of yes/no.
#[derive(Clone, PartialEq)]
struct Mask {
    w: usize,
    h: usize,
    on: Vec<bool>,
}

impl Mask {
    fn from(w: usize, h: usize, f: impl Fn(usize) -> bool) -> Mask {
        Mask { w, h, on: (0..w * h).map(f).collect() }
    }

    fn count(&self) -> usize {
        self.on.iter().filter(|&&v| v).count()
    }

    /// 3x3 dilation, `times` over. Outside the grid counts as off.
    fn dilate(&self, times: usize) -> Mask {
        let mut now = self.clone();
        for _ in 0..times {
            now = now.morph(true);
        }
        now
    }

    /// 3x3 erosion, `times` over. Outside the grid counts as on (OpenCV's default border).
    fn erode(&self, times: usize) -> Mask {
        let mut now = self.clone();
        for _ in 0..times {
            now = now.morph(false);
        }
        now
    }

    /// Closing: dilate `times`, then erode `times`.
    fn close(&self, times: usize) -> Mask {
        self.dilate(times).erode(times)
    }

    fn morph(&self, grow: bool) -> Mask {
        let (w, h) = (self.w, self.h);
        // separable: a 3x3 box is a row pass then a column pass
        let mut rows = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (x.saturating_sub(1), (x + 1).min(w - 1));
                let span = &self.on[y * w + a..=y * w + b];
                rows[y * w + x] = if grow { span.iter().any(|&v| v) } else { span.iter().all(|&v| v) };
            }
        }
        let mut out = vec![false; w * h];
        for y in 0..h {
            let (a, b) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for x in 0..w {
                let mut col = (a..=b).map(|yy| rows[yy * w + x]);
                out[y * w + x] = if grow { col.any(|v| v) } else { col.all(|v| v) };
            }
        }
        Mask { w, h, on: out }
    }
}

/// A box of pixels: x0..x1, y0..y1.
struct Rect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Rect {
    fn w(&self) -> usize {
        self.x1 - self.x0
    }
    fn h(&self) -> usize {
        self.y1 - self.y0
    }
    /// Index in the whole picture (of width `w`) of the box's own index `i`.
    fn at(&self, i: usize, w: usize) -> usize {
        (self.y0 + i / self.w()) * w + self.x0 + i % self.w()
    }
}

/// One connected part: how many pixels, and the box around it.
struct Part {
    area: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

/// Label the connected parts of `mask`: 0 where off, 1.. in reading order of each part's first pixel.
/// `eight`: diagonal neighbours connect too.
fn label(mask: &Mask, eight: bool) -> (Vec<u32>, Vec<Part>) {
    let (w, h) = (mask.w, mask.h);
    let mut labels = vec![0u32; w * h];
    let mut parts: Vec<Part> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if !mask.on[start] || labels[start] != 0 {
            continue;
        }
        let id = parts.len() as u32 + 1;
        let mut part = Part { area: 0, x0: w, y0: h, x1: 0, y1: 0 };
        labels[start] = id;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            part.area += 1;
            part.x0 = part.x0.min(x);
            part.x1 = part.x1.max(x + 1);
            part.y0 = part.y0.min(y);
            part.y1 = part.y1.max(y + 1);
            let (ya, yb) = (y.saturating_sub(1), (y + 1).min(h - 1));
            let (xa, xb) = (x.saturating_sub(1), (x + 1).min(w - 1));
            for ny in ya..=yb {
                for nx in xa..=xb {
                    if !eight && nx != x && ny != y {
                        continue;
                    }
                    let n = ny * w + nx;
                    if mask.on[n] && labels[n] == 0 {
                        labels[n] = id;
                        stack.push(n);
                    }
                }
            }
        }
        parts.push(part);
    }
    (labels, parts)
}

/// Every part of `mask` with at least `min_px` pixels: the box around it grown by 3 (kept inside the
/// picture) and the part's own pixels inside that box.
fn regions(mask: &Mask, eight: bool, min_px: usize) -> Vec<(Rect, Mask)> {
    let (labels, parts) = label(mask, eight);
    let (w, h) = (mask.w, mask.h);
    parts.iter().enumerate().filter(|(_, p)| p.area >= min_px).map(|(i, p)| {
        let r = Rect { x0: p.x0.saturating_sub(3), y0: p.y0.saturating_sub(3), x1: (p.x1 + 3).min(w), y1: (p.y1 + 3).min(h) };
        let own = Mask::from(r.w(), r.h(), |k| labels[r.at(k, w)] == i as u32 + 1);
        (r, own)
    }).collect()
}

/// numpy's median: the middle value, or the mean of the two middle ones.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 { values[n / 2] } else { (values[n / 2 - 1] + values[n / 2]) / 2.0 }
}

/// The background colour: the median of the border when that is near #00FF00, else #00FF00 itself.
fn background(rgb: &[u8], w: usize, h: usize) -> [f64; 3] {
    let mut border: Vec<usize> = (0..w).collect(); // top row, bottom row, left column, right column
    border.extend((0..w).map(|x| (h - 1) * w + x));
    border.extend((0..h).map(|y| y * w));
    border.extend((0..h).map(|y| y * w + w - 1));
    let med: Vec<f64> = (0..3).map(|c| median(border.iter().map(|&i| rgb[i * 3 + c] as f64).collect())).collect();
    let key = [0.0, 255.0, 0.0];
    if (0..3).all(|c| (med[c] - key[c]).abs() <= 90.0) { [med[0], med[1], med[2]] } else { key }
}

/// Enclosed background the strict tolerance misses, cleaned in passes until nothing changes.
///
/// Measured 2026-11-26 on H3 image-edit output (an item fitted on a base body): gaps between the arms and
/// body and between the legs came back as green full of dark speckle, or as solid black ringed by a thin
/// green line, and the strict enclosed key left both opaque. Each pass:
/// 1. an enclosed near-green region whose median colour is background (speckled green) is keyed;
/// 2. a near-black region at least 80 % ringed by green or keyed pixels is a filled gap;
///    2b. the same black fill touching the outline is found as the inside of the keyed green loop;
/// 3. tiny opaque islands cut off from everything else are removed;
/// 4. dark specks mostly surrounded by keyed enclosed background are removed.
fn clean_holes(rgb: &[u8], dist: &[f64], mut keyed: Mask, loose: &Mask, outer: &Mask) -> Mask {
    let (w, h) = (keyed.w, keyed.h);
    let px = |i: usize| (rgb[i * 3] as i32, rgb[i * 3 + 1] as i32, rgb[i * 3 + 2] as i32);
    let green = Mask::from(w, h, |i| { let (r, g, b) = px(i); g > r + 60 && g > b + 60 });
    let dark = Mask::from(w, h, |i| { let (r, g, b) = px(i); r.max(g).max(b) < 48 });
    let min_hole = 12.max(h * w / 20000);
    let max_speck = 16.max(h * w / 10000);
    let start = keyed.clone();

    for _ in 0..PASSES {
        let before = keyed.count();
        // 1. speckled green holes
        for (r, m) in regions(&Mask::from(w, h, |i| loose.on[i] && !keyed.on[i]), true, min_hole) {
            let inside: Vec<f64> = (0..m.on.len()).filter(|&k| m.on[k]).map(|k| dist[r.at(k, w)]).collect();
            if median(inside) <= STRICT_TOL + 15.0 {
                // with the dark specks inside it, also those touching its edge (closing, 2 px)
                let near = m.close(2);
                for k in 0..m.on.len() {
                    let i = r.at(k, w);
                    if m.on[k] || (near.on[k] && (dark.on[i] || loose.on[i])) {
                        keyed.on[i] = true;
                    }
                }
            }
        }
        // 2. black fills ringed by green
        for (r, m) in regions(&Mask::from(w, h, |i| dark.on[i] && !keyed.on[i]), false, min_hole) {
            let grown = m.dilate(2);
            let ring: Vec<usize> = (0..m.on.len()).filter(|&k| grown.on[k] && !m.on[k]).map(|k| r.at(k, w)).collect();
            let closed = ring.iter().filter(|&&i| green.on[i] || keyed.on[i]).count();
            if !ring.is_empty() && closed as f64 / ring.len() as f64 >= 0.8 {
                for k in (0..m.on.len()).filter(|&k| m.on[k]) {
                    keyed.on[r.at(k, w)] = true;
                }
            }
        }
        // 2b. black fills that merge into the sprite outline (so 2. sees one big dark region): the thin
        //     keyed green line around them still closes a loop; key a loop's inside when it is almost all
        //     black. Closing (2 px) seals small breaks in the line. Loops this thin are small, so they
        //     are not held to min_hole.
        let ring_all = Mask::from(w, h, |i| keyed.on[i] && !outer.on[i]).close(2);
        for (r, m) in regions(&ring_all, true, 12) {
            let (labels, parts) = label(&Mask::from(m.w, m.h, |k| !m.on[k]), false);
            let (mw, mh) = (m.w, m.h);
            let on_edge = |id: u32| (0..mw).any(|x| labels[x] == id || labels[(mh - 1) * mw + x] == id)
                || (0..mh).any(|y| labels[y * mw] == id || labels[y * mw + mw - 1] == id);
            for (j, part) in parts.iter().enumerate() {
                let id = j as u32 + 1;
                if part.area < 4 || on_edge(id) {
                    continue;
                }
                let inside: Vec<usize> = (0..labels.len()).filter(|&k| labels[k] == id).map(|k| r.at(k, w)).collect();
                if inside.iter().filter(|&&i| dark.on[i]).count() as f64 / inside.len() as f64 >= 0.9 {
                    for i in inside {
                        keyed.on[i] = true;
                    }
                }
            }
        }
        // 3. small islands, plus the green rim pixels left around a keyed gap
        let (labels, parts) = label(&Mask::from(w, h, |i| !keyed.on[i]), true);
        if parts.len() > 1 {
            let mut main = 0;
            for (i, p) in parts.iter().enumerate() {
                if p.area > parts[main].area {
                    main = i;
                }
            }
            for i in 0..w * h {
                let id = labels[i] as usize;
                if id > 0 && id - 1 != main && parts[id - 1].area <= max_speck {
                    keyed.on[i] = true;
                }
            }
        }
        // 4. dark specks mostly surrounded (5 of 8 neighbours) by keyed ENCLOSED background; outline pixels
        //    border a gap on one side only, and the outer background is left out
        let inner = Mask::from(w, h, |i| keyed.on[i] && !outer.on[i]);
        let mut specks = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if !dark.on[i] || keyed.on[i] {
                    continue;
                }
                let mut around = 0;
                for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        if (nx, ny) != (x, y) && inner.on[ny * w + nx] {
                            around += 1;
                        }
                    }
                }
                if around >= 5 {
                    specks.push(i);
                }
            }
        }
        for i in specks {
            keyed.on[i] = true;
        }
        // only gaps keyed here: the outer edge keeps its despilled fringe
        let near_added = Mask::from(w, h, |i| keyed.on[i] && !start.on[i]).dilate(2);
        for i in 0..w * h {
            if green.on[i] && !keyed.on[i] && near_added.on[i] {
                keyed.on[i] = true;
            }
        }
        if keyed.count() == before {
            break;
        }
    }
    keyed
}

/// RGB bytes (`w` x `h`) to RGBA bytes with hard alpha and despilled edges.
/// `despill_all` clamps green on every opaque pixel (video models tint dark outlines green deep inside the
/// sprite); it also greys out deliberately green parts, so the edge band is the default in Python.
pub fn key(rgb: &[u8], w: usize, h: usize, despill_all: bool) -> Vec<u8> {
    key_with(rgb, w, h, despill_all, false)
}

/// `key`, and with `green_gaps` also the wide dark-green mush a video model leaves in gaps (only for
/// sprites with no green of their own: the caller decides from the approved facing).
pub fn key_with(rgb: &[u8], w: usize, h: usize, despill_all: bool, green_gaps: bool) -> Vec<u8> {
    assert_eq!(rgb.len(), w * h * 3, "RGB bytes for a {w} x {h} picture");
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let bg = background(rgb, w, h);
    let dist: Vec<f64> = (0..w * h).map(|i| (0..3).map(|c| (rgb[i * 3 + c] as f64 - bg[c]).abs()).fold(0.0, f64::max)).collect();
    let loose = Mask::from(w, h, |i| dist[i] <= LOOSE_TOL);
    let (labels, parts) = label(&loose, false);
    let mut touches = vec![false; parts.len() + 1];
    for x in 0..w {
        touches[labels[x] as usize] = true;
        touches[labels[(h - 1) * w + x] as usize] = true;
    }
    for y in 0..h {
        touches[labels[y * w] as usize] = true;
        touches[labels[y * w + w - 1] as usize] = true;
    }
    touches[0] = false;
    let outer = Mask::from(w, h, |i| touches[labels[i] as usize]);
    let keyed = Mask::from(w, h, |i| outer.on[i] || dist[i] <= STRICT_TOL);
    let keyed = if green_gaps { gaps(rgb, keyed) } else { keyed };
    let keyed = clean_holes(rgb, &dist, keyed, &loose, &outer);

    let band = if despill_all { Mask::from(w, h, |i| !keyed.on[i]) } else { let grown = keyed.dilate(DESPILL_PX); Mask::from(w, h, |i| grown.on[i] && !keyed.on[i]) };
    let mut out = Vec::with_capacity(w * h * 4);
    for i in 0..w * h {
        if keyed.on[i] {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let (r, g, b) = (rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2]);
        let cap = r.max(b);
        out.extend_from_slice(&[r, if band.on[i] && g > cap { cap } else { g }, b, 255]);
    }
    out
}

fn greenish(p: &[u8]) -> bool {
    p[1] as i32 > (p[0] as i32).max(p[2] as i32) + 25
}

/// OpenCV's `distanceTransform(mask, DIST_L2, 3)`: the 3x3 chamfer (0.955 straight, 1.3693 diagonal) in
/// 16-bit fixed point, two passes, as float32.
fn distance(mask: &Mask) -> Vec<f32> {
    let (w, h) = (mask.w, mask.h);
    let fix = |v: f32| (v as f64 * 65536.0).round_ties_even() as u32;
    let (hv, diag) = (fix(0.955), fix(1.3693));
    let far = i32::MAX as u32;
    let (tw, th) = (w + 2, h + 2);
    let mut t = vec![far; tw * th];
    for y in 0..h {
        for x in 0..w {
            let j = (y + 1) * tw + x + 1;
            t[j] = if !mask.on[y * w + x] { 0 } else {
                [t[j - tw - 1] + diag, t[j - tw] + hv, t[j - tw + 1] + diag, t[j - 1] + hv].into_iter().min().unwrap()
            };
        }
    }
    let scale = 1.0f32 / 65536.0;
    let mut out = vec![0f32; w * h];
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let j = (y + 1) * tw + x + 1;
            let mut t0 = t[j];
            if t0 > hv {
                t0 = [t0, t[j + tw + 1] + diag, t[j + tw] + hv, t[j + tw - 1] + diag, t[j + 1] + hv].into_iter().min().unwrap();
                t[j] = t0;
            }
            out[y * w + x] = t0 as f32 * scale;
        }
    }
    out
}

/// Wide green-hue mush (dark green mixed with black) where a video model blurred a gap: key every
/// 8-connected part of it that is wider than an outline (distance transform), with the black between.
fn gaps(rgb: &[u8], keyed: Mask) -> Mask {
    let (w, h) = (keyed.w, keyed.h);
    let hue = Mask::from(w, h, |i| greenish(&rgb[i * 3..i * 3 + 3]) && !keyed.on[i]);
    if hue.count() == 0 {
        return keyed;
    }
    let dark = |i: usize| rgb[i * 3..i * 3 + 3].iter().max().copied().unwrap_or(0) < 48;
    let wide = f64::max(2.5, 2.5 * w.min(h) as f64 / 800.0);
    let closed = hue.close(2);
    let mush = Mask::from(w, h, |i| closed.on[i] && (hue.on[i] || dark(i)));
    let dt = distance(&mush);
    let (labels, parts) = label(&mush, true);
    let mut big = vec![false; parts.len() + 1];
    for i in 0..w * h {
        if dt[i] as f64 >= wide {
            big[labels[i] as usize] = true;
        }
    }
    big[0] = false;
    Mask::from(w, h, |i| keyed.on[i] || big[labels[i] as usize])
}

/// Does a keyed sprite have green parts of its own (more than 0.2% of its opaque pixels)?
pub fn has_green(rgba: &[u8]) -> bool {
    let opaque = rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
    let green = rgba.chunks_exact(4).filter(|p| p[3] > 0 && greenish(p)).count();
    opaque > 0 && green as f64 > 0.002 * opaque as f64
}

/// Drop opaque 8-connected parts smaller than `min_px` pixels (RGBA bytes, `w` x `h`).
pub fn remove_specks(rgba: &[u8], w: usize, h: usize, min_px: usize) -> Vec<u8> {
    let opaque = Mask::from(w, h, |i| rgba[i * 4 + 3] > 0);
    let (labels, parts) = label(&opaque, true);
    let mut out = rgba.to_vec();
    for i in 0..w * h {
        if labels[i] > 0 && parts[labels[i] as usize - 1].area < min_px {
            out[i * 4..i * 4 + 4].fill(0);
        }
    }
    out
}

/// Rule 3: the background becomes exact #00FF00 (port of `generate.flatten_background`). Edit models
/// amplify an off-green background when a generated still is fed back as a reference, so every still is
/// keyed, despilled everywhere and put back on pure green. RGB bytes in, RGB bytes out.
pub fn flatten_background(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    key(rgb, w, h, true).chunks_exact(4).flat_map(|p| if p[3] > 0 { [p[0], p[1], p[2]] } else { [0, 255, 0] }).collect()
}
