"""Golden for the Rust `extract` stage: made-up clips extracted by Python's `stages.extract` (OpenCV).

The clips are made here with the ffmpeg program (lavfi test patterns), small, in the formats a person may
bring: H.264 tagged BT.709 and untagged (29.97 fps), full range, variable frame rate, VP9 at an odd size, a GIF, a rotated clip,
a still clip (frozen), a larger clip whose contact sheet shrinks, a second shorter clip over a longer one, and
two refusals (not a video, no such file). Not here: 10-bit clips (ffmpeg 8 and OpenCV's ffmpeg differ by up to
4 levels; see DECISIONS 2026-12-12).

Writes rust/crates/sw-gen/tests/golden/extract/: clips/, per case the job before extract (base folder `assets`)
and extract.json with Python's result or error and a description of 03_actions/<facing>/<action>:
PNGs by their pixels (the contact sheet with its label boxes blacked out: Pillow draws the numbers with its own
font), the raw clip by its bytes, JSON as parsed (`source` made relative to the job).

Run from the repo root: .venv/Scripts/python rust/parity/make_extract_golden.py
"""
from __future__ import annotations

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import job_json  # noqa: E402
from spritewaffle.core import stages  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/extract"


def ff(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, args)], check=True)


def make_clips(d: Path):
    d.mkdir(parents=True)
    src = lambda s, r, extra="": ["-f", "lavfi", "-i", f"testsrc2=s={s}:r={r}{extra}"]
    ff(*src("64x48", 12), "-frames:v", 10, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-color_range", "tv",
       "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", d / "tagged709.mp4")
    ff(*src("64x48", "30000/1001"), "-frames:v", 9, "-c:v", "libx264", "-pix_fmt", "yuv420p", d / "untagged.mp4")
    ff(*src("64x48", 10), "-frames:v", 6, "-c:v", "libx264", "-pix_fmt", "yuvj420p", d / "fullrange.mp4")
    ff(*src("66x50", 15), "-frames:v", 7, "-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", d / "vp9.webm")
    ff(*src("64x48", 10), "-frames:v", 5, d / "anim.GIF")
    ff("-display_rotation:v", 90, "-i", d / "tagged709.mp4", "-c", "copy", d / "rotated.mp4")
    ff("-f", "lavfi", "-i", "color=c=0x00ff00:s=64x48:r=12", "-frames:v", 8, "-c:v", "libx264", "-pix_fmt", "yuv420p", d / "still.mp4")
    ff(*src("300x200", 24), "-frames:v", 19, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", 30, d / "large.mp4")
    # variable frame rate (as phones record): a pause after frame 5; OpenCV gives 10 frames at the average 7.5 fps
    ff(*src("64x48", 12), "-frames:v", 10, "-vf", "setpts='(N+if(gte(N\\,5)\\,6\\,0))/12/TB'", "-fps_mode", "vfr",
       "-c:v", "libx264", "-pix_fmt", "yuv420p", d / "vfr.mp4")
    (d / "notavideo.mp4").write_bytes(b"this is not a video\n" * 20)


def masked_digest(path: Path, boxes) -> str:
    with Image.open(path) as im:
        a = np.array(im.convert("RGB"))
    for x0, y0, x1, y1 in boxes:
        a[y0:y1 + 1, x0:x1 + 1] = 0
    return hashlib.sha256(np.array(a.shape, np.int64).tobytes() + a.tobytes()).hexdigest()


def label_boxes(n, cols=8, cell=128):
    return [((i % cols) * cell, (i // cols) * cell, (i % cols) * cell + 8 * len(str(i)) + 4, (i // cols) * cell + 14) for i in range(n)]


def describe(action_dir: Path, job_root: Path) -> dict:
    out = {}
    n = len(list((action_dir / "extracted").glob("*.png"))) if (action_dir / "extracted").exists() else 0
    for p in sorted(action_dir.rglob("*"), key=lambda p: p.as_posix()):
        if p.is_dir():
            continue
        rel = p.relative_to(action_dir).as_posix()
        if p.name == "contact_sheet.png":
            out[rel] = "sheet " + masked_digest(p, label_boxes(n))
        elif p.suffix == ".png":
            out[rel] = "pixels " + masked_digest(p, [])
        elif p.suffix == ".json":
            data = json.loads(p.read_text(encoding="utf-8"))
            if "source" in data:
                data["source"] = Path(data["source"]).relative_to(job_root).as_posix()
            out[rel] = data
        else:
            out[rel] = "bytes " + hashlib.sha256(p.read_bytes()).hexdigest()
    return out


def job(base: Path, name: str) -> Path:
    j = base / "hero" / name
    j.mkdir(parents=True)
    (j / "job.json").write_text(json.dumps(job_json("hero", name, {}), indent=2))
    return j


# (case, clip, facing, action); "again" first extracts large.mp4, then the shorter tagged709.mp4 over it
CASES = [("tagged709", "tagged709.mp4", "E", "walk"), ("untagged", "untagged.mp4", "S", "run"),
         ("fullrange", "fullrange.mp4", "E", "walk"), ("vp9", "vp9.webm", "E", "walk"), ("gif", "anim.GIF", "N", "idle"),
         ("rotated", "rotated.mp4", "E", "walk"), ("still", "still.mp4", "E", "idle"), ("large", "large.mp4", "E", "attack"), ("vfr", "vfr.mp4", "W", "walk"),
         ("again", "tagged709.mp4", "E", "walk"), ("notavideo", "notavideo.mp4", "E", "walk"), ("missing", "nothere.mp4", "E", "walk")]


def run(case, clip, facing, action, tree: Path, clips: Path) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "assets"
        shutil.copytree(tree, base)
        root = base / "hero" / case
        j = Job.open(root)
        result = {"job": f"hero/{case}", "clip": clip, "args": {"facing": facing, "action": action}}
        try:
            rep = stages.extract(j, clips / clip, facing, action)
        except Exception as e:
            result["error"] = f"{type(e).__name__}: {e}"
        else:
            rep = dict(rep)
            rep["source"] = Path(rep["source"]).relative_to(root).as_posix()
            result["result"] = rep
        meta = j.read_meta()
        stage = meta["stages"].get(f"extract:{facing}/{action}")
        if stage:
            stage = {k: v for k, v in stage.items() if k != "time"}
        result["stage"] = stage
        result["inputs"] = {k: meta["inputs"].get(k) for k in ("facing", "action")}
        result["provenance"] = [{**p, "source": Path(p["source"]).name} for p in meta["provenance"]]
        d = root / "03_actions" / facing / action
        result["files"] = describe(d, root) if d.exists() else {}
        return result


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    make_clips(OUT / "clips")
    cases = []
    for case, clip, facing, action in CASES:
        tree = OUT / case / "assets"
        root = job(tree, case)
        if case == "again":
            stages.extract(Job.open(root), OUT / "clips" / "large.mp4", facing, action)
        c = {"name": case, **run(case, clip, facing, action, tree, OUT / "clips")}
        cases.append(c)
        print(case, c.get("error") or f"{c['result']['frame_count']} frames, fps {c['result']['fps']}, frozen {c['result']['frozen']}, diff {c['result']['mean_frame_diff']}")
    (OUT / "extract.json").write_text(json.dumps(cases, indent=1), encoding="utf-8")
    print(OUT, round(sum(p.stat().st_size for p in OUT.rglob('*') if p.is_file()) / 1024), "KB")
