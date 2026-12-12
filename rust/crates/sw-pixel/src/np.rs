//! numpy's arithmetic order, where the last digits depend on it. Checked against numpy 2.1.

/// numpy's sum of a float array as `np.var` and `np.mean` of a 1-D array make it, in its order: chunks of
/// 8192 values (its buffer) added one after another, each chunk summed pairwise (8 running sums in blocks
/// of up to 128, halves above that). Another order changes the last digits. Checked against numpy 2.1.
pub fn sum(values: &[f64]) -> f64 {
    values.chunks(8192).fold(0.0, |sum, chunk| sum + pairwise(chunk))
}

pub fn pairwise(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        a.iter().fold(0.0, |s, v| s + v)
    } else if n <= 128 {
        let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
        let mut i = 8;
        while i < n - n % 8 {
            for j in 0..8 {
                r[j] += a[i + j];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for v in &a[i..] {
            res += v;
        }
        res
    } else {
        let half = n / 2;
        let half = half - half % 8;
        pairwise(&a[..half]) + pairwise(&a[half..])
    }
}

/// Adding one after another, as numpy does along an axis that is not the innermost (`a.sum(0)` of rows).
pub fn sequential(a: impl IntoIterator<Item = f64>) -> f64 {
    a.into_iter().fold(0.0, |s, v| s + v)
}

/// numpy's median: the middle value, or the mean of the two middle ones. NaN for nothing.
pub fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// `np.round(x, decimals)`: `rint(x * 10**d) / 10**d`.
pub fn round(x: f64, decimals: i32) -> f64 {
    let f = 10f64.powi(decimals);
    (x * f).round_ties_even() / f
}

/// Python's `round(x, n)` on a float: the nearest decimal with `n` places, as `json` then writes it.
pub fn py_round(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().expect("a formatted float reads back")
}

/// `np.linalg.norm` of a 3-vector difference: the squares added in order.
pub fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    sq3(a, b).sqrt()
}

/// `((a - b) ** 2).sum(-1)` for a 3-vector.
pub fn sq3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (x, y, z) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    x * x + y * y + z * z
}

/// `argmin` / `argmax`: the first of equal extremes.
pub fn argmin(a: &[f64]) -> usize {
    let mut best = 0;
    for (i, v) in a.iter().enumerate() {
        if *v < a[best] {
            best = i;
        }
    }
    best
}

pub fn argmax(a: &[f64]) -> usize {
    let mut best = 0;
    for (i, v) in a.iter().enumerate() {
        if *v > a[best] {
            best = i;
        }
    }
    best
}
