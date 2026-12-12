"""Golden for the Rust `mirror`, `sway` and `flow` stages: made-up jobs, run through Python's `stages.mirror_action`,
the queue's sway task (`sway.make`, then `stages.qa` and `stages.export` for each facing, as the worker does) and
`stages.flow_transfer` (a made-up library motion: a walker on green, encoded with the ffmpeg program).

Writes rust/crates/sw-gen/tests/golden/actions/: per case the job before (base folder `assets`) and actions.json
with Python's result or error, the job's stages (no times) and inputs, and every file the stage wrote or changed,
described by content: PNGs by their pixels (unseen colour zeroed), JSON as parsed, indices.npy by its values,
GIF/APNG previews and .aseprite by name only (the export golden checks those files).

Run from the repo root: .venv/Scripts/python rust/parity/make_actions_golden.py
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
from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import GREEN, figure, job_json, write_clip  # noqa: E402
from spritewaffle.core import job_palette, stages, sway  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import GameProfile  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/actions"
PROFILE = GameProfile(name="std-24", cell_size=32, sprite_height_px=24)
NO_MIRROR = GameProfile(name="no-mirror", cell_size=32, sprite_height_px=24, mirror_allowed=False)


def rgba_digest(a: np.ndarray) -> str:
    a = np.array(a, np.uint8)
    a[a[..., 3] == 0] = 0
    return hashlib.sha256(np.array(a.shape, np.int64).tobytes() + a.tobytes()).hexdigest()


def describe(root: Path) -> dict:
    out = {}
    for p in sorted(root.rglob("*"), key=lambda p: p.as_posix()):
        rel = p.relative_to(root).as_posix()
        if p.is_dir() or rel == "job.json":
            continue
        if p.suffix in (".json", ".receipt"):
            out[rel] = json.loads(p.read_text(encoding="utf-8"))
        elif p.name.endswith(("_preview.gif", "_preview.png", ".aseprite", ".lock")):
            out[rel] = "present"
        elif p.name == "contact_sheet.png":                 # its numbers are Pillow's font: the label corners are left out
            with Image.open(p) as im:
                a = np.array(im.convert("RGBA"))
            for y in range(0, a.shape[0], 128):
                for x in range(0, a.shape[1], 128):
                    a[y:y + 15, x:x + 29] = 0
            out[rel] = "sheet " + rgba_digest(a)
        elif p.suffix == ".png":
            with Image.open(p) as im:
                out[rel] = "pixels " + rgba_digest(np.array(im.convert("RGBA")))
        elif p.suffix == ".npy":
            a = np.load(p).astype(np.int64)
            out[rel] = "values " + hashlib.sha256(np.array(a.shape, np.int64).tobytes() + a.tobytes()).hexdigest()
        else:
            out[rel] = "bytes " + hashlib.sha256(p.read_bytes()).hexdigest()
    return out


def new_job(base: Path, name: str, inputs: dict | None = None, stages_: dict | None = None) -> Job:
    j = base / "hero" / name
    j.mkdir(parents=True, exist_ok=True)
    meta = job_json("hero", name, inputs or {})
    meta["stages"] = stages_ or {}
    (j / "job.json").write_text(json.dumps(meta, indent=2))
    return Job.open(j)


def pixelized(base: Path, name: str, style=None, facing="E", **look) -> Job:
    job = new_job(base, name, {"style": style} if style else {})
    write_clip(job.root / f"03_actions/{facing}/walk", 8, {"4": [0, 2, 4, 6], "8": list(range(8))}, True, b"the clip", **look)
    stages.pixel(job, PROFILE, facing, "walk")
    return job


def anchor(job: Job, **look):
    (job.root / "01_anchor").mkdir(parents=True, exist_ok=True)
    figure(0, **look).save(job.root / "01_anchor/anchor.png")


def prop(size=(60, 90), trunk=(90, 60, 30), leaves=(40, 150, 60)) -> Image.Image:
    """A small tree on green: a trunk and a lopsided crown, so the sway shows."""
    im = Image.new("RGB", size, GREEN)
    d = ImageDraw.Draw(im)
    w, h = size
    d.rectangle([w // 2 - 4, h - 34, w // 2 + 4, h - 4], fill=trunk)
    d.ellipse([w // 2 - 22, 6, w // 2 + 18, h - 30], fill=leaves)
    d.ellipse([w // 2 - 6, 14, w // 2 + 8, 30], fill=(200, 60, 60))
    return im


def faced(base: Path, name: str, facings=("S",), status="approved", style=None, inputs=None) -> Job:
    job = new_job(base, name, {"asset_type": "prop", **({"style": style} if style else {}), **(inputs or {})},
                  {"facings": {"status": status}})
    (job.root / "02_facings").mkdir(parents=True)
    for i, f in enumerate(facings):
        prop(leaves=(40 + 30 * i, 150, 60)).save(job.root / f"02_facings/{f}.png")
    return job


# ---- mirror cases: (job name, args, profile) ----

def mirror_plain(base):
    job = pixelized(base, "mplain")
    anchor(job)                                                   # symmetric: no warning
    return "mplain", {"facing": "W", "action": "walk"}, PROFILE


def mirror_asym(base):
    job = pixelized(base, "masym", sword=9)
    anchor(job, sword=12, shield=True)
    return "masym", {"facing": "W", "action": "walk"}, PROFILE


def mirror_painted(base):
    pixelized(base, "mpainted", style="painted")
    return "mpainted", {"facing": "W", "action": "walk"}, PROFILE


def mirror_source(base):
    pixelized(base, "msource", cape=(160, 30, 30))
    return "msource", {"facing": "S", "action": "walk", "source": "E"}, PROFILE


def mirror_chain(base):
    job = pixelized(base, "mchain")
    stages.mirror_action(job, PROFILE, "W", "walk")
    return "mchain", {"facing": "SW", "action": "walk", "source": "W"}, PROFILE


def mirror_again(base):
    job = pixelized(base, "magain")
    stages.mirror_action(job, PROFILE, "W", "walk")
    return "magain", {"facing": "W", "action": "walk"}, PROFILE


def mirror_cycle(base):
    job = pixelized(base, "mcycle")
    stages.mirror_action(job, PROFILE, "W", "walk")
    return "mcycle", {"facing": "E", "action": "walk", "source": "W"}, PROFILE


def mirror_no_partner(base):
    pixelized(base, "mnopartner")
    return "mnopartner", {"facing": "S", "action": "walk"}, PROFILE


def mirror_missing(base):
    new_job(base, "mmissing")
    return "mmissing", {"facing": "W", "action": "walk"}, PROFILE


def mirror_stale(base):
    job = pixelized(base, "mstale")
    frame = job.root / "03_actions/E/walk/extracted/00001.png"
    a = np.array(Image.open(frame)); a[0, 0] = 255 - a[0, 0]
    Image.fromarray(a).save(frame)
    return "mstale", {"facing": "W", "action": "walk"}, PROFILE


def mirror_not_allowed(base):
    pixelized(base, "mnotallowed")
    return "mnotallowed", {"facing": "W", "action": "walk"}, NO_MIRROR


# ---- sway cases: (job name, task args, profile) ----

def sway_pixel(base):
    faced(base, "spixel")
    return "spixel", {"facing": "S"}, PROFILE


def sway_painted(base):
    faced(base, "spainted", style="painted")
    return "spainted", {"facing": "S"}, PROFILE


def sway_every(base):
    faced(base, "severy", facings=("S", "E"), inputs={"sway": {"strength": 0.8}})
    return "severy", {}, PROFILE


def sway_set(base):
    faced(base, "sset")
    return "sset", {"facing": "S", "strength": 1, "stiffness": "0"}, PROFILE


def sway_anchor(base):
    job = new_job(base, "sanchor", {"asset_type": "prop"}, {"anchor": {"status": "approved"}})
    (job.root / "01_anchor").mkdir(parents=True)
    prop((70, 80)).save(job.root / "01_anchor/anchor.png")
    return "sanchor", {}, PROFILE


def sway_anchor_review(base):
    """A prop whose anchor is still in review: nothing to sway yet."""
    job = new_job(base, "sanchorreview", {"asset_type": "prop"}, {"anchor": {"status": "review"}})
    (job.root / "01_anchor").mkdir(parents=True)
    prop((70, 80)).save(job.root / "01_anchor/anchor.png")
    return "sanchorreview", {}, PROFILE


def sway_unapproved(base):
    faced(base, "sunapproved", status="review")
    return "sunapproved", {"facing": "S"}, PROFILE


def sway_too_strong(base):
    faced(base, "sstrong")
    return "sstrong", {"facing": "S", "strength": 2}, PROFILE


def sway_nothing(base):
    new_job(base, "snothing", {"asset_type": "prop"})
    return "snothing", {}, PROFILE


MIRROR = [mirror_plain, mirror_asym, mirror_painted, mirror_source, mirror_chain, mirror_again, mirror_cycle,
          mirror_no_partner, mirror_missing, mirror_stale, mirror_not_allowed]
SWAY = [sway_pixel, sway_painted, sway_every, sway_set, sway_anchor, sway_anchor_review, sway_unapproved, sway_too_strong, sway_nothing]


# ---- flow cases: a facing moved by a library motion ----

def motion(base: Path, name="walk_e", status="approved", n=24):
    d = base / "_library" / "motions" / name
    d.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        for i in range(n):
            figure(i).save(Path(tmp) / f"{i:03d}.png")
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-framerate", "12", "-i", str(Path(tmp) / "%03d.png"),
                        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", str(d / "clip.mp4")], check=True)
    (d / "motion.json").write_text(json.dumps({"name": name, "action": "walk", "facing": "E", "status": status}, indent=2))

def flowed(base: Path, name: str, status="approved", style=None) -> Job:
    """A knight facing E (cape and shield: parts the plain walker lacks)."""
    job = new_job(base, name, {"style": style} if style else {}, {"facings": {"status": status}})
    (job.root / "02_facings").mkdir(parents=True)
    figure(0, cape=(30, 60, 140), shield=True).save(job.root / "02_facings/E.png")
    return job

def flow_plain(base):
    flowed(base, "plain"); motion(base)
    return "plain", {"facing": "E", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_job_palette(base):
    job = flowed(base, "jobpal"); motion(base)
    job_palette.save(job, ["#101010", "#de9f80", "#962832", "#f0d25a", "#3c281e", "#bec8d2", "#1e3c8c"], "made up")
    return "jobpal", {"facing": "E", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_counts(base):
    flowed(base, "counts"); motion(base, n=10)
    return "counts", {"facing": "E", "action": "attack", "motion": "walk_e", "counts": [4, 6]}, PROFILE

def flow_again(base):
    job = flowed(base, "again"); motion(base)
    stages.flow_transfer(job, PROFILE, "E", "walk", "walk_e", loop=False)
    return "again", {"facing": "E", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_motion_review(base):
    flowed(base, "review"); motion(base, status="review", n=4)
    return "review", {"facing": "E", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_no_motion(base):
    flowed(base, "nomotion")
    return "nomotion", {"facing": "E", "action": "walk", "motion": "nope"}, PROFILE

def flow_bad_name(base):
    flowed(base, "badname")
    return "badname", {"facing": "E", "action": "walk", "motion": "../up"}, PROFILE

def flow_painted(base):
    flowed(base, "painted", style="painted"); motion(base, n=4)
    return "painted", {"facing": "E", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_facings_review(base):
    flowed(base, "unapproved", status="review"); motion(base, n=4)
    return "unapproved", {"facing": "E", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_no_facing(base):
    flowed(base, "noface"); motion(base, n=4)
    return "noface", {"facing": "W", "action": "walk", "motion": "walk_e"}, PROFILE

def flow_export_unapproved(base):
    """Flow frames made while the motion was approved, exported after it went back to review: stale."""
    job = flowed(base, "exportstale"); motion(base, n=12)
    stages.flow_transfer(job, PROFILE, "E", "walk", "walk_e")
    p = base / "_library/motions/walk_e/motion.json"
    p.write_text(json.dumps({**json.loads(p.read_text()), "status": "review"}, indent=2))
    return "exportstale", {"facing": "E", "action": "walk"}, PROFILE

def flow_export(base):
    job = flowed(base, "export"); motion(base, n=12)
    stages.flow_transfer(job, PROFILE, "E", "walk", "walk_e")
    return "export", {"facing": "E", "action": "walk"}, PROFILE

FLOW = [flow_plain, flow_job_palette, flow_counts, flow_again, flow_motion_review, flow_no_motion, flow_bad_name,
        flow_painted, flow_facings_review, flow_no_facing]
EXPORT = [flow_export, flow_export_unapproved]

def sway_task(job: Job, prof: GameProfile, a: dict) -> dict:
    """The worker's `sway` handler (core/queue.py), step for step."""
    facings = [a["facing"]] if a.get("facing") else sway.facings(job)
    if not facings:
        raise FileNotFoundError("nothing to sway: approve the anchor (or generate facings) first")
    for f in facings:
        sway.make(job, prof, f, a.get("strength"), a.get("stiffness"))
        stages.qa(job, prof, f, sway.ACTION)
        stages.export(job, prof, f, sway.ACTION, "both")
    return {"facings": facings}


