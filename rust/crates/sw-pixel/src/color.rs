//! sRGB <-> Oklab (Björn Ottosson). sRGB channels are 0..255. Port of `spritewaffle/pixel/color.py`.

type M3 = [[f64; 3]; 3];

const M1: M3 = [
    [0.4122214708, 0.5363325363, 0.0514459929],
    [0.2119034982, 0.6806995451, 0.1073969566],
    [0.0883024619, 0.2817188376, 0.6299787005],
];
const M2: M3 = [
    [0.2104542553, 0.7936177850, -0.0040720468],
    [1.9779984951, -2.4285922050, 0.4505937099],
    [0.0259040371, 0.7827717662, -0.8086757660],
];

/// numpy's `np.linalg.inv` of M1 and M2, as it prints them (LAPACK's last digits, not the cofactors').
const M1I: M3 = [
    [4.076741661347994, -3.3077115904081933, 0.23096992872942793],
    [-1.2684380040921763, 2.6097574006633715, -0.3413193963102196],
    [-0.004196086541837079, -0.7034186144594495, 1.7076147009309446],
];
const M2I: M3 = [
    [0.9999999984505196, 0.39633779217376774, 0.2158037580607588],
    [1.0000000088817607, -0.10556134232365633, -0.0638541747717059],
    [1.0000000546724108, -0.08948418209496574, -1.2914855378640917],
];

fn mul(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// `rows @ m.T` as numpy's BLAS does it (measured on numpy 2.1 / OpenBLAS): with two rows or more
/// (dgemm) each value is fma(x2, m2, fma(x1, m1, x0 * m0)); a single row (dgemv) is
/// fma(x2, m2, fma(x0, m0, x1 * m1)). Plain arithmetic differs in the last digit.
fn matmul(m: &M3, rows: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let one = rows.len() == 1;
    rows.iter().map(|v| [0, 1, 2].map(|r| if one {
        v[2].mul_add(m[r][2], v[0].mul_add(m[r][0], v[1] * m[r][1]))
    } else {
        v[2].mul_add(m[r][2], v[1].mul_add(m[r][1], v[0] * m[r][0]))
    })).collect()
}

/// `srgb_to_oklab(array)` on an array of `rows` colours, to the bit (numpy's pow, cbrt and BLAS).
pub fn srgb_to_oklab_rows(rows: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let lin: Vec<[f64; 3]> = rows.iter().map(|c| c.map(to_linear)).collect();
    let lms: Vec<[f64; 3]> = matmul(&M1, &lin).into_iter().map(|c| c.map(f64::cbrt)).collect();
    matmul(&M2, &lms)
}

/// `oklab_to_srgb(array)` on an array of `rows` colours, to the bit.
pub fn oklab_to_srgb_rows(rows: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let lms: Vec<[f64; 3]> = matmul(&M2I, rows).into_iter().map(|c| c.map(|v| v.powf(3.0))).collect();
    matmul(&M1I, &lms).into_iter().map(|c| c.map(to_srgb)).collect()
}

/// The inverse of a 3x3 matrix by cofactors (the Python side uses `numpy.linalg.inv`).
fn inverse(m: &M3) -> M3 {
    let c = |r: usize, k: usize| {
        let (r1, r2, k1, k2) = ((r + 1) % 3, (r + 2) % 3, (k + 1) % 3, (k + 2) % 3);
        m[r1][k1] * m[r2][k2] - m[r1][k2] * m[r2][k1]
    };
    let det = m[0][0] * c(0, 0) + m[0][1] * c(0, 1) + m[0][2] * c(0, 2);
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for k in 0..3 {
            out[k][r] = c(r, k) / det;
        }
    }
    out
}

fn to_linear(c: f64) -> f64 {
    let c = c / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    (if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }) * 255.0
}

pub fn srgb_to_oklab(rgb: [f64; 3]) -> [f64; 3] {
    let lms = mul(&M1, rgb.map(to_linear));
    mul(&M2, lms.map(f64::cbrt))
}

pub fn oklab_to_srgb(lab: [f64; 3]) -> [f64; 3] {
    let lms = mul(&inverse(&M2), lab).map(|v| v * v * v);
    mul(&inverse(&M1), lms).map(to_srgb)
}

/// `#rrggbb` (the `#` is optional) to channels. `None` when it is not six hex digits.
pub fn hex_to_rgb(hex: &str) -> Option<[u8; 3]> {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

pub fn rgb_to_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trip_and_refusals() {
        assert_eq!(hex_to_rgb("#2a7FD4"), Some([0x2a, 0x7f, 0xd4]));
        assert_eq!(rgb_to_hex([0x2a, 0x7f, 0xd4]), "#2a7fd4");
        for bad in ["", "#12345", "#12345g", "#1234567", "#12é45"] {
            assert_eq!(hex_to_rgb(bad), None, "{bad}");
        }
    }

    #[test]
    fn white_is_l_one_with_no_chroma() {
        let lab = srgb_to_oklab([255.0; 3]);
        assert!((lab[0] - 1.0).abs() < 1e-6 && lab[1].abs() < 1e-6 && lab[2].abs() < 1e-6);
    }
}
