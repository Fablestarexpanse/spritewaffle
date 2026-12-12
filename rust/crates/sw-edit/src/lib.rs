//! The pixel editor's core. A [`Doc`] is one RGBA picture with a history. Every change is an [`Op`]:
//! plain data that says what to draw, so a person's pointer and an agent's call go through the same
//! code and land in the same undo list. Nothing here touches the screen or the disk except
//! [`Doc::from_png`] and [`Doc::to_png`].

use serde::{Deserialize, Serialize};

pub mod anchor;

pub type Rgba = [u8; 4];
pub type Point = [i32; 2];

/// The largest side a picture may have. Sprites and sheets fit; a stray huge file is refused.
pub const MAX_SIDE: u32 = 4096;
/// The largest brush, in pixels across.
pub const MAX_BRUSH: u32 = 64;

/// Drawing mirrored across the picture's middle: left-right (`X`), top-bottom (`Y`), or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mirror {
    #[default]
    None,
    X,
    Y,
    Both,
}

/// One drawing operation. A colour with alpha 0 erases.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "lowercase")]
pub enum Op {
    /// A freehand stroke through `points`, joined with straight runs. `pixel_perfect` drops the
    /// corner pixel of an L-shaped step (1 px brush only), so diagonals stay one pixel thick.
    Stroke {
        points: Vec<Point>,
        colour: Rgba,
        #[serde(default = "one")]
        size: u32,
        #[serde(default)]
        pixel_perfect: bool,
        #[serde(default)]
        mirror: Mirror,
    },
    Line {
        from: Point,
        to: Point,
        colour: Rgba,
        #[serde(default = "one")]
        size: u32,
        #[serde(default)]
        mirror: Mirror,
    },
    /// The rectangle with `from` and `to` as opposite corners, outline or filled.
    Rect {
        from: Point,
        to: Point,
        colour: Rgba,
        #[serde(default)]
        filled: bool,
        #[serde(default)]
        mirror: Mirror,
    },
    /// The ellipse that fits the box with `from` and `to` as opposite corners.
    Ellipse {
        from: Point,
        to: Point,
        colour: Rgba,
        #[serde(default)]
        filled: bool,
        #[serde(default)]
        mirror: Mirror,
    },
    /// Fill the area of one colour that touches `at`; with `everywhere`, every pixel of that colour.
    Fill {
        at: Point,
        colour: Rgba,
        #[serde(default)]
        everywhere: bool,
    },
    /// Change every pixel of colour `from` to `to`.
    Replace { from: Rgba, to: Rgba },
    /// Set each listed pixel to its colour; a pixel listed twice keeps its first colour.
    Pixels { cells: Vec<(Point, Rgba)> },
    /// Every pixel whose colour lies within `near` of `from` (straight-line distance in RGB) takes `to`
    /// moved by its own difference from `from`, so shading stays. With `at`, only those joined by their
    /// sides to the pixel at `at`. See-through pixels are left alone.
    Recolour {
        from: Rgba,
        to: Rgba,
        near: u32,
        #[serde(default)]
        at: Option<Point>,
    },
}

fn one() -> u32 {
    1
}

impl Op {
    /// A few words for the history list.
    pub fn label(&self, changed: usize) -> String {
        let px = format!("{changed} px");
        let ink = |c: &Rgba| if c[3] == 0 { "erase".to_string() } else { hex(c) };
        let fill = |filled: &bool| if *filled { "filled " } else { "" };
        match self {
            Op::Stroke { colour, .. } if colour[3] == 0 => format!("eraser, {px}"),
            Op::Stroke { colour, .. } => format!("pencil {}, {px}", hex(colour)),
            Op::Line { colour, .. } => format!("line {}, {px}", ink(colour)),
            Op::Rect { colour, filled, .. } => format!("{}rectangle {}, {px}", fill(filled), ink(colour)),
            Op::Ellipse { colour, filled, .. } => format!("{}ellipse {}, {px}", fill(filled), ink(colour)),
            Op::Fill { colour, everywhere, .. } => format!("fill {}{}, {px}", ink(colour), if *everywhere { " everywhere" } else { "" }),
            Op::Replace { from, to } => format!("replace {} with {}, {px}", ink(from), ink(to)),
            Op::Pixels { .. } => format!("pixels, {px}"),
            Op::Recolour { from, to, near, at } => format!("recolour {} to {}, near {near}{}, {px}", hex(from), ink(to), if at.is_some() { ", one part" } else { "" }),
        }
    }
}

