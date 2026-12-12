//! Shared palette: saliency-weighted k-means in Oklab over every opaque cell of a whole batch (port of
//! `spritewaffle/pixel/palette.py`). The k-means draws its starting colours from numpy's generator
//! (`nprand`), and every sum is added in numpy's order: the palette must be Python's to the bit.

use std::cmp::Ordering;

use crate::np;
use crate::nprand::Rng;

/// Frames of Oklab cells: `lab[f][i]`, `alpha[f][i]`, each frame `w` x `h`.
pub struct Cells<'a> {
    pub lab: &'a [Vec<[f64; 3]>],
    pub alpha: &'a [Vec<bool>],
    pub w: usize,
    pub h: usize,
}

impl Cells<'_> {
    /// `lab[alpha]`, in numpy's order (frame, row, column).
    fn opaque(&self) -> Vec<[f64; 3]> {
        self.lab.iter().zip(self.alpha).flat_map(|(l, a)| l.iter().zip(a).filter(|(_, o)| **o).map(|(c, _)| *c)).collect()
    }
}

/// Per-cell weight = rarity x (1 + local contrast / 0.1), for the opaque cells in `lab[alpha]` order.
/// Rare colours and cells unlike their 4 neighbours (eyes, gems) pull harder, so k-means keeps them.
/// The neighbours wrap around the frame edge, as `np.roll` does.
pub fn saliency_weights(cells: &Cells) -> Vec<f64> {
    let (contrast_scale, rarity_cap, bin_size) = (0.1, 10.0, 0.05);
    let (w, h) = (cells.w, cells.h);
    let mut contrast: Vec<f64> = Vec::new();
    for (lab, alpha) in cells.lab.iter().zip(cells.alpha) {
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if !alpha[i] {
                    continue;
                }
                let mut c = 0.0f64;
                // np.roll shifts along rows (axis 1) by +1, -1, then columns (axis 2) by +1, -1
                for n in [((y + h - 1) % h) * w + x, ((y + 1) % h) * w + x, y * w + (x + w - 1) % w, y * w + (x + 1) % w] {
                    let d = np::dist3(lab[i], lab[n]) * alpha[n] as u8 as f64;
                    c = c.max(d);
                }
                contrast.push(c);
            }
        }
    }
    let x = cells.opaque();
    let bins: Vec<[i64; 3]> = x.iter().map(|c| c.map(|v| (v / bin_size).floor() as i64)).collect();
    let mut sorted = bins.clone();
    sorted.sort();
    let count = |b: &[i64; 3]| {
        let lo = sorted.partition_point(|s| s < b);
        let hi = sorted.partition_point(|s| s <= b);
        (hi - lo) as f64
    };
    let counts: Vec<f64> = bins.iter().map(count).collect();
    let most = counts.iter().cloned().fold(0.0, f64::max);
    counts.iter().zip(&contrast).map(|(n, c)| (most / n).sqrt().min(rarity_cap) * (1.0 + c / contrast_scale)).collect()
}

fn same_row(a: &[f64; 3], b: &[f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x == y) // -0.0 == 0.0, as numpy's unique compares
}

fn row_order(a: &[f64; 3], b: &[f64; 3]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        match x.partial_cmp(y).expect("no NaN in colours") {
            Ordering::Equal => continue,
            o => return o,
        }
    }
    Ordering::Equal
}

/// `np.unique(rows, axis=0, return_inverse=True)`: how many distinct rows, and each row's group in
/// sorted order.
fn unique_rows(rows: &[[f64; 3]]) -> (usize, Vec<usize>) {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| row_order(&rows[a], &rows[b])); // stable, as numpy's mergesort
    let mut inverse = vec![0; rows.len()];
    let mut group = 0;
    for (k, &i) in order.iter().enumerate() {
        if k > 0 && !same_row(&rows[order[k - 1]], &rows[i]) {
            group += 1;
        }
        inverse[i] = group;
    }
    (if rows.is_empty() { 0 } else { group + 1 }, inverse)
}

/// `np.average(x[members], axis=0, weights=w[members])`: each column added in order, the weights pairwise.
fn average(x: &[[f64; 3]], w: &[f64], members: &[usize]) -> [f64; 3] {
    let scl = np::sum(&members.iter().map(|&i| w[i]).collect::<Vec<_>>());
    std::array::from_fn(|c| np::sequential(members.iter().map(|&i| x[i][c] * w[i])) / scl)
}

fn nearest(x: &[[f64; 3]], c: &[[f64; 3]]) -> Vec<usize> {
    x.iter().map(|p| np::argmin(&c.iter().map(|q| np::sq3(*p, *q)).collect::<Vec<_>>())).collect()
}

/// `np.allclose(a, b, atol=1e-6)`.
fn allclose(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    a.iter().zip(b).all(|(p, q)| p.iter().zip(q).all(|(x, y)| (x - y).abs() <= 1e-6 + 1e-5 * y.abs()))
}

