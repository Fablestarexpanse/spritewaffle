"""Golden for the Rust manifest (core/manifest.py `build` + `write`): made-up jobs, Python's manifest.json.

Each case is a jobs folder (named assets: the repo ignores jobs/) with one job as it is before the manifest is built, and manifest.json holds what
Python's `manifest.write` wrote plus every footpoints.json cache it left. Writes
rust/crates/sw-gen/tests/golden/manifest/.

Run from the repo root: .venv/Scripts/python rust/parity/make_manifest_golden.py
"""
from __future__ import annotations

import io
import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/manifest"
HOME = Path(tempfile.mkdtemp())
(HOME / "profiles").mkdir()
os.environ["SPRITEWAFFLE_HOME"] = str(HOME)
TINY = {"name": "tiny", "cell_size": 32, "sprite_height_px": 24, "outline": "dark_1px", "despill": "edge", "directions": 4,
        "fps_per_action": {"walk": 9}}
(HOME / "profiles/tiny.json").write_text(json.dumps(TINY))

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import job_json, write_clip  # noqa: E402
from spritewaffle.core import alignment, camera, manifest, stages, timeline  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import GameProfile  # noqa: E402

PROFILE = GameProfile(name="default")


def png_bytes(a: np.ndarray) -> bytes:
    buf = io.BytesIO()
    Image.fromarray(a).save(buf, format="PNG")
    return buf.getvalue()


def new_job(jobs: Path, name: str, **inputs) -> Path:
    j = jobs / "hero" / name
    j.mkdir(parents=True)
    (j / "job.json").write_text(json.dumps(job_json("hero", name, inputs), indent=2))
    return j


def pixelize(j: Path, facing: str, action: str, sets=None, loop=True, n=8):
    write_clip(j / "03_actions" / facing / action, n, sets or {"4": [0, 2, 4, 6], "8": list(range(8))}, loop, None)
    stages.pixel(Job.open(j), PROFILE, facing, action)


def figure(colour=(200, 60, 40, 255), size=64, x=24):
    a = np.zeros((size, size, 4), np.uint8)
    a[10:60, x:x + 16] = colour
    return a


def full(jobs: Path):
    j = new_job(jobs, "full", style_guide="ink", project_palette=["#112233", "#445566"], base_job="C:/jobs/hero/base",
                mirror_policy="custom", mirror_map={"1": 7})
    (jobs / "project.json").write_text(json.dumps({"id": "proj-x", "camera": {"camera_elevation_degrees": 30.0}}))
    pixelize(j, "E", "walk")
    job = Job.open(j)
    stages.mirror_action(job, PROFILE, "W", "walk")
    pixelize(j, "N", "idle", sets={"10": [0, 0, 1, 1, 2, 2, 3, 3, 4, 5], "6": [0, 1, 2, 3, 4, 5]}, n=6)
    for lab in ("S", "E", "W", "N"):
        Image.fromarray(figure()).save((j / "02_facings").mkdir(exist_ok=True) or j / "02_facings" / f"{lab}.png")
    (j / "02_facings/facings_report.json").write_text(json.dumps({"mirrored": {"W": {"from": "NE"}, "SW": {}}}))
    meta = json.loads((j / "job.json").read_text())
    meta["stages"]["facings"] = {"status": "approved", "mirrored": ["NW", "W"]}
    (j / "job.json").write_text(json.dumps(meta, indent=2))
    sel = j / "03_actions/E/walk/selected_8f"
    sel.mkdir()
    for i in range(5):
        Image.fromarray(figure()).save(sel / f"{i:03d}.png")
    sd = j / "04_pixel/E/walk/8f"
    Image.fromarray(figure(size=64)).resize((64, 64)).save(sd / "frames/000_depth.png")
    Image.fromarray(figure(size=64)).save(sd / "frames/002_shadow.png")
    up = lambda name, op, value=None: timeline.update(j, sd, name, op, value)
    up("002.png", "duplicate")
    up("006.png", "move", 1)
    up("005.png", "remove")
    up("001.png", "duration", 150)
    c = np.array(Image.open(sd / "frames/003.png").convert("RGBA"))
    c[c[..., 3] > 0] = c[c[..., 3] > 0][::-1]
    up("003.png", "replace", png_bytes(c))
    up("000.png", "insert", png_bytes(np.array(Image.open(sd / "frames/007.png").convert("RGBA"))))
    up("002.png", "pose", ["contact"])
    up(None, "playback", {"mode": "once", "start_frame": "001.png", "end_frame": "007.png"})
    up(None, "save_tag", {"name": "step°", "start_frame": "000.png", "end_frame": "004.png", "loop": True})
    w4 = j / "04_pixel/W/walk/4f"
    timeline.update(j, w4, "001.png", "insert_blank")
    for p in (j / "edits/animations/W/walk/4f").rglob("replacements/*.png"):
        p.unlink()
    up4 = lambda name, op, value=None: timeline.update(j, j / "04_pixel/E/walk/4f", name, op, value)
    up4("001.png", "pose", ["passing"])                                         # poses only, not reordered
    w8 = j / "04_pixel/W/walk/8f"
    timeline.update(j, w8, "002.png", "insert", png_bytes(np.array(Image.open(w8 / "frames/005.png").convert("RGBA"))))
    shutil.rmtree(j / "03_actions/N/idle/extracted")
    (j / "03_actions/N/idle/selection_report.json").unlink()                   # idle without a report: loops
    for facing, action in (("S", "wave"), ("22.5", "walk")):                   # wave: no report, does not loop
        d = j / "04_pixel" / facing / action / "3f"
        (d / "frames").mkdir(parents=True)
        for i in range(3):
            Image.fromarray(figure(x=20 + i)).save(d / "frames" / f"{i:03d}.png")
        (d.parent / "pixel_report.json").write_text(json.dumps({"style": "painted", "grid": None, "palette": [], "cell": 64, "sets": {"3": {}}}))
    timeline.update(j, j / "04_pixel/S/wave/3f", None, "playback", {"mode": "source", "start_frame": "000.png", "end_frame": "001.png"})
    d = j / "04_pixel/E/Zoom/3f"                                               # Python sorts Zoom after walk (case folded)
    (d / "frames").mkdir(parents=True)
    for i in range(3):
        Image.fromarray(figure(x=20 + i)).save(d / "frames" / f"{i:03d}.png")
    (d.parent / "pixel_report.json").write_text(json.dumps({"style": "pixel", "grid": 2, "palette": ["#aa0000"], "cell": 48, "sets": {"3": {}}}))
    # last: timeline.update rebuilds the manifest, which would measure these again
    # Python's manifest caches foot points in frames/footpoints.json (not the pixel stage's footpoints.json)
    (j / "04_pixel/E/walk/4f/frames/footpoints.json").write_text("[[1.0, 2.0], [3.0, 4.0], [5.0, 6.0], [7.0, 8.0]]")  # used as is
    (j / "04_pixel/N/idle/6f/frames/footpoints.json").write_text("[[1.0, 2.0]]")    # wrong length: measured again