/// `#rrggbb`, or `#rrggbbaa` when not fully opaque.
pub fn hex(c: &Rgba) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
    }
}

/// One entry of the history: who did it, what, and the pixels it changed (index, before, after).
#[derive(Clone, Debug)]
struct Change {
    who: String,
    label: String,
    pixels: Vec<(u32, Rgba, Rgba)>,
}

/// A line of the history list. `undone` entries are the ones Redo would bring back.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub who: String,
    pub label: String,
    pub undone: bool,
}

/// One RGBA picture and what was done to it.
#[derive(Clone, Debug)]
pub struct Doc {
    width: u32,
    height: u32,
    pixels: Vec<Rgba>,
    done: Vec<Change>,
    undone: Vec<Change>,
    /// How many entries of `done` were there at the last save; `None` once that point is unreachable.
    saved_at: Option<usize>,
}

fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!("a picture must be 1 to {MAX_SIDE} px on each side, not {width} x {height}"));
    }
    Ok(())
}

impl Doc {
    /// An empty, fully transparent picture.
    pub fn new(width: u32, height: u32) -> Result<Doc, String> {
        check_size(width, height)?;
        Ok(Doc { width, height, pixels: vec![[0; 4]; (width * height) as usize], done: vec![], undone: vec![], saved_at: Some(0) })
    }

