//! A drawing as a sprite job's anchor (port of `_anchor_picture` in core/redraw.py): the drawn figure,
//! enlarged by a whole step, on the green anchor canvas with its feet on the usual foot line.

use crate::Doc;

/// A sprite job's anchor canvas is this many pixels a side (rule 3: exact #00FF00 behind the figure).
pub const ANCHOR: u32 = 2048;
const MAX_HEIGHT: u32 = ANCHOR * 45 / 100;
const MAX_WIDTH: u32 = ANCHOR * 9 / 10;

/// Pillow's rounding when it pastes through a mask.
fn blend(top: u8, under: u8, alpha: u8) -> u8 {
    let t = top as u32 * alpha as u32 + under as u32 * (255 - alpha as u32) + 128;
    (((t >> 8) + t) >> 8) as u8
}

/// The anchor picture for `doc` as RGB bytes (`ANCHOR` x `ANCHOR`), and how many times the figure was
/// enlarged. Refuses an empty drawing and a figure too large for the canvas.
pub fn anchor_rgb(doc: &Doc) -> Result<(Vec<u8>, u32), String> {
    let (w, h) = (doc.width() as usize, doc.height() as usize);
    let px = doc.pixels();
    let drawn = |x: usize, y: usize| px[y * w + x][3] != 0;
    let rows: Vec<usize> = (0..h).filter(|&y| (0..w).any(|x| drawn(x, y))).collect();
    let cols: Vec<usize> = (0..w).filter(|&x| (0..h).any(|y| drawn(x, y))).collect();
    let (Some(&top), Some(&bottom), Some(&left), Some(&right)) = (rows.first(), rows.last(), cols.first(), cols.last()) else {
        return Err("the drawing is empty; there is nothing to make an anchor from".into());
    };
    let (fw, fh) = ((right - left + 1) as u32, (bottom - top + 1) as u32);
    if fh > MAX_HEIGHT || fw > MAX_WIDTH {
        return Err(format!("the drawn figure is {fw} x {fh}; an anchor takes at most {MAX_WIDTH} x {MAX_HEIGHT}"));
    }
    let zoom = (MAX_HEIGHT / fh).min(MAX_WIDTH / fw).max(1);
    let side = ANCHOR as usize;
    let mut out = [0u8, 255, 0].repeat(side * side);
    let x0 = (ANCHOR - fw * zoom) as usize / 2;
    let foot = (ANCHOR * 725 / 1000) as usize; // int(ANCHOR * (0.5 + 0.45 / 2))
    let y0 = foot - (fh * zoom) as usize;
    let zoom = zoom as usize;
    for y in 0..fh as usize * zoom {
        for x in 0..fw as usize * zoom {
            let c = px[(top + y / zoom) * w + left + x / zoom];
            let at = ((y0 + y) * side + x0 + x) * 3;
            for k in 0..3 {
                out[at + k] = blend(c[k], out[at + k], c[3]);
            }
        }
    }
    Ok((out, zoom as u32))
}

/// `anchor_rgb` as a PNG file's bytes.
pub fn anchor_png(doc: &Doc) -> Result<(Vec<u8>, u32), String> {
    let (rgb, zoom) = anchor_rgb(doc)?;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, ANCHOR, ANCHOR);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok((out, zoom))
}
