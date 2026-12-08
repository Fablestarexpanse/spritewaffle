//! The chroma key must give Python's pictures, pixel for pixel.
//! Golden pictures: `rust/parity/make_chroma_golden.py` (made-up figures, fixed random seed).

use std::path::{Path, PathBuf};

use sw_pixel::chroma;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/chroma")
}

/// A PNG's size and its bytes as stored (RGB or RGBA).
fn read(path: &Path) -> (usize, usize, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap())).read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.bit_depth, png::BitDepth::Eight, "{}", path.display());
    buf.truncate(info.buffer_size());
    (info.width as usize, info.height as usize, buf)
}

fn differing(a: &[u8], b: &[u8], channels: usize) -> usize {
    assert_eq!(a.len(), b.len());
    a.chunks(channels).zip(b.chunks(channels)).filter(|(x, y)| x != y).count()
}

#[test]
fn every_picture_keys_as_in_python() {
    let mut names: Vec<String> = std::fs::read_dir(folder()).unwrap().flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.ends_with(".png") && !n.ends_with(".key.png") && !n.ends_with(".flat.png"))
        .map(|n| n.trim_end_matches(".png").to_string()).collect();
    names.sort();
    assert_eq!(names.len(), 11, "{names:?}");
    let mut keyed_somewhere = 0;
    for name in &names {
        let (w, h, rgb) = read(&folder().join(format!("{name}.png")));
        assert_eq!(rgb.len(), w * h * 3, "{name} is RGB");
        let (_, _, want_key) = read(&folder().join(format!("{name}.key.png")));
        let (_, _, want_flat) = read(&folder().join(format!("{name}.flat.png")));

        let got = chroma::key(&rgb, w, h, false);
        assert_eq!(differing(&got, &want_key, 4), 0, "{name}: keyed pixels that differ from Python");
        let flat = chroma::flatten_background(&rgb, w, h);
        assert_eq!(differing(&flat, &want_flat, 3), 0, "{name}: flattened pixels that differ from Python");
        keyed_somewhere += got.chunks(4).filter(|p| p[3] == 0).count();
    }
    assert!(keyed_somewhere > 100_000, "the pictures do have background to key: {keyed_somewhere}");
}

#[test]
fn the_key_keeps_its_promises() {
    // exact green all over: everything is keyed, and flattening gives it back
    let green = [0u8, 255, 0].repeat(12 * 9);
    assert!(chroma::key(&green, 12, 9, false).chunks(4).all(|p| p == [0, 0, 0, 0]));
    assert_eq!(chroma::flatten_background(&green, 12, 9), green);
    // a picture with no green is left whole: a pixel is never removed for anything but being background
    let grey = [90u8, 90, 90].repeat(12 * 9);
    assert!(chroma::key(&grey, 12, 9, false).chunks(4).all(|p| p == [90, 90, 90, 255]));
    assert!(chroma::key(&[], 0, 0, false).is_empty());
}