    /// Read a PNG of any kind (indexed, grey, RGB, 16-bit) as RGBA.
    pub fn from_png(bytes: &[u8]) -> Result<Doc, String> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|e| format!("not a PNG picture: {e}"))?;
        let (width, height) = (reader.info().width, reader.info().height);
        check_size(width, height)?;
        let size = reader.output_buffer_size().ok_or("the picture is too large")?;
        let mut data = vec![0; size];
        let frame = reader.next_frame(&mut data).map_err(|e| format!("the PNG cannot be read: {e}"))?;
        let data = &data[..frame.buffer_size()];
        let pixels: Vec<Rgba> = match frame.color_type {
            png::ColorType::Rgba => data.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect(),
            png::ColorType::Rgb => data.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => data.chunks_exact(2).map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            png::ColorType::Grayscale => data.iter().map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return Err("the PNG cannot be read: its palette did not expand".into()),
        };
        if pixels.len() != (width * height) as usize {
            return Err("the PNG cannot be read: it is shorter than its size says".into());
        }
        Ok(Doc { width, height, pixels, done: vec![], undone: vec![], saved_at: Some(0) })
    }

    /// The picture as an RGBA PNG.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&self.rgba()).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// The picture as an RGBA PNG at `up` / `down` of its size (nearest pixel, so edges stay hard), with
    /// `under` where a pixel is see-through (alpha is blended over it). For showing it to a model that sees.
    pub fn view_png(&self, up: u32, down: u32, under: Rgba) -> Result<Vec<u8>, String> {
        let (up, down) = (up.clamp(1, 64), down.clamp(1, 64));
        let (w, h) = ((self.width * up).div_ceil(down), (self.height * up).div_ceil(down));
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let p = self.pixels[((y * down / up) * self.width + x * down / up) as usize];
                let mix = |c: usize| ((p[c] as u32 * p[3] as u32 + under[c] as u32 * (255 - p[3] as u32)) / 255) as u8;
                data.extend_from_slice(&[mix(0), mix(1), mix(2), 255]);
            }
        }
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&data).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[Rgba] {
        &self.pixels
    }

    /// The pixels as bytes, row by row, four per pixel.
    pub fn rgba(&self) -> Vec<u8> {
        self.pixels.iter().flatten().copied().collect()
    }

    pub fn get(&self, x: i32, y: i32) -> Option<Rgba> {
        self.index(x, y).map(|i| self.pixels[i])
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height).then(|| (y as u32 * self.width + x as u32) as usize)
    }

    /// The colours in the picture, most used first, at most `limit`. Fully transparent is left out.
    pub fn colours(&self, limit: usize) -> Vec<Rgba> {
        let mut counts: std::collections::HashMap<Rgba, usize> = std::collections::HashMap::new();
        for p in self.pixels.iter().filter(|p| p[3] != 0) {
            *counts.entry(*p).or_default() += 1;
        }
        let mut all: Vec<(Rgba, usize)> = counts.into_iter().collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        all.into_iter().take(limit).map(|(c, _)| c).collect()
    }

    /// What `op` would write: (pixel index, new colour) for every pixel it touches, each once.
    fn plan(&self, op: &Op) -> Result<Vec<(usize, Rgba)>, String> {
        let mut cells: Vec<Point> = Vec::new();
        let (colour, mirror) = match op {
            Op::Stroke { points, colour, size, pixel_perfect, mirror } => {
                check_brush(*size)?;
                let mut path = polyline(points);
                if *pixel_perfect && *size == 1 {
                    path = drop_corners(path);
                }
                path.iter().for_each(|p| stamp(&mut cells, *p, *size));
                (*colour, *mirror)
            }
            Op::Line { from, to, colour, size, mirror } => {
                check_brush(*size)?;
                line(*from, *to).iter().for_each(|p| stamp(&mut cells, *p, *size));
                (*colour, *mirror)
            }
            Op::Rect { from, to, colour, filled, mirror } => {
                // the true corners: a box that hangs off the picture gets no outline along the border
                let (ax, ay, bx, by) = (from[0].min(to[0]), from[1].min(to[1]), from[0].max(to[0]), from[1].max(to[1]));
                for y in ay.max(0)..=by.min(self.height as i32 - 1) {
                    for x in ax.max(0)..=bx.min(self.width as i32 - 1) {
                        if *filled || x == ax || x == bx || y == ay || y == by {
                            cells.push([x, y]);
                        }
                    }
                }
                (*colour, *mirror)
            }
            Op::Ellipse { from, to, colour, filled, mirror } => {
                ellipse(&mut cells, *from, *to, *filled, self.width as i32, self.height as i32);
                (*colour, *mirror)
            }
            Op::Fill { at, colour, everywhere } => {
                let Some(start) = self.index(at[0], at[1]) else { return Ok(vec![]) };
                let target = self.pixels[start];
                if target == *colour {
                    return Ok(vec![]);
                }
                if *everywhere {
                    return Ok(self.pixels.iter().enumerate().filter(|(_, p)| **p == target).map(|(i, _)| (i, *colour)).collect());
                }
                return Ok(self.flood(start, |p| *p == target).into_iter().map(|i| (i, *colour)).collect());
            }
            Op::Replace { from, to } => {
                return Ok(self.pixels.iter().enumerate().filter(|(_, p)| *p == from && from != to).map(|(i, _)| (i, *to)).collect());
            }
            Op::Recolour { from, to, near, at } => {
                let close = |p: &Rgba| {
                    let d: u32 = (0..3).map(|c| (p[c] as i32 - from[c] as i32).unsigned_abs().pow(2)).sum();
                    p[3] != 0 && d <= near.saturating_mul(*near)
                };
                let picked: Vec<usize> = match at {
                    None => (0..self.pixels.len()).filter(|i| close(&self.pixels[*i])).collect(),
                    Some(at) => match self.index(at[0], at[1]) {
                        Some(start) if close(&self.pixels[start]) => self.flood(start, close),
                        _ => vec![],
                    },
                };
                return Ok(picked.into_iter().map(|i| {
                    let p = self.pixels[i];
                    let moved = |c: usize| (to[c] as i32 + p[c] as i32 - from[c] as i32).clamp(0, 255) as u8;
                    (i, if to[3] == 0 { [0, 0, 0, 0] } else { [moved(0), moved(1), moved(2), p[3]] })
                }).collect());
            }
            Op::Pixels { cells } => {
                let mut seen = vec![false; self.pixels.len()];
                return Ok(cells.iter()
                    .filter_map(|(at, colour)| self.index(at[0], at[1]).map(|i| (i, *colour)))
                    .filter(|(i, _)| !std::mem::replace(&mut seen[*i], true))
                    .collect());
            }
        };
        let (w, h) = (self.width as i32, self.height as i32);
        let mut seen = vec![false; self.pixels.len()];
        let mut out = Vec::new();
        for [x, y] in cells {
            let twins = match mirror {
                Mirror::None => vec![[x, y]],
                Mirror::X => vec![[x, y], [w - 1 - x, y]],
                Mirror::Y => vec![[x, y], [x, h - 1 - y]],
                Mirror::Both => vec![[x, y], [w - 1 - x, y], [x, h - 1 - y], [w - 1 - x, h - 1 - y]],
            };
            for [tx, ty] in twins {
                if let Some(i) = self.index(tx, ty) {
                    if !seen[i] {
                        seen[i] = true;
                        out.push((i, colour));
                    }
                }
            }
        }
        Ok(out)
    }

    /// The pixels that are `alike` joined to `start` by their sides (not corners).
    fn flood(&self, start: usize, alike: impl Fn(&Rgba) -> bool) -> Vec<usize> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut seen = vec![false; self.pixels.len()];
        let (mut stack, mut out) = (vec![start], Vec::new());
        seen[start] = true;
        while let Some(i) = stack.pop() {
            out.push(i);
            let (x, y) = (i % w, i / w);
            let mut visit = |j: usize| {
                if !seen[j] && alike(&self.pixels[j]) {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - w);
            }
            if y + 1 < h {
                visit(i + w);
            }
        }
        out
    }

    /// The picture as it would look after `op`, without changing anything. For showing a stroke while it is drawn.
    pub fn preview(&self, op: &Op) -> Result<Vec<u8>, String> {
        let mut pixels = self.pixels.clone();
        for (i, colour) in self.plan(op)? {
            pixels[i] = colour;
        }
        Ok(pixels.iter().flatten().copied().collect())
    }

    /// Do `op` and remember it under `who`. Returns how many pixels changed; an operation that
    /// changes nothing leaves no history entry.
    pub fn apply(&mut self, op: &Op, who: &str) -> Result<usize, String> {
        let pixels: Vec<(u32, Rgba, Rgba)> = self.plan(op)?.into_iter()
            .filter(|(i, colour)| self.pixels[*i] != *colour)
            .map(|(i, colour)| (i as u32, self.pixels[i], colour))
            .collect();
        if pixels.is_empty() {
            return Ok(0);
        }
        for (i, _, after) in &pixels {
            self.pixels[*i as usize] = *after;
        }
        let changed = pixels.len();
        if self.saved_at.is_some_and(|at| at > self.done.len()) {
            self.saved_at = None; // the saved state was in the redo list, which is now gone
        }
        self.undone.clear();
        self.done.push(Change { who: who.to_string(), label: op.label(changed), pixels });
        Ok(changed)
    }

    /// Take back the last change. Returns its label, or `None` when there is nothing to undo.
    pub fn undo(&mut self) -> Option<String> {
        let change = self.done.pop()?;
        for (i, before, _) in &change.pixels {
            self.pixels[*i as usize] = *before;
        }
        let label = change.label.clone();
        self.undone.push(change);
        Some(label)
    }

    /// Bring back the change last undone.
    pub fn redo(&mut self) -> Option<String> {
        let change = self.undone.pop()?;
        for (i, _, after) in &change.pixels {
            self.pixels[*i as usize] = *after;
        }
        let label = change.label.clone();
        self.done.push(change);
        Some(label)
    }

    /// The history, oldest first, then the undone entries in the order Redo would bring them back.
    pub fn history(&self) -> Vec<Entry> {
        let entry = |c: &Change, undone| Entry { who: c.who.clone(), label: c.label.clone(), undone };
        self.done.iter().map(|c| entry(c, false)).chain(self.undone.iter().rev().map(|c| entry(c, true))).collect()
    }

    /// Has the picture changed since it was opened or last marked saved?
    pub fn dirty(&self) -> bool {
        self.saved_at != Some(self.done.len())
    }

    pub fn mark_saved(&mut self) {
        self.saved_at = Some(self.done.len());
    }
}

