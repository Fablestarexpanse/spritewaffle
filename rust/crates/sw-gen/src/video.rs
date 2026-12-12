//! Reading video with the ffmpeg program (Ronan, 2026-12-12), and the `extract` stage that writes a clip's
//! frames (port of `frames/video.extract` and `core/stages.extract`).
//!
//! Python reads video with OpenCV, whose old ffmpeg turns YUV into RGB with the BT.601 matrix whatever the clip
//! says. ffmpeg is told to do the same (`in_color_matrix=bt601`), and passes every decoded frame through once
//! (`-fps_mode passthrough`, as OpenCV reads them): on all 52 real clips the frames are OpenCV's to the byte.
//! 10-bit clips differ by up to 4 levels (newer ffmpeg converts them differently); none were made so far.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use serde_json::{json, Map, Value};
use sw_frames::analysis::is_frozen;
use sw_frames::contact::contact_sheet;
use sw_frames::cv::Img;
use sw_job::pyjson::dumps;
use sw_job::worker::Failed;
use sw_job::{write, Job};

use crate::clip::hex_sha256;

const VF: &str = "scale=in_color_matrix=bt601:out_range=pc";

fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up over the app
    }
    c.stdin(Stdio::null());
    c
}

/// The ffmpeg program: `SPRITEWAFFLE_FFMPEG` when set, else `ffmpeg` on the PATH.
fn program() -> PathBuf {
    std::env::var_os("SPRITEWAFFLE_FFMPEG").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

/// ffprobe, next to ffmpeg.
fn probe_program() -> PathBuf {
    let ffmpeg = program();
    match ffmpeg.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(dir) => dir.join(if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" }),
        None => PathBuf::from("ffprobe"),
    }
}

/// ffmpeg's first version line, when it runs (asked once).
pub fn ffmpeg_version() -> Option<String> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let out = command(&program()).arg("-version").output().ok().filter(|o| o.status.success())?;
        String::from_utf8_lossy(&out.stdout).lines().next().map(|l| l.trim().to_string())
    }).clone()
}

/// The frame rate OpenCV reports: the stream's average (`avg_frame_rate`, 7.5 on a clip with a pause, where
/// `r_frame_rate` says 12), else `r_frame_rate`; 0 when neither is known.
fn fps(video: &Path) -> f64 {
    let Ok(out) = command(&probe_program()).args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=r_frame_rate,avg_frame_rate", "-of", "default=nw=1"]).arg(video).output() else { return 0.0 };
    let text = String::from_utf8_lossy(&out.stdout);
    let rate = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).and_then(|r| {
        let (n, d) = r.trim().split_once('/')?;
        let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
        (n > 0.0 && d > 0.0).then(|| n / d)
    });
    rate("avg_frame_rate=").or_else(|| rate("r_frame_rate=")).unwrap_or(0.0)
}

/// One whitespace-separated token of a PPM header.
fn token(r: &mut impl Read) -> Option<String> {
    let mut t = String::new();
    let mut b = [0u8];
    loop {
        if r.read(&mut b).ok()? == 0 {
            return (!t.is_empty()).then_some(t);
        }
        if b[0].is_ascii_whitespace() {
            if !t.is_empty() {
                return Some(t);
            }
        } else {
            t.push(b[0] as char);
        }
    }
}

/// Decode every frame of `video` as RGB, giving each to `each` in order. The frame count, or why not.
pub fn frames(video: &Path, mut each: impl FnMut(Img) -> Result<(), String>) -> Result<usize, String> {
    let mut child = command(&program()).args(["-v", "error", "-nostdin", "-i"]).arg(video)
        .args(["-vf", VF, "-fps_mode", "passthrough", "-f", "image2pipe", "-c:v", "ppm", "-"])
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("cannot run ffmpeg ({e}). Install ffmpeg (winget install Gyan.FFmpeg) or set SPRITEWAFFLE_FFMPEG to ffmpeg.exe."))?;
    let mut err = child.stderr.take().expect("piped");
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let mut out = std::io::BufReader::new(child.stdout.take().expect("piped"));
    let mut n = 0;
    let mut failed = None;
    while let Some(magic) = token(&mut out) {
        let header = (|| -> Option<(usize, usize)> {
            (magic == "P6").then_some(())?;
            let (w, h, max) = (token(&mut out)?.parse().ok()?, token(&mut out)?.parse().ok()?, token(&mut out)?.parse::<u32>().ok()?);
            (max == 255).then_some((w, h))
        })();
        let Some((w, h)) = header else {
            failed = Some("ffmpeg gave frames this app cannot read".to_string());
            break;
        };
        let mut px = vec![0u8; w * h * 3];
        if out.read_exact(&mut px).is_err() {
            failed = Some("ffmpeg stopped in the middle of a frame".to_string());
            break;
        }
        if let Err(e) = each(Img::new(w, h, 3, px)) {
            failed = Some(e);
            break;
        }
        n += 1;
    }
    let _ = child.kill();
    let _ = child.wait();
    let said = errors.join().unwrap_or_default();
    if let Some(why) = failed {
        return Err(why);
    }
    if n == 0 {
        // "[in#0 @ 000001b2...] moov atom not found": the bracket names ffmpeg's part, not the problem
        let first = said.lines().next().unwrap_or("").trim();
        let first = first.strip_prefix('[').and_then(|r| r.split_once("] ")).map_or(first, |(_, why)| why);
        return Err(if first.is_empty() { format!("no frames decoded from {}", video.display()) } else { format!("ffmpeg cannot read {}: {first}", video.display()) });
    }
    Ok(n)
}

