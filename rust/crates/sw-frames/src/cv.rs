//! The three OpenCV calls the clip signals make, written out so they give OpenCV's numbers:
//! `cv2.resize(..., interpolation=cv2.INTER_AREA)` to a smaller size, `cv2.cvtColor(RGB2GRAY)` and
//! `cv2.Laplacian(grey, CV_64F)` (3x3, border reflected without repeating the edge).

use std::path::Path;

/// A picture: `cn` bytes a pixel (1 grey, 3 RGB, 4 RGBA), rows top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub cn: usize,
    pub px: Vec<u8>,
}

impl Img {
    pub fn new(w: usize, h: usize, cn: usize, px: Vec<u8>) -> Img {
        assert_eq!(px.len(), w * h * cn, "{w} x {h} x {cn} bytes");
        Img { w, h, cn, px }
    }

    /// The RGB bytes (alpha dropped).
    pub fn rgb(&self) -> Vec<u8> {
        match self.cn {
            3 => self.px.clone(),
            4 => self.px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
            1 => self.px.iter().flat_map(|v| [*v; 3]).collect(),
            n => panic!("{n} channels"),
        }
    }

    /// Rows `y0..y1` and columns `x0..x1`.
    pub fn crop(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Img {
        let (x1, y1) = (x1.min(self.w), y1.min(self.h));
        let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0) * self.cn);
        for y in y0..y1 {
            px.extend_from_slice(&self.px[(y * self.w + x0) * self.cn..(y * self.w + x1) * self.cn]);
        }
        Img::new(x1 - x0, y1 - y0, self.cn, px)
    }

    /// A PNG as Pillow's `video.load` reads it: RGBA when the file has alpha, else RGB.
    pub fn read(path: &Path) -> Result<Img, String> {
        let bad = |e: &dyn std::fmt::Display| format!("cannot read the picture {}: {e}", path.display());
        let file = std::fs::File::open(path).map_err(|e| bad(&e))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
        // a palette picture with a transparent entry is mode "P" in Pillow: read as RGB, as Python does
        let palette = reader.info().color_type == png::ColorType::Indexed;
        let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"too large"))?];
        let info = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
        buf.truncate(info.buffer_size());
        let (w, h) = (info.width as usize, info.height as usize);
        Ok(match info.color_type {
            png::ColorType::Rgba if palette => Img::new(w, h, 3, buf.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()),
            png::ColorType::Rgba => Img::new(w, h, 4, buf),
            png::ColorType::Rgb => Img::new(w, h, 3, buf),
            png::ColorType::Grayscale => Img::new(w, h, 3, buf.iter().flat_map(|v| [*v; 3]).collect()),
            png::ColorType::GrayscaleAlpha => Img::new(w, h, 3, buf.chunks_exact(2).flat_map(|p| [p[0]; 3]).collect()),
            png::ColorType::Indexed => return Err(bad(&"palette not expanded")),
        })
    }

    /// Write as an 8-bit RGB or RGBA PNG.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let bad = |e: &dyn std::fmt::Display| format!("cannot write {}: {e}", path.display());
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        encoder.set_color(match self.cn {
            4 => png::ColorType::Rgba,
            3 => png::ColorType::Rgb,
            _ => png::ColorType::Grayscale,
        });
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| bad(&e))?;
        writer.write_image_data(&self.px).map_err(|e| bad(&e))?;
        writer.finish().map_err(|e| bad(&e))?;
        std::fs::write(path, out).map_err(|e| bad(&e))
    }
}