fn check_brush(size: u32) -> Result<(), String> {
    if size == 0 || size > MAX_BRUSH {
        Err(format!("a brush is 1 to {MAX_BRUSH} px across, not {size}"))
    } else {
        Ok(())
    }
}

/// The pixels of a straight run from `a` to `b`, both ends included (Bresenham).
pub fn line(a: Point, b: Point) -> Vec<Point> {
    let (dx, dy) = ((b[0] - a[0]).abs(), -(b[1] - a[1]).abs());
    let (sx, sy) = (if a[0] < b[0] { 1 } else { -1 }, if a[1] < b[1] { 1 } else { -1 });
    let (mut x, mut y, mut err) = (a[0], a[1], dx + dy);
    let mut out = Vec::with_capacity((dx.max(-dy) + 1) as usize);
    loop {
        out.push([x, y]);
        if x == b[0] && y == b[1] {
            return out;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// Pointer samples joined into one path with no repeated neighbour.
fn polyline(points: &[Point]) -> Vec<Point> {
    let mut path: Vec<Point> = Vec::new();
    for pair in points.windows(2) {
        for p in line(pair[0], pair[1]) {
            if path.last() != Some(&p) {
                path.push(p);
            }
        }
    }
    if path.is_empty() {
        path.extend(points.first());
    }
    path
}

/// Drop the middle pixel of every L-shaped step, so a diagonal stays one pixel thick.
fn drop_corners(path: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let corner = !out.is_empty() && i + 1 < path.len() && {
            let (prev, here, next) = (*out.last().unwrap(), path[i], path[i + 1]);
            (prev[0] == here[0] || prev[1] == here[1]) && (next[0] == here[0] || next[1] == here[1]) && prev[0] != next[0] && prev[1] != next[1]
        };
        if corner {
            out.push(path[i + 1]); // skip the corner; the pixel after it is kept as it is
            i += 2;
        } else {
            out.push(path[i]);
            i += 1;
        }
    }
    out
}

/// A square brush of `size` centred on `at` (for an even size, the centre is the upper-left of the middle four).
fn stamp(cells: &mut Vec<Point>, at: Point, size: u32) {
    let (size, half) = (size as i32, (size as i32 - 1) / 2);
    for dy in 0..size {
        for dx in 0..size {
            cells.push([at[0] - half + dx, at[1] - half + dy]);
        }
    }
}

/// The pixels of the ellipse fitting the box `a`..`b`: those whose centre is inside it; for an outline,
/// those with a side neighbour outside. Only the part on the picture is produced.
fn ellipse(cells: &mut Vec<Point>, a: Point, b: Point, filled: bool, width: i32, height: i32) {
    let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
    let (rx, ry) = ((x1 - x0 + 1) as f64 / 2.0, (y1 - y0 + 1) as f64 / 2.0);
    let (cx, cy) = (x0 as f64 + rx, y0 as f64 + ry);
    let inside = |x: i32, y: i32| {
        if x < x0 || x > x1 || y < y0 || y > y1 {
            return false;
        }
        let (nx, ny) = ((x as f64 + 0.5 - cx) / rx, (y as f64 + 0.5 - cy) / ry);
        nx * nx + ny * ny <= 1.0
    };
    for y in y0.max(0)..=y1.min(height - 1) {
        for x in x0.max(0)..=x1.min(width - 1) {
            if inside(x, y) && (filled || !inside(x - 1, y) || !inside(x + 1, y) || !inside(x, y - 1) || !inside(x, y + 1)) {
                cells.push([x, y]);
            }
        }
    }
}