def run(stage: str, tree: Path, job_name: str, args: dict, prof: GameProfile) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "assets"
        shutil.copytree(tree, base)
        root = base / "hero" / job_name
        job = Job.open(root)
        before = describe(root)
        result = {"stage": stage, "job": f"hero/{job_name}", "args": args, "profile": prof.name}
        try:
            if stage == "mirror":
                out = stages.mirror_action(job, prof, args["facing"], args["action"], args.get("source"))
            elif stage == "export":                             # the queue's export task
                out = stages.export(job, prof, args["facing"], args["action"], args.get("format", "both"))
            elif stage == "flow":                               # the queue's flow task
                out = stages.flow_transfer(job, prof, args["facing"], args["action"], args["motion"],
                                           counts=args.get("counts", (12, 24)), loop=args.get("loop"))
            else:
                out = sway_task(job, prof, args)
        except Exception as e:
            # a KeyError's str() is its message quoted; the worker's text is the message
            result["error"] = f"{type(e).__name__}: {e.args[0] if isinstance(e, KeyError) and e.args else e}"
        else:
            # export answers with the paths it wrote: kept relative to the job
            result["result"] = json.loads(json.dumps(out).replace(json.dumps(str(root) + "\\")[1:-1], "").replace("\\\\", "/"))
        meta = Job.open(root).read_meta()
        result["stages"] = {k: {kk: vv for kk, vv in v.items() if kk != "time"} for k, v in meta["stages"].items()}
        result["inputs"] = meta["inputs"]
        after = describe(root)
        result["files"] = {k: v for k, v in after.items() if before.get(k) != v}
        result["removed"] = sorted(set(before) - set(after))
        return result


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    cases = []
    for stage, makers in (("mirror", MIRROR), ("sway", SWAY), ("flow", FLOW), ("export", EXPORT)):
        for make in makers:
            tree = OUT / make.__name__ / "assets"
            job_name, args, prof = make(tree)
            for p in tree.rglob("indices.npy"):                   # int8: a smaller golden
                np.save(p, np.load(p).astype(np.int8))
            c = {"name": make.__name__, **run(stage, tree, job_name, args, prof)}
            cases.append(c)
            print(c["name"], c.get("error") or f"{len(c['files'])} files")
    (OUT / "actions.json").write_text(json.dumps(cases, indent=1), encoding="utf-8")
    print(OUT, round(sum(p.stat().st_size for p in OUT.rglob('*') if p.is_file()) / 1024), "KB")
