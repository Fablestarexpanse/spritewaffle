"""Golden for the Rust `qa` stage: made-up jobs run through Python's `stages.qa`.

Each case is a job pixelized by Python (or a hand-made set that trips every check), with timeline edits
made through Python's own `timeline.update`. Writes rust/crates/sw-gen/tests/golden/qa/: per case the job
as it is before qa, and qa.json with Python's 05_qa files (text), the stage entry, or the error.

Run from the repo root: .venv/Scripts/python rust/parity/make_qa_golden.py
"""
from __future__ import annotations

import io
import json
import shutil
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import job_json, write_clip  # noqa: E402
from spritewaffle.core import stages, timeline  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import GameProfile  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/qa"
PROFILE = GameProfile(name="default")


def pixelized(root: Path, name: str, n=8, sets=None, loop=True) -> Job:
    j = root / "hero" / name
    write_clip(j / "03_actions/E/walk", n, sets or {"4": [0, 2, 4, 6], "8": list(range(8))}, loop, None)
    (j / "job.json").write_text(json.dumps(job_json("hero", name, {}), indent=2))
    job = Job.open(j)
    stages.pixel(job, PROFILE, "E", "walk")
    return job


def png_bytes(a: np.ndarray) -> bytes:
    buf = io.BytesIO()
    Image.fromarray(a).save(buf, format="PNG")
    return buf.getvalue()


def cell(job: Job, s: str, f: str) -> np.ndarray:
    return np.array(Image.open(job.root / "04_pixel/E/walk" / s / "frames" / f).convert("RGBA"))


def edited(root: Path):
    job = pixelized(root, "edited")
    sd = job.root / "04_pixel/E/walk/8f"
    up = lambda name, op, value=None: timeline.update(job.root, sd, name, op, value)
    up("002.png", "duplicate")                                     # copy-1 after 002
    up("006.png", "move", 1)
    up("005.png", "remove")
    up("001.png", "duration", 150)
    c = cell(job, "8f", "003.png"); c[c[..., 3] > 0] = c[c[..., 3] > 0][::-1]
    up("003.png", "replace", png_bytes(c))
    up("000.png", "insert", png_bytes(cell(job, "8f", "007.png")))
    up("002.png", "pose", ["contact"])
    up(None, "playback", {"mode": "loop", "start_frame": "001.png", "end_frame": "007.png"})
    up(None, "save_tag", {"name": "it's a step", "start_frame": "000.png", "end_frame": "004.png", "loop": True})
    up(None, "save_tag", {"name": "still", "start_frame": "003.png", "end_frame": "003.png", "loop": True})
    shutil.copytree(sd, sd.parent / "16f")                         # a set left from an older run: not checked


def stale_replacement(root: Path):
    job = pixelized(root, "stale")
    sd = job.root / "04_pixel/E/walk/8f"
    c = cell(job, "8f", "003.png"); c[..., :3] = 255 - c[..., :3]
    timeline.update(job.root, sd, "003.png", "replace", png_bytes(c))
    Image.fromarray(cell(job, "8f", "004.png")).save(sd / "frames/003.png")   # the frame under it changed
    timeline.update(job.root, sd, None, "playback", {"mode": "once"})


def missing_insert(root: Path):
    job = pixelized(root, "missing")
    sd = job.root / "04_pixel/E/walk/4f"
    timeline.update(job.root, sd, "001.png", "insert_blank")
    for p in (job.root / "edits").rglob("replacements/*.png"):
        p.unlink()


def changed_insert(root: Path):
    job = pixelized(root, "changedins")
    sd = job.root / "04_pixel/E/walk/8f"
    timeline.update(job.root, sd, "001.png", "insert", png_bytes(cell(job, "8f", "005.png")))
    for p in (job.root / "edits").rglob("replacements/*.png"):
        Image.fromarray(cell(job, "8f", "006.png")).save(p)


def bad_tag(root: Path):
    job = pixelized(root, "badtag")
    sd = job.root / "04_pixel/E/walk/8f"
    timeline.update(job.root, sd, None, "save_tag", {"name": "swing's arc", "start_frame": "002.png", "end_frame": "004.png", "loop": False})
    timeline.update(job.root, sd, "004.png", "move", 0)


def unsupported(root: Path):
    job = pixelized(root, "unsupported")
    p = job.root / "edits/animations/E/walk/8f/timeline.json"
    p.parent.mkdir(parents=True)
    p.write_text(json.dumps({"version": 2, "frames": {}}))


