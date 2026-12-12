//! Index-image cleanup: orphan noise removal and outline passes (port of `spritewaffle/pixel/cleanup.py`).
//! Index images are flat, `w` x `h`; -1 is transparent.

use crate::color::srgb_to_oklab_rows;
use crate::np;

/// The 4 neighbours above, below, left, right (-1 outside the picture).
fn neighbours(idx: &[i32], w: usize, h: usize, i: usize) -> [i32; 4] {
    let (x, y) = (i % w, i / w);
    [
        if y > 0 { idx[i - w] } else { -1 },
        if y + 1 < h { idx[i + w] } else { -1 },
        if x > 0 { idx[i - 1] } else { -1 },
        if x + 1 < w { idx[i + 1] } else { -1 },
    ]
}

/// A pixel whose 4 neighbours all share one other index is noise if that colour is close (Oklab below
/// `max_delta`); then it takes the neighbours' index. Distinct details (eyes) survive.
pub fn remove_orphans(idx: &[i32], w: usize, h: usize, pal_lab: &[[f64; 3]], max_delta: f64) -> Vec<i32> {
    let mut out = idx.to_vec();
    for i in 0..w * h {
        let nb = neighbours(idx, w, h, i);
        let same = nb.iter().all(|v| *v == nb[0]) && nb[0] >= 0 && idx[i] >= 0 && nb[0] != idx[i];
        if same && np::dist3(pal_lab[idx[i] as usize], pal_lab[nb[0] as usize]) < max_delta {
            out[i] = nb[0];
        }
    }
    out
}

/// dark_1px: transparent pixels touching the sprite get the darkest palette colour.
/// selout: the sprite's own edge pixels get a darker palette colour of similar hue.
pub fn outline(idx: &[i32], w: usize, h: usize, pal_rgb: &[[u8; 3]], mode: &str) -> Result<Vec<i32>, String> {
    if mode == "none" {
        return Ok(idx.to_vec());
    }
    let lab = srgb_to_oklab_rows(&pal_rgb.iter().map(|c| c.map(|v| v as f64)).collect::<Vec<_>>());
    let mut out = idx.to_vec();
    match mode {
        "dark_1px" => {
            let darkest = np::argmin(&lab.iter().map(|c| c[0]).collect::<Vec<_>>()) as i32;
            for i in 0..w * h {
                if idx[i] < 0 && neighbours(idx, w, h, i).iter().any(|v| *v >= 0) {
                    out[i] = darkest;
                }
            }
        }
        "selout" => {
            let darker: Vec<i32> = lab.iter().map(|c| {
                let t = [c[0] - 0.15, c[1], c[2]];
                np::argmin(&lab.iter().map(|p| np::dist3(*p, t)).collect::<Vec<_>>()) as i32
            }).collect();
            for i in 0..w * h {
                if idx[i] >= 0 && neighbours(idx, w, h, i).iter().any(|v| *v < 0) {
                    out[i] = darker[idx[i] as usize];
                }
            }
        }
        _ => return Err(format!("unknown outline mode {mode}")),
    }
    Ok(out)
}
