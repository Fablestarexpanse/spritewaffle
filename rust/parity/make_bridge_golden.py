"""Write the golden file for the Rust bridge stage (crates/sw-gen, `frame_repair::bridge_task`; tests/bridge_parity.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_bridge_golden.py
Made-up jobs and a stand-in ComfyUI that hands back a made-up picture or clip (H.264, made with ffmpeg). Recorded
from Python's queue stage (`need`, `job.action_dir`, `generate.bridge`): per case the result or the refusal (and
whether the queue would try again), what was sent to ComfyUI, the job's stages and provenance, and every file left
in the action's folder. `<JOB>` in a case's arguments is the job's folder; paths are written <JOB>, `\\` as `/`.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
HOME = tempfile.mkdtemp(prefix="sw-bridge-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME            # never Ronan's profiles/
from spritewaffle.core import generate  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import figure  # noqa: E402
from make_action_golden import OFF_GREEN, StandIn, clip, files, job_meta, on  # noqa: E402
from make_transfer_golden import normal  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/bridge"


def make_gives(folder: Path) -> None:
    folder.mkdir(parents=True)
    on(OFF_GREEN, figure(2)).save(folder / "pose.png")
    clip(folder / "walk.mp4", [on(OFF_GREEN, figure(t)) for t in range(22)])
    clip(folder / "short.mp4", [on(OFF_GREEN, figure(t)) for t in range(3)])


A, B = "<JOB>/03_actions/E/walk/extracted/000.png", "<JOB>/03_actions/E/walk/extracted/004.png"
BASE = {"facing": "E", "action": "walk", "a": A, "b": B}
CASES = [
    {"name": "video", "args": {**BASE, "seed": 7}, "gives": ["walk.mp4"]},
    # a name, no seed; a 3-frame clip keeps frame 1
    {"name": "named_short", "args": {**BASE, "name": "close_loop"}, "gives": ["short.mp4"]},
    # any method but "image" draws the clip
    {"name": "other_method", "args": {**BASE, "method": "smooth", "seed": 2}, "gives": ["walk.mp4"]},
    {"name": "image", "args": {**BASE, "method": "image", "seed": 3}, "gives": ["pose.png"]},
    {"name": "image_painted", "args": {**BASE, "method": "image", "seed": 4}, "gives": ["pose.png"], "inputs": {"style": "painted"}},
    # a re-roll keeps the bridge it replaces as a take
    {"name": "image_again", "args": {**BASE, "method": "image", "seed": 5}, "gives": ["pose.png"], "old": "bridge.png"},
    {"name": "video_again", "args": {**BASE, "seed": 6}, "gives": ["walk.mp4"], "old": "bridge.mp4"},
    # the person's own words for this picture
    {"name": "image_edited_prompt", "args": {**BASE, "method": "image", "seed": 8}, "gives": ["pose.png"],
     "inputs": {"prompt_overrides": {"03_actions/E/walk/bridges/bridge.png": "my own in-between words"}}},
    # a new action folder is made for it
    {"name": "new_action", "args": {**BASE, "action": "hop", "seed": 9}, "gives": ["walk.mp4"]},
    # refusals
    {"name": "missing_b", "args": {"facing": "E", "action": "walk", "a": A}, "gives": []},
    {"name": "nothing", "args": {"seed": 1}, "gives": []},
    {"name": "unknown_style_video", "args": {**BASE, "action": "jog", "seed": 1}, "gives": [], "inputs": {"style": "oil"}},
    {"name": "unknown_style_image", "args": {**BASE, "action": "jog", "method": "image", "seed": 1}, "gives": [], "inputs": {"style": "oil"}},
    {"name": "no_video", "args": {**BASE, "seed": 1}, "gives": ["pose.png"]},
]


def build(case: dict, folder: Path) -> None:
    root = folder / "made_up" / "j1"
    ex = root / "03_actions" / "E" / "walk" / "extracted"
    ex.mkdir(parents=True)
    for i in range(5):
        on(OFF_GREEN, figure(i)).save(ex / f"{i:03d}.png")
    stages = {"facings": {"status": "approved", "time": "2026-01-01T00:00:00"}}
    (root / "job.json").write_text(json.dumps(job_meta(case.get("inputs", {}), stages), indent=2), encoding="utf-8")
    if case.get("old"):
        b = root / "03_actions" / "E" / "walk" / "bridges"
        b.mkdir(parents=True)
        shutil.copy(OUT / "gives" / ("pose.png" if case["old"].endswith(".png") else "short.mp4"), b / case["old"])


def run(case: dict, tmp: Path) -> dict:
    folder = tmp / case["name"]
    shutil.copytree(OUT / "cases" / case["name"], folder)
    root = folder / "made_up" / "j1"
    client = StandIn(OUT / "gives", case["gives"])
    a = {k: v.replace("<JOB>", str(root)) if isinstance(v, str) else v for k, v in case["args"].items()}
    try:
        missing = [k for k in ("facing", "action", "a", "b") if not a.get(k)]     # the queue's `need`
        if missing:
            raise ValueError(f"missing args {missing}")
        job = Job.open(root)
        dest = job.action_dir(a["facing"], a["action"]) / "bridges" / f"{a.get('name', 'bridge')}.png"
        out = str(generate.bridge(job, a["a"], a["b"], dest, client, seed=a.get("seed"), method=a.get("method", "video")))
    except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
        out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
    meta = json.loads((root / "job.json").read_text(encoding="utf-8"))
    calls = client.calls
    if "seed" not in a:
        for c in calls:
            c["values"]["seed"] = "SEED"
        for p in meta["provenance"]:
            if "seed" in p.get("values", {}):
                p["values"]["seed"] = "SEED"
    d = root / "03_actions"
    dirs = sorted(x.relative_to(d).as_posix() for x in d.rglob("*") if x.is_dir() and not any(
        s.startswith(".") and s.endswith("_tmp") for s in x.relative_to(d).parts))
    result = {"out": out, "calls": calls, "stages": meta["stages"], "provenance": meta["provenance"], "files": files(d), "dirs": dirs}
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
        print(case["name"], "->", o.get("error") if isinstance(o, dict) else f"{o}; {len(result['files'])} files")
    (OUT / "bridge.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
