"""Golden for the Rust `pixelize` stage: made-up jobs run through Python's `stages.pixel`.

Writes rust/crates/sw-gen/tests/golden/pixelize/: one folder per case holding the job as it is before the
stage (job.json with "<BASE>" where a variant names its base job's folder), and pixelize.json with what
Python wrote: every 04_pixel file (JSON as text, indices.npy as a sha256 of its bytes, PNGs as a sha256 of
their RGBA pixels), palette.json, the stage entry and the provenance; or the error.

Run from the repo root: .venv/Scripts/python rust/parity/make_pixelize_golden.py
"""
from __future__ import annotations

import hashlib
import json
import shutil
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from spritewaffle.core import stages  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import GameProfile  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/pixelize"
GREEN = (0, 255, 0)
SKIN, TUNIC, BOOTS, HAIR, STEEL = (222, 160, 128), (150, 40, 50), (60, 40, 30), (240, 210, 90), (190, 200, 210)


def figure(t: int, size=100, cape=None, sword=0, shield=False) -> Image.Image:
    """A small walker on green: head, tunic, legs that swing with t, optionally a cape, a sword, a low shield."""
    im = Image.new("RGB", (size, size), GREEN)
    d = ImageDraw.Draw(im)
    cx, swing = size // 2, [0, 4, 7, 4, 0, -4, -7, -4][t % 8]
    if cape:
        d.polygon([(cx - 6, 30), (cx + 6, 30), (cx + 16, 74), (cx - 16, 74)], fill=cape)
    d.ellipse([cx - 8, 12, cx + 8, 28], fill=SKIN)
    d.rectangle([cx - 8, 10, cx + 8, 16], fill=HAIR)
    d.rectangle([cx - 10, 29, cx + 10, 58], fill=TUNIC)
    d.rectangle([cx - 5, 34, cx + 5, 40], fill=(200, 160, 40))
    d.line([(cx - 4, 58), (cx - 4 + swing, 88)], fill=BOOTS, width=6)
    d.line([(cx + 4, 58), (cx + 4 - swing, 88)], fill=BOOTS, width=6)
    if shield:                                                     # low: inside a wider feet band only
        d.rectangle([cx + 9, 72, cx + 22, 78], fill=STEEL)
    if sword:
        d.rectangle([cx + 10, 40 + t % 3, cx + 10 + sword, 44 + t % 3], fill=STEEL)
    return im


def job_json(character: str, job_id: str, inputs: dict) -> dict:
    return {"character": character, "job_id": job_id, "inputs": {"asset_type": "character", "description": "a walker", **inputs},
            "stages": {}, "provenance": []}


def write_clip(d: Path, n: int, sets: dict, loop: bool, raw: bytes | None, **look):
    ext = d / "extracted"
    ext.mkdir(parents=True)
    for i in range(n):
        figure(i, **look).save(ext / f"{i:05d}.png")
    (d / "selection_report.json").write_text(json.dumps({
        "loop": loop, "sets": {k: [{"out": o, "source": s, "reason": "made up"} for o, s in enumerate(v)] for k, v in sets.items()}}, indent=2))
    if raw is not None:
        (d / "raw.mp4").write_bytes(raw)
        (ext / "extraction_report.json").write_text(json.dumps({"clip_source": {"name": "raw.mp4", "sha256": hashlib.sha256(raw).hexdigest()}}))


TINY = {"name": "tiny", "cell_size": 32, "sprite_height_px": 24, "outline": "dark_1px", "despill": "edge", "pixel_size": 3,
        "palette": ["#101010", "#de9f80", "#962832", "#f0d25a", "#3c281e", "#bec8d2", "#c8a028"]}


