//! Palette assignment with temporal hysteresis (anti-flicker). Port of `spritewaffle/pixel/quantize.py`.

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn pass(lab: &[Vec<[f64; 3]>], alpha: &[Vec<bool>], pal: &[[f64; 3]], threshold: f64,
        mut prev: Option<Vec<i32>>) -> Vec<Vec<i32>> {
    let mut out = Vec::with_capacity(lab.len());
    for (frame, opaque) in lab.iter().zip(alpha) {
        let mut indices = vec![-1; frame.len()];
        for (i, &colour) in frame.iter().enumerate() {
            // the first of equal minima, as numpy's argmin
            let (mut best, mut d_best) = (0usize, f64::INFINITY);
            for (k, &p) in pal.iter().enumerate() {
                let d = distance(colour, p);
                if d < d_best {
                    (best, d_best) = (k, d);
                }
            }
            if threshold > 0.0 {
                if let Some(before) = prev.as_ref().map(|p| p[i]).filter(|&b| b >= 0) {
                    if distance(colour, pal[before as usize]) - d_best < threshold {
                        best = before as usize;
                    }
                }
            }
            if opaque[i] {
                indices[i] = best as i32;
            }
        }
        prev = Some(indices.clone());
        out.push(indices);
    }
    out
}

/// Map Oklab frames (each a flat list of cells) to palette indices; -1 where transparent.
///
/// A cell keeps its previous frame's index unless another colour is closer by more than
/// `threshold` (Oklab distance). With `looped`, a warm-up pass seeds frame 0 from the last frame
/// so the loop seam does not pop.
pub fn assign(lab: &[Vec<[f64; 3]>], alpha: &[Vec<bool>], pal: &[[f64; 3]], threshold: f64,
              looped: bool) -> Vec<Vec<i32>> {
    assert!(!pal.is_empty(), "the palette is empty");
    assert!(lab.len() == alpha.len() && lab.iter().zip(alpha).all(|(f, a)| f.len() == a.len()),
            "frames and alpha masks differ in size");
    if looped && lab.len() > 1 {
        let warm = pass(lab, alpha, pal, threshold, None);
        return pass(lab, alpha, pal, threshold, warm.last().cloned());
    }
    pass(lab, alpha, pal, threshold, None)
}
