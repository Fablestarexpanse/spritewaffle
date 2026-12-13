"""Write the golden file for the Rust transfer stage (crates/sw-gen, `transfer`; tests/transfer_parity.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_transfer_golden.py
Made-up jobs, a made-up motion library and a stand-in ComfyUI that hands back made-up clips (H.264, made with ffmpeg).
Recorded from the real `generate.transfer`, after the queue's own `need` check: per case the report or the refusal
(and whether the queue would try again), what was sent to ComfyUI, the job's stages and provenance, and every file the
stage left. Paths are written <JOB> (the job) and <BASE> (the folder holding the job and the library), `\\` as `/`.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
HOME = tempfile.mkdtemp(prefix="sw-transfer-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME            # never Ronan's profiles/
from spritewaffle.core import generate  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import resolve  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import figure  # noqa: E402
from make_action_golden import OFF_GREEN, StandIn, clip, files, job_meta, on  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/transfer"


def recoloured(im: Image.Image) -> Image.Image:
    """The figure with its colours turned (red <-> blue, darker): a transfer that lost the character."""
    a = np.asarray(im).copy()
    body = (a != (0, 255, 0)).any(-1)
    a[body] = (a[body][:, [2, 0, 1]] * 0.6).astype("uint8")
    return Image.fromarray(a)


def make_gives(folder: Path) -> None:
    folder.mkdir(parents=True)
    clip(folder / "walk.mp4", [on(OFF_GREEN, figure(t)) for t in range(22)])
    clip(folder / "recolour.mp4", [on(OFF_GREEN, recoloured(figure(t))) for t in range(22)])
    clip(folder / "short.mp4", [on(OFF_GREEN, figure(t)) for t in range(5)])
    # 42 frames, odd ones recoloured: which frames the drift samples (every len//7th) shows in the mean
    clip(folder / "alternate.mp4", [on(OFF_GREEN, recoloured(figure(t)) if t % 2 else figure(t)) for t in range(42)])
    on(OFF_GREEN, figure(3)).save(folder / "still.png")


FACINGS = {"S": 0, "E": 1, "N": 2}
MOTIONS = {"walker": {"status": "approved", "frames": 33, "method": "tara", "source": "made up"},
           "shuffle": {"status": "review", "frames": 33},
           "tiny": {"status": "approved", "frames": 3},
           "nostatus": {"frames": 33},
           "noframes": {"status": "approved"},
           "exact": {"status": "approved", "frames": 39}}
CASES = [
    {"name": "walker_e", "args": {"facing": "E", "action": "walk", "motion": "walker", "seed": 7}, "gives": ["walk.mp4"]},
    # no seed; size and steps given
    {"name": "sized", "args": {"facing": "S", "action": "run", "motion": "walker", "size": 512, "steps": 4}, "gives": ["walk.mp4"]},
    # 17n+5 already: kept
    {"name": "exact_length", "args": {"facing": "N", "action": "walk", "motion": "exact", "seed": 2}, "gives": ["short.mp4"]},
    # a motion shorter than 5 frames: Python's modulo
    {"name": "tiny_motion", "args": {"facing": "E", "action": "walk", "motion": "tiny", "seed": 2}, "gives": ["short.mp4"]},
    # a long clip: the drift's sampled frames matter
    {"name": "long_clip", "args": {"facing": "E", "action": "walk", "motion": "walker", "seed": 4}, "gives": ["alternate.mp4"]},
    # the clip lost the character: warned, still in review
    {"name": "drift_warning", "args": {"facing": "E", "action": "walk", "motion": "walker", "seed": 3}, "gives": ["recolour.mp4"]},
    {"name": "painted", "args": {"facing": "S", "action": "walk", "motion": "walker", "seed": 5}, "gives": ["walk.mp4"],
     "inputs": {"style": "painted"}},
    # an older raw clip is kept as a take
    {"name": "old_raw", "args": {"facing": "E", "action": "walk", "motion": "walker", "seed": 9}, "gives": ["walk.mp4"], "old_raw": "short.mp4"},
    # refusals
    {"name": "no_motion_arg", "args": {"facing": "E", "action": "walk", "motion": ""}, "gives": []},
    {"name": "nothing_named", "args": {"seed": 1}, "gives": []},
    {"name": "facings_in_review", "args": {"facing": "E", "action": "walk", "motion": "walker"}, "gives": [], "stages": {"facings": {"status": "review"}}},
    {"name": "facings_not_run", "args": {"facing": "E", "action": "walk", "motion": "walker"}, "gives": [], "stages": {}},
    {"name": "motion_in_review", "args": {"facing": "E", "action": "walk", "motion": "shuffle"}, "gives": []},
    {"name": "motion_without_status", "args": {"facing": "E", "action": "walk", "motion": "nostatus"}, "gives": []},
    {"name": "unknown_motion", "args": {"facing": "E", "action": "walk", "motion": "nope"}, "gives": []},
    {"name": "bad_motion_name", "args": {"facing": "E", "action": "walk", "motion": "../walker"}, "gives": []},
    {"name": "facing_missing", "args": {"facing": "W", "action": "walk", "motion": "walker"}, "gives": []},
    {"name": "unknown_style", "args": {"facing": "E", "action": "walk", "motion": "walker"}, "gives": [], "inputs": {"style": "oil"}},
    {"name": "motion_without_frames", "args": {"facing": "E", "action": "walk", "motion": "noframes"}, "gives": []},
    {"name": "no_video", "args": {"facing": "E", "action": "walk", "motion": "walker", "seed": 1}, "gives": ["still.png"]},
]


def build(case: dict, folder: Path) -> None:
    """The job and the library before the stage, as files the Rust side copies."""
    root = folder / "made_up" / "j1"
    (root / "02_facings").mkdir(parents=True)
    for f, t in FACINGS.items():
        figure(t).save(root / "02_facings" / f"{f}.png")
    stages = case.get("stages", {"facings": {"status": "approved", "time": "2026-01-01T00:00:00"}})
    (root / "job.json").write_text(json.dumps(job_meta(case.get("inputs", {}), stages), indent=2), encoding="utf-8")
    for name, meta in MOTIONS.items():
        m = folder / "_library" / "motions" / name
        m.mkdir(parents=True)
        (m / "motion.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
        shutil.copy(OUT / "gives" / "walk.mp4", m / "clip.mp4")
    if case.get("old_raw"):
        d = root / "03_actions" / case["args"]["facing"] / case["args"]["action"]
        d.mkdir(parents=True)
        shutil.copy(OUT / "gives" / case["old_raw"], d / "raw.mp4")


def normal(v, root: Path, base: Path):
    raw = json.dumps(v)
    for b, name in ((root, "<JOB>"), (base, "<BASE>")):
        for k in (str(b).replace("\\", "\\\\"), str(b), b.as_posix()):     # as in a repr, plain, with /
            raw = raw.replace(json.dumps(k)[1:-1], name)
    return json.loads(raw.replace("\\\\", "/"))


def run(case: dict, tmp: Path) -> dict:
    folder = tmp / case["name"]
    shutil.copytree(OUT / "cases" / case["name"], folder)
    root = folder / "made_up" / "j1"
    client = StandIn(OUT / "gives", case["gives"])
    a = case["args"]
    try:
        missing = [k for k in ("facing", "action", "motion") if not a.get(k)]     # the queue's `need`
        if missing:
            raise ValueError(f"missing args {missing}")
        out = generate.transfer(Job.open(root), resolve(None), a["facing"], a["action"], a["motion"], client,
                                size=a.get("size", 768), steps=a.get("steps", 8), seed=a.get("seed"))
    except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
        out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
    meta = json.loads((root / "job.json").read_text(encoding="utf-8"))
    for s in meta["stages"].values():
        if s.get("time") != "2026-01-01T00:00:00":
            s["time"] = "TIME"
    calls = client.calls
    if "seed" not in a:
        for c in calls:
            c["values"]["seed"] = "SEED"
        for p in meta["provenance"]:
            if "seed" in p.get("values", {}):
                p["values"]["seed"] = "SEED"
    d = root / "03_actions" / str(a.get("facing")) / str(a.get("action"))
    result = {"out": out, "calls": calls, "stages": meta["stages"], "provenance": meta["provenance"],
              "files": files(d) if a.get("facing") and a.get("action") and d.exists() else None}
    return normal(result, root, folder)


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    make_gives(OUT / "gives")
    golden = []
    for case in CASES:
        build(case, OUT / "cases" / case["name"])
        with tempfile.TemporaryDirectory() as tmp:
            result = run(case, Path(tmp))
        golden.append({**case, "result": result})
        o = result["out"]
        print(case["name"], "->", o.get("error") or f"{o['frames']} frames, drift {o['identity_drift']}, {len(o['warnings'])} warnings")
    (OUT / "transfer.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