def make_cases(root: Path) -> list[dict]:
    """Build each case's job tree under root/<case>/; give the cases."""
    cases = []

    def case(name, profile=None, args=None, **extra):
        cases.append({"name": name, "profile": profile, "args": {"facing": "E", "action": "walk", **(args or {})}, **extra})
        return root / name

    # no stills: fit 16 colours on the clip and lock them as the job palette
    j = case("fit") / "hero" / "fit"
    write_clip(j / "03_actions/E/walk", 8, {"4": [0, 2, 4, 6], "8": list(range(8))}, True, b"the clip")
    (j / "job.json").write_text(json.dumps(job_json("hero", "fit", {}), indent=2))

    # anchor + a facing: the palette comes from the stills; the facing has no green, so gaps are keyed
    j = case("stills") / "hero" / "stills"
    write_clip(j / "03_actions/E/walk", 8, {"4": [1, 3, 5, 7]}, True, None, shield=True)
    (j / "01_anchor").mkdir(parents=True)
    figure(0).save(j / "01_anchor/anchor.png")
    (j / "02_facings").mkdir(parents=True)
    figure(2).save(j / "02_facings/E.png")
    (j / "job.json").write_text(json.dumps(job_json("hero", "stills", {}), indent=2))

    # a locked profile palette, dark outline, manual grid, a 32 px cell the sword does not fit
    j = case("locked", profile=TINY) / "hero" / "locked"
    write_clip(j / "03_actions/E/walk", 6, {"6": list(range(6))}, False, None, sword=34)
    (j / "job.json").write_text(json.dumps(job_json("hero", "locked", {"profile": "tiny"}), indent=2))

    # the task asks for 5 colours: the job palette that exists is neither used nor changed
    j = case("override", args={"palette": 5}) / "hero" / "override"
    write_clip(j / "03_actions/E/walk", 4, {"4": [0, 1, 2, 3]}, True, None)
    (j / "04_pixel").mkdir(parents=True)
    (j / "04_pixel/palette.json").write_text(json.dumps({"colours": ["#000000", "#ffffff"], "source": "set by hand"}, indent=2))
    (j / "job.json").write_text(json.dumps(job_json("hero", "override", {}), indent=2))

    # the project palette captured with the job
    j = case("project") / "hero" / "project"
    write_clip(j / "03_actions/E/walk", 4, {"4": [0, 1, 2, 3]}, True, None)
    (j / "job.json").write_text(json.dumps(job_json("hero", "project", {"project_palette": ["#DE9F80", "#962832", "#F0D25A", "#3c281e", "#c8a028", "#000000", "#de9f80"]}), indent=2))

    # a variant: the base's colours from its stills, plus what is new; its own facing has a green cape
    c = case("variant", base="hero/base")
    b = c / "hero" / "base"
    (b / "01_anchor").mkdir(parents=True)
    figure(0).save(b / "01_anchor/anchor.png")
    (b / "02_facings").mkdir(parents=True)
    figure(1).save(b / "02_facings/S.png")
    (b / "job.json").write_text(json.dumps(job_json("hero", "base", {}), indent=2))
    j = c / "hero" / "cape"
    write_clip(j / "03_actions/E/walk", 6, {"6": list(range(6))}, True, None, cape=(40, 140, 60))
    (j / "01_anchor").mkdir(parents=True)
    figure(0, cape=(40, 140, 60)).save(j / "01_anchor/anchor.png")
    (j / "02_facings").mkdir(parents=True)
    figure(2, cape=(40, 140, 60)).save(j / "02_facings/E.png")
    (j / "job.json").write_text(json.dumps(job_json("hero", "cape", {"base_job": "<BASE>"}), indent=2))

    # a file sits where a set's folder goes: the run stops half way, its report says so
    j = case("blocked", any_error=True) / "hero" / "blocked"
    write_clip(j / "03_actions/E/walk", 4, {"2": [0, 2], "4": [0, 1, 2, 3]}, True, None)
    (j / "04_pixel/E/walk").mkdir(parents=True)
    (j / "04_pixel/E/walk/4f").write_text("in the way")
    (j / "job.json").write_text(json.dumps(job_json("hero", "blocked", {}), indent=2))

    # the saved clip changed after its frames were decoded
    j = case("changed") / "hero" / "changed"
    write_clip(j / "03_actions/E/walk", 4, {"4": [0, 1, 2, 3]}, True, b"the clip")
    (j / "03_actions/E/walk/raw.mp4").write_bytes(b"another clip")
    (j / "job.json").write_text(json.dumps(job_json("hero", "changed", {}), indent=2))

    # painted: no palette, grown (cubic) to 4x the sprite height in a 4x cell; a pixel run's indices.npy goes
    j = case("painted") / "hero" / "painted"
    write_clip(j / "03_actions/E/walk", 6, {"3": [0, 2, 4], "6": list(range(6))}, True, b"the clip", cape=(40, 140, 60))
    (j / "02_facings").mkdir(parents=True)
    figure(2).save(j / "02_facings/E.png")
    (j / "04_pixel/E/walk/3f").mkdir(parents=True)
    (j / "04_pixel/E/walk/3f/indices.npy").write_bytes(b"from a pixel run")
    (j / "job.json").write_text(json.dumps(job_json("hero", "painted", {"style": "painted"}), indent=2))

    # comic on a small profile: shrunk (area); the sword does not fit the 4x cell
    small = {"name": "tiny", "cell_size": 18, "sprite_height_px": 16, "despill": "all"}
    j = case("comic_small", profile=small) / "hero" / "comic"
    write_clip(j / "03_actions/E/walk", 4, {"4": [0, 1, 2, 3]}, False, None, sword=40)
    (j / "job.json").write_text(json.dumps(job_json("hero", "comic", {"style": "comic", "profile": "tiny"}), indent=2))

    # anime on a profile that despills only the edges: the green cape keeps its green inside
    edge = {"name": "tiny", "cell_size": 40, "sprite_height_px": 30, "despill": "edge"}
    j = case("anime_edge", profile=edge) / "hero" / "edge"
    write_clip(j / "03_actions/E/walk", 3, {"3": [0, 1, 2]}, True, None, cape=(40, 140, 60))
    (j / "job.json").write_text(json.dumps(job_json("hero", "edge", {"style": "anime", "profile": "tiny"}), indent=2))

    # a style this version does not know
    j = case("unknown_style") / "hero" / "oil"
    write_clip(j / "03_actions/E/walk", 2, {"2": [0, 1]}, True, None)
    (j / "job.json").write_text(json.dumps(job_json("hero", "oil", {"style": "oil"}), indent=2))

    # anime, but nothing is left after the key
    j = case("anime_empty") / "hero" / "empty"
    write_clip(j / "03_actions/E/walk", 2, {"2": [0, 1]}, True, None)
    for p in (j / "03_actions/E/walk/extracted").glob("*.png"):
        Image.new("RGB", (100, 100), GREEN).save(p)
    (j / "job.json").write_text(json.dumps(job_json("hero", "empty", {"style": "anime"}), indent=2))
    return cases


