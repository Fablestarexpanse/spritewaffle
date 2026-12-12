//! The frame picker: start, end, key beats, then evenly spaced in-betweens, for the 12- and 24-frame
//! sets (port of `spritewaffle/frames/picker.py`).
//!
//! Both sets share the start, the end and the key beats. Key beats are the local extremes of the
//! smoothed silhouette motion: minima are held poses (contact, apex, impact), maxima the fastest passes.
//! Blurry, duplicate and malformed frames are never picked as in-betweens while others are left.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::analysis::{frame_diff, loop_point, mask_distance, motion_energy, sharpness, silhouettes, Mask};
use crate::cv::Img;

/// `'1,6,11,17'` and ranges `'24-48'` (both ends in) to sorted numbers, each once.
pub fn parse_indices(spec: &str) -> Result<Vec<usize>, String> {
    let bad = |part: &str| format!("\"{part}\" is not a frame number or a range like 24-48");
    let mut out = std::collections::BTreeSet::new();
    for part in spec.replace(' ', "").split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                let (a, b): (usize, usize) = (a.parse().map_err(|_| bad(part))?, b.parse().map_err(|_| bad(part))?);
                out.extend(a..=b);
            }
            None => {
                out.insert(part.parse::<usize>().map_err(|_| bad(part))?);
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The frames of one set, each with why it was picked.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub indices: Vec<usize>,
    pub reasons: Vec<String>,
}

/// What the picker knows of a clip.
pub struct ClipAnalysis {
    pub n: usize,
    pub energy: Vec<f64>,
    pub masks: Vec<Mask>,
    /// Frame number to why it is not picked while others are left: "blurry", "duplicate",
    /// "malformed:empty", "malformed:area".
    pub bad: BTreeMap<usize, String>,
}

/// numpy's median.
fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let m = v.len() / 2;
    if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 }
}

/// Python's defaults: a frame is blurry below 0.35 of the median sharpness, a duplicate when its
/// silhouette is within 0.002 of the one before (and the picture within 0.3 grey), malformed when its
/// area is more than 0.4 away from the median.
pub fn analyse(frames: &[Img]) -> ClipAnalysis {
    let (blur_ratio, dup_eps, area_tol) = (0.35, 0.002, 0.4);
    let masks = silhouettes(frames, 256);
    let energy = motion_energy(&masks);
    let sharp = sharpness(frames);
    let area: Vec<f64> = masks.iter().map(|m| m.area() as f64).collect();
    let med_area = if area.is_empty() { 0.0 } else { median(&area) };
    let med_sharp = median(&sharp);
    let mut bad = BTreeMap::new();
    for i in 0..frames.len() {
        let why = if area[i] == 0.0 {
            Some("malformed:empty")
        } else if med_area != 0.0 && (area[i] - med_area).abs() / med_area > area_tol {
            Some("malformed:area")
        } else if sharp[i] < blur_ratio * med_sharp {
            Some("blurry")
        } else if i > 0 && mask_distance(&masks[i], &masks[i - 1]) < dup_eps && frame_diff(&frames[i - 1..=i])[0] < 0.3 {
            Some("duplicate")
        } else {
            None
        };
        if let Some(why) = why {
            bad.insert(i, why.to_string());
        }
    }
    ClipAnalysis { n: frames.len(), energy, masks, bad }
}

/// `np.convolve(energy, np.ones(3) / 3, mode="same")`, added up in numpy's order.
fn smoothed(energy: &[f64]) -> Vec<f64> {
    let k = 1.0 / 3.0;
    let n = energy.len();
    (0..n).map(|i| {
        let lo = i.saturating_sub(1);
        let hi = (i + 1).min(n - 1);
        energy[lo..=hi].iter().fold(0.0, |s, v| s + v * k)
    }).collect()
}

/// The local extremes of the smoothed motion strictly between `start` and `end`, the most prominent
/// first, at least `min_gap` (2) apart and from the ends, at most `max_keys`; given in frame order.
pub fn key_beats(energy: &[f64], start: usize, end: usize, max_keys: usize, bad: &BTreeMap<usize, String>) -> Vec<(usize, String)> {
    let min_gap = 2;
    if end < start + 3 || max_keys == 0 || energy.is_empty() {
        return Vec::new();
    }
    let e = smoothed(energy);
    let mut cands: Vec<(f64, usize, &str)> = Vec::new();
    for i in start + 1..end.min(e.len()) {
        if bad.contains_key(&i) {
            continue;
        }
        let window = &e[i.saturating_sub(2)..(i + 3).min(e.len())];
        let lo = window.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = window.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        if e[i] == lo && hi > lo {
            cands.push((hi - e[i], i, "key:hold"));
        } else if e[i] == hi && hi > lo {
            cands.push((e[i] - lo, i, "key:fast"));
        }
    }
    // Python sorts the (prominence, frame, reason) tuples, largest first
    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal).then(b.1.cmp(&a.1)).then(b.2.cmp(a.2)));
    let mut keys: Vec<(usize, String)> = Vec::new();
    for (_, i, why) in cands {
        if keys.iter().all(|(k, _)| i.abs_diff(*k) >= min_gap) && i.abs_diff(start) >= min_gap && end.abs_diff(i) >= min_gap {
            keys.push((i, why.to_string()));
        }
        if keys.len() >= max_keys {
            break;
        }
    }
    keys.sort();
    keys
}