def aligned(jobs: Path):
    j = new_job(jobs, "aligned", align_feet=True, camera={"canvas_border_px": 3})
    pixelize(j, "E", "walk")
    pixelize(j, "N", "walk", sets={"4": [0, 2, 4, 6]})
    job = Job.open(j)
    for n in ("4f", "8f"):
        alignment.rebuild(job, PROFILE, j / "04_pixel/E/walk" / n, 3)
    c = np.array(Image.open(j / "04_pixel/E/walk/4f/frames/002.png").convert("RGBA"))
    timeline.update(j, j / "04_pixel/E/walk/4f", "002.png", "replace", png_bytes(c[:, ::-1].copy()))
    Image.fromarray(figure()).save(j / "04_pixel/E/walk/8f/frames/001.png")    # stale now
    (j / "04_pixel/N/walk/4f/.alignment.receipt").write_text(json.dumps({"version": 1, "incomplete": True, "outputs": {}}))


def views16(jobs: Path):
    j = new_job(jobs, "views16", view_count=16, profile="tiny", style="painted")
    pixelize(j, "S", "walk", sets={"4": [0, 2, 4, 6]})
    v = j / "02_facings/views"
    v.mkdir(parents=True)
    for y in ("22.5", "337.5"):
        Image.fromarray(figure()).save(v / f"{y}.png")
    (v / "views_report.json").write_text(json.dumps({"views": {"22.5": {"mirrored_from": 337.5}, "337.5": {}}}))


def four(jobs: Path):
    """A 4-direction profile: SE (315) and NE (225) fall half way between views."""
    j = new_job(jobs, "four", profile="tiny")
    pixelize(j, "SE", "walk", sets={"4": [0, 2, 4, 6]})
    pixelize(j, "NE", "walk", sets={"4": [0, 2, 4, 6]})


def item(jobs: Path):
    new_job(jobs, "item", asset_type="item", profile="nope")


def tiles(jobs: Path):
    j = new_job(jobs, "tiles", asset_type="tileset", view_count="7")
    (j / "01_tileset").mkdir()
    (j / "01_tileset/tileset.json").write_text("{}")


def effect(jobs: Path):
    new_job(jobs, "effect", asset_type="effect")


CASES = [("full", full), ("aligned", aligned), ("views16", views16), ("four", four), ("item", item), ("tiles", tiles), ("effect", effect)]


def footpoints(root: Path) -> dict:
    return {p.relative_to(root).as_posix(): p.read_text(encoding="utf-8") for p in sorted(root.rglob("footpoints.json"))}


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    (OUT / "profiles").mkdir()
    (OUT / "profiles/tiny.json").write_text(json.dumps(TINY))
    cases = []
    for name, make in CASES:
        tree = OUT / name
        make(tree / "assets")
        for p in list(tree.rglob("*")):
            if p.is_file() and (p.name in ("preview_4x.png", "indices.npy", "manifest.json") or "extracted" in p.parts
                                or p.name.endswith(".lock")):
                p.unlink()
        root = next((tree / "assets/hero").iterdir())
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp) / "assets"
            shutil.copytree(tree / "assets", run)
            job = Job.open(run / "hero" / root.name)
            case = {"name": name}
            try:
                manifest.write(job)
                case["manifest"] = (job.root / "manifest.json").read_text(encoding="utf-8")
            except Exception as e:  # noqa: BLE001
                case["error"] = f"{type(e).__name__}: {e}"
            case["footpoints"] = footpoints(job.root)
        cases.append(case)
        print(name, case.get("error") or f"{len(case['manifest'])} chars, {len(case['footpoints'])} footpoint caches")
    (OUT / "manifest.json").write_text(json.dumps(cases, indent=1), encoding="utf-8")
    print(OUT, round(sum(p.stat().st_size for p in OUT.rglob('*') if p.is_file()) / 1024), "KB")