def pixels(path: Path) -> str:
    with Image.open(path) as im:
        a = np.array(im.convert("RGBA"))
    return hashlib.sha256(np.array(a.shape, np.int64).tobytes() + a.tobytes()).hexdigest()


def outputs(root: Path) -> dict:
    out = {}
    for p in sorted(root.rglob("*")):
        if p.is_dir():
            continue
        rel = p.relative_to(root).as_posix()
        if p.suffix == ".json":
            out[rel] = p.read_text(encoding="utf-8")
        elif p.suffix == ".png":
            out[rel] = "pixels " + pixels(p)
        else:
            out[rel] = "bytes " + hashlib.sha256(p.read_bytes()).hexdigest()
    return out


def run(case: dict, tree: Path) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        jobs = Path(tmp) / "jobs"
        shutil.copytree(tree, jobs)
        name = next(p for p in (jobs / "hero").iterdir() if p.name != "base")
        meta = json.loads((name / "job.json").read_text())
        if meta["inputs"].get("base_job") == "<BASE>":
            meta["inputs"]["base_job"] = str(jobs / "hero" / "base")
            (name / "job.json").write_text(json.dumps(meta, indent=2))
        job = Job.open(name)
        prof = GameProfile(**case["profile"]) if case["profile"] else GameProfile(name="default")
        a = case["args"]
        try:
            stages.pixel(job, prof, a["facing"], a["action"], palette=a.get("palette"))
        except Exception as e:
            return {"error": str(e), "files": outputs(name / "04_pixel") if (name / "04_pixel").exists() else {}}
        meta = Job.open(name).read_meta()
        entry = dict(meta["stages"][f"pixelize:E/walk"])
        entry.pop("time")
        return {"files": outputs(name / "04_pixel"), "stage": entry, "provenance": meta["provenance"]}


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    cases = make_cases(OUT)
    for c in cases:
        c.update(run(c, OUT / c["name"]))
        print(c["name"], c.get("error") or f"{len(c['files'])} files, {c['stage'].get('palette_size')} colours, grid {c['stage'].get('grid')}")
    (OUT / "pixelize.json").write_text(json.dumps(cases, indent=1), encoding="utf-8")
    print(OUT, round(sum(p.stat().st_size for p in OUT.rglob('*') if p.is_file()) / 1024), "KB")