/// Add evenly spaced in-betweens to `fixed` until there are `n`, in the largest gap first, keeping off
/// bad frames while there are others.
fn fill(end: usize, fixed: BTreeMap<usize, String>, n: usize, bad: &BTreeMap<usize, String>, looped: bool) -> Selection {
    let mut chosen = fixed;
    let span_end = if looped { end } else { end + 1 }; // looped: the end is not played (it is the start again)
    while chosen.len() < n {
        let mut bounds: Vec<usize> = chosen.keys().cloned().collect();
        if looped {
            bounds.push(span_end);
        }
        let mut gaps: Vec<(usize, usize, usize)> = bounds.windows(2).map(|p| (p[1] - p[0], p[0], p[1])).collect();
        gaps.sort_by(|a, b| b.cmp(a));
        let mut placed = false;
        for (size, a, b) in gaps {
            if size < 2 {
                break;
            }
            let ideal = (a + b) as f64 / 2.0;
            let mut options: Vec<usize> = (a + 1..b).collect();
            options.sort_by(|x, y| (*x as f64 - ideal).abs().partial_cmp(&(*y as f64 - ideal).abs()).unwrap_or(Ordering::Equal));
            if let Some(i) = options.iter().find(|i| !bad.contains_key(i) && !chosen.contains_key(i)) {
                chosen.insert(*i, "inbetween".into());
                placed = true;
            } else if let Some(i) = options.iter().find(|i| !chosen.contains_key(i)) {
                // only bad frames are left in the largest gap
                chosen.insert(*i, format!("inbetween(fallback:{})", bad.get(i).map_or("", String::as_str)));
                placed = true;
            }
            if placed {
                break;
            }
        }
        if !placed {
            break;
        }
    }
    let (indices, reasons) = chosen.into_iter().unzip();
    Selection { indices, reasons }
}

/// What `select` picked.
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    pub start: usize,
    pub end: usize,
    pub looped: bool,
    /// How far the loop's end is from its start (1 - IoU), when it was looked for.
    pub loop_seam: Option<f64>,
    pub keys: Vec<(usize, String)>,
    /// Each count with its frames, in the order of `counts`.
    pub sets: Vec<(usize, Selection)>,
    pub dropped: BTreeMap<usize, String>,
    pub warnings: Vec<String>,
}

/// Pick the frame sets. `manual` (like "1,6,11-17") is taken as it is, as one set.
pub fn select(clip: &ClipAnalysis, counts: &[usize], looped: bool, manual: Option<&str>) -> Result<Picked, String> {
    let mut warnings = Vec::new();
    if let Some(spec) = manual.filter(|m| !m.is_empty()) {
        let idx: Vec<usize> = parse_indices(spec)?.into_iter().filter(|i| *i < clip.n).collect();
        let sel = Selection { reasons: vec!["manual".into(); idx.len()], indices: idx.clone() };
        return Ok(Picked { start: idx.first().copied().unwrap_or(0), end: idx.last().copied().unwrap_or(0), looped, loop_seam: None,
                           keys: Vec::new(), sets: vec![(idx.len(), sel)], dropped: BTreeMap::new(), warnings });
    }
    let n = clip.n;
    let mut start = 0;
    while clip.bad.contains_key(&start) && start + 1 < n {
        start += 1;
    }
    let mut loop_seam = None;
    let end = if looped {
        let most = counts.iter().copied().max().unwrap_or(0);
        let (end, d) = loop_point(&clip.masks, start, most.min(n.saturating_sub(start + 1)));
        if d > 0.15 {
            warnings.push(format!("loop seam weak: best end {end} differs from start by {d:.2} (1-IoU)"));
        }
        loop_seam = Some(d);
        end
    } else {
        let mut end = n.saturating_sub(1);
        while clip.bad.contains_key(&end) && end > start {
            end -= 1;
        }
        end
    };
    let available = if looped { end - start } else { end - start + 1 };
    let fewest = counts.iter().copied().min().unwrap_or(0);
    let keys = key_beats(&clip.energy, start, end, fewest / 3, &clip.bad);
    let mut sets: Vec<(usize, Selection)> = Vec::new();
    for &count in counts {
        if available < count {
            warnings.push(format!("only {available} frames in range, {count}f set will be short"));
        }
        let mut fixed = BTreeMap::from([(start, "start".to_string())]);
        if !looped {
            fixed.insert(end, "end".into());
        }
        fixed.extend(keys.iter().cloned());
        let sel = fill(end, fixed, count.min(available), &clip.bad, looped);
        sets.retain(|(c, _)| *c != count);
        sets.push((count, sel));
    }
    Ok(Picked { start, end, looped, loop_seam, keys, sets, dropped: clip.bad.clone(), warnings })
}
