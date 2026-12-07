//! The Python code is the reference. `rust/parity/make_golden.py` writes `golden/pixel.txt` from it;
//! these tests refuse any drift: Oklab within 1e-9, sRGB round trip within 1e-6, palette indices exact.

use sw_pixel::{color, quantize};

fn floats(line: &str) -> Vec<f64> {
    line.split_whitespace().map(|t| t.parse().expect("a number")).collect()
}

fn triples(v: &[f64]) -> Vec<[f64; 3]> {
    v.chunks(3).map(|c| [c[0], c[1], c[2]]).collect()
}

#[test]
fn matches_python() {
    let text = include_str!("golden/pixel.txt");
    let mut lines = text.lines();
    let (mut colours, mut cases, mut cells_checked) = (0, 0, 0);
    while let Some(head) = lines.next() {
        let h: Vec<&str> = head.split_whitespace().collect();
        match h[0] {
            "colors" => {
                for _ in 0..h[1].parse::<usize>().unwrap() {
                    let v = floats(lines.next().unwrap());
                    let lab = color::srgb_to_oklab([v[0], v[1], v[2]]);
                    let back = color::oklab_to_srgb(lab);
                    for i in 0..3 {
                        assert!((lab[i] - v[3 + i]).abs() < 1e-9, "oklab of {:?}: {:?}", &v[..3], lab);
                        assert!((back[i] - v[6 + i]).abs() < 1e-6, "srgb back of {:?}: {:?}", &v[..3], back);
                    }
                    colours += 1;
                }
            }
            "assign" => {
                let frames: usize = h[1].parse().unwrap();
                let threshold: f64 = h[4].parse().unwrap();
                let looped = h[5] == "1";
                let pal = triples(&floats(lines.next().unwrap()));
                assert_eq!(pal.len(), h[3].parse::<usize>().unwrap());
                let (mut lab, mut alpha, mut want) = (vec![], vec![], vec![]);
                for _ in 0..frames {
                    lab.push(triples(&floats(lines.next().unwrap())));
                    alpha.push(lines.next().unwrap().split_whitespace().map(|t| t == "1").collect::<Vec<_>>());
                    want.push(lines.next().unwrap().split_whitespace().map(|t| t.parse::<i32>().unwrap()).collect::<Vec<_>>());
                }
                let got = quantize::assign(&lab, &alpha, &pal, threshold, looped);
                assert_eq!(got, want, "case: {head}");
                cells_checked += want.iter().map(Vec::len).sum::<usize>();
                cases += 1;
            }
            other => panic!("unknown section {other}"),
        }
    }
    assert_eq!((colours, cases), (64, 5), "the golden file is shorter than expected");
    println!("{colours} colours, {cases} assign cases, {cells_checked} cells: all match Python");
}