/// Weighted k-means (k-means++ start, best of 4 starts by weighted inertia), as numpy draws it.
pub fn kmeans(x: &[[f64; 3]], w: &[f64], k: usize, seed: u32) -> Vec<[f64; 3]> {
    let (iters, n_init) = (40, 4);
    let rounded: Vec<[f64; 3]> = x.iter().map(|p| p.map(|v| np::round(v, 4))).collect();
    let k = k.min(unique_rows(&rounded).0);
    let mut rng = Rng::new(seed);
    let total = np::sum(w);
    let p: Vec<f64> = w.iter().map(|v| v / total).collect();
    let mut best: Option<Vec<[f64; 3]>> = None;
    let mut best_inertia = f64::INFINITY;
    for _ in 0..n_init {
        let mut c = vec![x[rng.choice(&p)]];
        for _ in 1..k {
            let d2: Vec<f64> = x.iter().zip(w).map(|(q, wi)| {
                c.iter().map(|ci| np::sq3(*q, *ci)).fold(f64::INFINITY, f64::min) * wi
            }).collect();
            let sum = np::sum(&d2);
            if sum > 0.0 {
                c.push(x[rng.choice(&d2.iter().map(|v| v / sum).collect::<Vec<_>>())]);
            } else {
                c.push(x[rng.integers(x.len() as u64) as usize]);
            }
        }
        let mut lbl = nearest(x, &c);
        for _ in 0..iters {
            lbl = nearest(x, &c);
            let new: Vec<[f64; 3]> = (0..k).map(|j| {
                let members: Vec<usize> = (0..x.len()).filter(|&i| lbl[i] == j).collect();
                if members.is_empty() { c[j] } else { average(x, w, &members) }
            }).collect();
            if allclose(&new, &c) {
                break;
            }
            c = new;
        }
        let inertia = np::sum(&x.iter().zip(&lbl).zip(w).map(|((q, &l), wi)| np::sq3(*q, c[l]) * wi).collect::<Vec<_>>());
        if inertia < best_inertia {
            (best, best_inertia) = (Some(c), inertia);
        }
    }
    best.expect("at least one start")
}

/// Merge palette entries closer than `min_delta` (Oklab): k is a maximum, not a quota. The lighter
/// entry folds into the heavier.
pub fn merge_close(mut pal: Vec<[f64; 3]>, x: &[[f64; 3]], w: &[f64], min_delta: f64) -> Vec<[f64; 3]> {
    while pal.len() > 1 {
        let lbl = nearest(x, &pal);
        let mut mass = vec![0.0; pal.len()];
        for (l, wi) in lbl.iter().zip(w) {
            mass[*l] += wi;
        }
        let n = pal.len();
        let d: Vec<f64> = (0..n * n).map(|ij| np::dist3(pal[ij / n], pal[ij % n]) + if ij / n == ij % n { 9.0 } else { 0.0 }).collect();
        let at = np::argmin(&d);
        let (i, j) = (at / n, at % n);
        if d[at] >= min_delta {
            break;
        }
        pal.remove(if mass[i] < mass[j] { i } else { j });
        let lbl = nearest(x, &pal);
        pal = (0..pal.len()).map(|c| {
            let members: Vec<usize> = (0..x.len()).filter(|&i| lbl[i] == c).collect();
            if members.is_empty() { pal[c] } else { average(x, w, &members) }
        }).collect();
    }
    pal
}

/// The distinct colours (rounded to 3 places) with summed weights and weighted means: k-means on these
/// is much faster and gives the same result.
fn grouped(x: &[[f64; 3]], w: &[f64]) -> (Vec<[f64; 3]>, Vec<f64>) {
    let q: Vec<[f64; 3]> = x.iter().map(|p| p.map(|v| np::round(v, 3))).collect();
    let (n, inv) = unique_rows(&q);
    let mut ws = vec![0.0; n];
    for (g, wi) in inv.iter().zip(w) {
        ws[*g] += wi;
    }
    let mut xs = vec![[0.0; 3]; n];
    for c in 0..3 {
        let mut sums = vec![0.0; n];
        for ((g, p), wi) in inv.iter().zip(x).zip(w) {
            sums[*g] += p[c] * wi;
        }
        for g in 0..n {
            xs[g][c] = sums[g] / ws[g];
        }
    }
    (xs, ws)
}

fn weights(cells: &Cells, saliency: bool, n: usize) -> Vec<f64> {
    if saliency { saliency_weights(cells) } else { vec![1.0; n] }
}

/// Fit one palette (at most `k` Oklab colours) on all opaque cells of all frames.
pub fn fit(cells: &Cells, k: usize, saliency: bool, seed: u32) -> Vec<[f64; 3]> {
    let min_delta = 0.04;
    let x = cells.opaque();
    let w = weights(cells, saliency, x.len());
    let (xs, ws) = grouped(&x, &w);
    let pal = kmeans(&xs, &ws, k, seed);
    merge_close(pal, &xs, &ws, min_delta)
}

/// Family palette: keep `base` exactly and add at most `k_new` colours for the cells the base cannot
/// draw (nearest base colour further than 0.06). New colours closer than 0.04 to a base colour are
/// dropped. Base first.
pub fn extend(cells: &Cells, base: &[[f64; 3]], k_new: usize, saliency: bool, seed: u32) -> Vec<[f64; 3]> {
    let (keep_delta, min_delta) = (0.06, 0.04);
    let x = cells.opaque();
    if x.is_empty() || k_new < 1 {
        return base.to_vec();
    }
    let w = weights(cells, saliency, x.len());
    let near = |p: &[f64; 3]| base.iter().map(|b| np::sq3(*p, *b).sqrt()).fold(f64::INFINITY, f64::min);
    let miss: Vec<usize> = (0..x.len()).filter(|&i| near(&x[i]) > keep_delta).collect();
    if miss.len() < 4 {
        return base.to_vec();
    }
    let xm: Vec<[f64; 3]> = miss.iter().map(|&i| x[i]).collect();
    let wm: Vec<f64> = miss.iter().map(|&i| w[i]).collect();
    let (xs, ws) = grouped(&xm, &wm);
    let new = merge_close(kmeans(&xs, &ws, k_new, seed), &xs, &ws, min_delta);
    let mut out = base.to_vec();
    out.extend(new.into_iter().filter(|c| near(c) >= min_delta));
    out
}