/// Write `img` to `path` unless the file there already holds the same pixels: a clip extracted again keeps
/// its frame files, so what was made from them is not out of date (as `pixel` keeps its frames).
fn write_kept(path: &Path, img: &Img) -> Result<(), String> {
    if path.exists() && Img::read(path).is_ok_and(|old| old == *img) {
        return Ok(());
    }
    img.write(path)
}

fn plain(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '\0'])
}

/// The `extract` stage: copy the clip to `03_actions/<facing>/<action>/raw.<ext>`, write each of its frames as
/// `extracted/00000.png`..., the report, and the contact sheet. Arguments: `video`, `facing`, `action`.
pub fn extract(job: &Job, args: &Map<String, Value>) -> Result<Value, Failed> {
    // Python's `need`: a key that is absent, null, empty or false is missing
    let missing: Vec<String> = ["video", "facing", "action"].iter()
        .filter(|k| args.get(**k).is_none_or(|v| v.is_null() || v == "" || v == false || v == 0))
        .map(|k| format!("'{k}'")).collect();
    if !missing.is_empty() {
        return Err(Failed::for_good(format!("missing args [{}]", missing.join(", "))));
    }
    let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
    let (src, facing, action) = (PathBuf::from(text("video")), text("facing"), text("action"));
    if !plain(&facing) || !plain(&action) {
        return Err(Failed::for_good("Facing and action must each be a single name."));
    }
    let io = |e: std::io::Error, what: &Path| Failed::this_time(format!("{}: {e}", what.display()));
    let d = job.root.join("03_actions").join(&facing).join(&action);
    std::fs::create_dir_all(&d).map_err(|e| io(e, &d))?;
    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    let raw = d.join(format!("raw{ext}"));
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if canon(&src) != canon(&raw) {
        std::fs::copy(&src, &raw).map_err(|e| Failed::for_good(format!("cannot copy the clip {}: {e}", src.display())))?;
    }
    let digest = hex_sha256(&raw).ok_or_else(|| Failed::this_time(format!("cannot read {}", raw.display())))?;
    let extracted = d.join("extracted");
    std::fs::create_dir_all(&extracted).map_err(|e| io(e, &extracted))?;
    let report_path = extracted.join("extraction_report.json");
    let raw_name = raw.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    write::replace(&report_path, &dumps(&json!({"clip_source": {"name": raw_name, "incomplete": true}}), None)).map_err(Failed::this_time)?;

    let mut size = None;
    let mut i = 0usize;
    let n = frames(&raw, |img| {
        size = Some([img.w, img.h]);
        let path = extracted.join(format!("{i:05}.png"));
        i += 1;
        write_kept(&path, &img)
    }).map_err(Failed::for_good)?;
    if hex_sha256(&raw).as_deref() != Some(digest.as_str()) {
        return Err(Failed::this_time("The saved clip changed during extraction. Re-process frames again."));
    }
    // a shorter clip than last time leaves the old tail behind
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&extracted).map_err(|e| io(e, &extracted))?.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "png")).collect();
    paths.retain(|p| {
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let old = stem.len() >= 5 && stem.chars().all(|c| c.is_ascii_digit()) && stem.parse::<usize>().is_ok_and(|k| k >= n);
        !(old && std::fs::remove_file(p).is_ok())
    });
    paths.sort();
    let loaded: Vec<Img> = paths.iter().map(|p| Img::read(p)).collect::<Result<_, _>>().map_err(Failed::for_good)?;
    let (frozen, diff) = is_frozen(&loaded, 1.5);
    let fps = fps(&raw);
    let report = json!({
        "source": raw.display().to_string(), "source_size": size, "fps": fps, "frame_count": n,
        "duration_s": if fps != 0.0 { Some(n as f64 / fps) } else { None },
        "frozen": frozen, "mean_frame_diff": sw_pixel::np::py_round(diff, 3),
        "clip_source": {"name": raw_name, "sha256": digest},
    });
    contact_sheet(&loaded).write(&d.join("contact_sheet.png")).map_err(Failed::this_time)?;
    write::replace(&report_path, &dumps(&report, Some(2))).map_err(Failed::this_time)?;
    write::mutate(&job.root, |meta| {
        if let Some(inputs) = meta.get_mut("inputs").and_then(Value::as_object_mut) {
            inputs.insert("facing".into(), json!(facing));
            inputs.insert("action".into(), json!(action));
        }
    }).map_err(Failed::this_time)?;
    let rel = raw.strip_prefix(&job.root).unwrap_or(&raw).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>()
        .join(std::path::MAIN_SEPARATOR_STR);
    write::log_provenance(&job.root, &rel, Map::from_iter([("source".to_string(), json!(src.display().to_string()))])).map_err(Failed::this_time)?;
    write::set_stage(&job.root, &format!("extract:{facing}/{action}"), if frozen { "warn" } else { "done" },
                     Map::from_iter([("frames".to_string(), json!(n)), ("frozen".to_string(), json!(frozen))])).map_err(Failed::this_time)?;
    Ok(report)
}