/// OpenCV's `cvRound`: to the nearest, a half to the even neighbour.
fn cv_round(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// `saturate_cast<uchar>(float)`.
fn to_u8(v: f32) -> u8 {
    v.round_ties_even().clamp(0.0, 255.0) as u8
}

/// `cv2.resize(img, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)` with `k <= 1`.
pub fn resize_area(img: &Img, k: f64) -> Img {
    let (dw, dh) = (cv_round(img.w as f64 * k) as usize, cv_round(img.h as f64 * k) as usize);
    if (dw, dh) == (img.w, img.h) {
        return img.clone();
    }
    let scale = 1.0 / k;
    let whole = cv_round(scale);
    if (scale - whole as f64).abs() < f64::EPSILON {
        area_fast(img, dw, dh, whole as usize)
    } else {
        area(img, dw, dh, scale)
    }
}

/// One source pixel's share of one destination pixel along an axis (OpenCV's `DecimateAlpha`).
struct Share {
    dst: usize,
    src: usize,
    alpha: f32,
}

/// OpenCV's `computeResizeAreaTab`.
fn shares(ssize: usize, dsize: usize, scale: f64) -> Vec<Share> {
    let mut tab = Vec::new();
    for dx in 0..dsize {
        let fsx1 = dx as f64 * scale;
        let fsx2 = fsx1 + scale;
        let cell = scale.min(ssize as f64 - fsx1);
        let sx2 = (fsx2.floor() as i64).min(ssize as i64 - 1);
        let sx1 = (fsx1.ceil() as i64).min(sx2);
        if sx1 as f64 - fsx1 > 1e-3 {
            tab.push(Share { dst: dx, src: (sx1 - 1) as usize, alpha: ((sx1 as f64 - fsx1) / cell) as f32 });
        }
        for sx in sx1..sx2 {
            tab.push(Share { dst: dx, src: sx as usize, alpha: (1.0 / cell) as f32 });
        }
        if fsx2 - sx2 as f64 > 1e-3 {
            tab.push(Share { dst: dx, src: sx2 as usize, alpha: ((fsx2 - sx2 as f64).min(1.0).min(cell) / cell) as f32 });
        }
    }
    tab
}

/// OpenCV's `ResizeArea_Invoker<uchar, float>`: rows are summed in float in the table's order.
fn area(img: &Img, dw: usize, dh: usize, scale: f64) -> Img {
    let cn = img.cn;
    let (xtab, ytab) = (shares(img.w, dw, scale), shares(img.h, dh, scale));
    let width = dw * cn;
    let mut out = vec![0u8; width * dh];
    let (mut buf, mut sum) = (vec![0f32; width], vec![0f32; width]);
    let mut prev = ytab.first().map_or(0, |s| s.dst);
    for y in &ytab {
        let row = &img.px[y.src * img.w * cn..];
        buf.iter_mut().for_each(|v| *v = 0.0);
        for x in &xtab {
            for c in 0..cn {
                buf[x.dst * cn + c] += row[x.src * cn + c] as f32 * x.alpha;
            }
        }
        if y.dst != prev {
            for dx in 0..width {
                out[prev * width + dx] = to_u8(sum[dx]);
                sum[dx] = y.alpha * buf[dx];
            }
            prev = y.dst;
        } else {
            for dx in 0..width {
                sum[dx] += y.alpha * buf[dx];
            }
        }
    }
    for dx in 0..width {
        out[prev * width + dx] = to_u8(sum[dx]);
    }
    Img::new(dw, dh, cn, out)
}

/// OpenCV's whole-number area resize (`resizeAreaFast_`): the mean of each block. For 2 x 2 blocks of 1, 3
/// or 4 channels OpenCV's vector code rounds a half up, `(sum + 2) >> 2`; otherwise `sum * (1/area)` rounded
/// to even. A block cut by the edge is the mean of what is inside.
fn area_fast(img: &Img, dw: usize, dh: usize, s: usize) -> Img {
    let cn = img.cn;
    let mut out = vec![0u8; dw * dh * cn];
    let inv = 1.0f32 / (s * s) as f32;
    let shift = s == 2 && matches!(cn, 1 | 3 | 4);
    for dy in 0..dh {
        for dx in 0..dw {
            for c in 0..cn {
                let (mut sum, mut count) = (0u32, 0u32);
                for sy in dy * s..(dy * s + s).min(img.h) {
                    for sx in dx * s..(dx * s + s).min(img.w) {
                        sum += img.px[(sy * img.w + sx) * cn + c] as u32;
                        count += 1;
                    }
                }
                out[(dy * dw + dx) * cn + c] = if count == 0 {
                    0
                } else if count as usize == s * s {
                    if shift { ((sum + 2) >> 2) as u8 } else { to_u8(sum as f32 * inv) }
                } else {
                    to_u8(sum as f32 / count as f32)
                };
            }
        }
    }
    Img::new(dw, dh, cn, out)
}

/// `cv2.cvtColor(rgb, cv2.COLOR_RGB2GRAY)` on 8 bits: OpenCV 4's 15-bit fixed-point weights
/// (0.299, 0.587, 0.114 times 32768). The 14-bit ones of older OpenCV differ on about 1 pixel in 1000.
pub fn grey(img: &Img) -> Vec<u8> {
    img.px.chunks_exact(img.cn).map(|p| ((p[0] as u32 * 9798 + p[1] as u32 * 19235 + p[2] as u32 * 3735 + 16384) >> 15) as u8).collect()
}

/// The variance of `cv2.Laplacian(grey, cv2.CV_64F)` (aperture 1: the 4-neighbour kernel; the border is
/// reflected without repeating the edge pixel).
pub fn laplacian_variance(grey: &[u8], w: usize, h: usize) -> f64 {
    if w == 0 || h == 0 {
        return 0.0;
    }
    let reflect = |i: i64, n: usize| -> usize {
        if n == 1 {
            return 0;
        }
        let n = n as i64;
        (if i < 0 { -i } else if i >= n { 2 * n - 2 - i } else { i }) as usize
    };
    let at = |x: i64, y: i64| grey[reflect(y, h) * w + reflect(x, w)] as f64;
    let mut values = Vec::with_capacity(w * h);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            values.push(at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1) - 4.0 * at(x, y));
        }
    }
    let mean = np_sum(&values) / values.len() as f64;
    let squares: Vec<f64> = values.iter().map(|v| (v - mean) * (v - mean)).collect();
    np_sum(&squares) / values.len() as f64
}

/// numpy's sum of a float array as `np.var` and `np.mean` of a 1-D array make it, in its order: chunks of
/// 8192 values (its buffer) added one after another, each chunk summed pairwise (8 running sums in blocks
/// of up to 128, halves above that). Another order changes the last digits. Checked against numpy 2.1.
pub fn np_sum(values: &[f64]) -> f64 {
    values.chunks(8192).fold(0.0, |sum, chunk| sum + pairwise(chunk))
}

fn pairwise(a: &[f64]) -> f64 {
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
