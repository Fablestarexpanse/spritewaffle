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

fn mul(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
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