def crafted(root: Path):
    """A hand-made set that trips every check: duplicates, an empty frame, a frame on the border, a tall
    frame, too many colours, stray pixels, a placement that differs, a loop seam; a painted second clip."""
    j = root / "hero" / "crafted"
    (j / "03_actions/E/walk").mkdir(parents=True)
    (j / "03_actions/E/walk/selection_report.json").write_text(json.dumps({"loop": True, "sets": {}}))
    (j / "job.json").write_text(json.dumps(job_json("hero", "crafted", {}), indent=2))
    rng = np.random.default_rng(3)
    base = np.zeros((32, 32, 4), np.uint8)
    base[8:28, 12:20] = (150, 40, 50, 255)
    frames = [base, base, base, base]
    empty = np.zeros_like(base)
    border = base.copy(); border[0:6, 14:18] = (20, 20, 20, 255)
    tall = np.zeros_like(base); tall[2:30, 3:9] = (150, 40, 50, 255)
    tall[5, 14] = tall[9, 20] = tall[13, 25] = tall[17, 12] = (240, 240, 240, 255)
    tall[22, 20] = tall[22, 21] = (240, 240, 240, 255)               # a pair: neither is a stray
    noisy = base.copy(); noisy[8:28, 12:20, :3] = rng.integers(0, 256, (20, 8, 3))
    frames = frames + [empty, border, tall, noisy]
    sd = j / "04_pixel/E/walk/8f"
    (sd / "frames").mkdir(parents=True)
    for i, f in enumerate(frames):
        Image.fromarray(f).save(sd / "frames" / f"{i:03d}.png")
    place = {"scale": 1.0, "crop": [0, 0, 32, 32], "paste": [0, 0], "pivot": [16.0, 31.0]}
    (sd / "placements.json").write_text(json.dumps([place] * 7 + [{**place, "paste": [1, 0]}], indent=2))
    (j / "04_pixel/E/walk/pixel_report.json").write_text(json.dumps({"palette": ["#962832", "#141414", "#f0f0f0"], "cell": 32,
        "sets": {"8": {"frames": 8, "sources": list(range(8))}}, "warnings": ["pivot: made up (a 40px profile cell would fit it: Sizes…)"]}))
    # a set that slides a pixel a frame, jumps once (a motion pop) and ends far from its start (loop seam);
    # a looping tag over all of it
    sd = j / "04_pixel/E/walk/6f"
    (sd / "frames").mkdir(parents=True)
    for i, dx in enumerate([0, 1, 2, 8, 9, 10]):
        f = np.zeros((32, 32, 4), np.uint8); f[8:28, 6 + dx:14 + dx] = (150, 40, 50, 255)
        Image.fromarray(f).save(sd / "frames" / f"{i:03d}.png")
    (sd / "placements.json").write_text(json.dumps([place] * 6))
    t = j / "edits/animations/E/walk/6f/timeline.json"
    t.parent.mkdir(parents=True)
    t.write_text(json.dumps({"version": 1, "frames": {}, "playback": {"mode": "source", "start_frame": "002.png", "end_frame": "004.png"},
                             "tags": [{"id": "t1", "name": "jump", "start_frame": "000.png", "end_frame": "005.png", "loop": True},
                                      {"id": "t2", "name": "once", "start_frame": "000.png", "end_frame": "005.png", "loop": False}]}))
    (j / "04_pixel/palette.json").write_text(json.dumps({"colours": ["#962832", "#141414"], "source": "set by hand"}))
    # a painted clip: no palette, so no colour limit
    p = j / "04_pixel/E/idle/2f"
    (p / "frames").mkdir(parents=True)
    Image.fromarray(base).save(p / "frames/000.png")
    Image.fromarray(noisy).save(p / "frames/001.png")
    (p / "placements.json").write_text(json.dumps([place, place]))
    (j / "04_pixel/E/idle/pixel_report.json").write_text(json.dumps({"style": "painted", "palette": [], "sets": {"2": {}}}))


CASES = [("plain", lambda r: pixelized(r, "plain"), "walk"), ("edited", edited, "walk"), ("stale", stale_replacement, "walk"),
         ("missing", missing_insert, "walk"), ("changedins", changed_insert, "walk"), ("badtag", bad_tag, "walk"), ("unsupported", unsupported, "walk"),
         ("crafted", crafted, "walk"), ("painted", crafted, "idle")]


def texts(root: Path) -> dict:
    return {p.relative_to(root).as_posix(): p.read_text(encoding="utf-8") for p in sorted(root.rglob("*")) if p.is_file()}


def strip(root: Path):
    """What qa does not read goes, so the golden stays small."""
    for p in list(root.rglob("*")):
        if p.is_file() and (p.name in ("preview_4x.png", "indices.npy", "footpoints.json", "manifest.json")
                            or "extracted" in p.parts or p.name.endswith(".lock")):
            p.unlink()


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    cases = []
    for name, make, action in CASES:
        tree = OUT / name
        make(tree)
        strip(tree)
        j = next((tree / "hero").iterdir())
        meta = json.loads((j / "job.json").read_text())
        meta["stages"], meta["provenance"] = {}, []
        (j / "job.json").write_text(json.dumps(meta, indent=2))
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp) / "jobs"
            shutil.copytree(tree, run)
            root = next((run / "hero").iterdir())
            case = {"name": name, "action": action}
            try:
                case["returned"] = stages.qa(Job.open(root), PROFILE, "E", action)
                entry = dict(Job.open(root).read_meta()["stages"][f"qa:E/{action}"]); entry.pop("time")
                case["stage"] = entry
            except Exception as e:
                case["error"] = str(e)
            case["files"] = texts(root / "05_qa") if (root / "05_qa").exists() else None
        cases.append(case)
        print(name, case.get("error") or case["returned"])
    (OUT / "qa.json").write_text(json.dumps(cases, indent=1), encoding="utf-8")
    print(OUT, round(sum(p.stat().st_size for p in OUT.rglob('*') if p.is_file()) / 1024), "KB")
