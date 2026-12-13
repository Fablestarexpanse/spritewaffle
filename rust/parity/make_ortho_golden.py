"""Write the golden file for the Rust ortho stage (crates/sw-gen `ortho`; tests/ortho_parity.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_ortho_golden.py
Made-up prop jobs and a stand-in ComfyUI that hands back a made-up picture. Recorded from Python's queue stage
(`stack.stage.ortho` with the task's `seed` and `only`): per case the result or the refusal (and whether the queue
would try again), what was sent to ComfyUI, the job's stages and provenance, and every file in `02_ortho`.
"""
from __future__ import annotations

import json
import os
import shutil
import sys
import tempfile
from pathlib import Path

from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
HOME = tempfile.mkdtemp(prefix="sw-ortho-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME            # never Ronan's profiles/
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402
from spritewaffle.stack import stage as stack_stage  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import figure  # noqa: E402
from make_action_golden import OFF_GREEN, StandIn, files, job_meta, on  # noqa: E402
from make_transfer_golden import normal  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/ortho"
APPROVED = {"anchor": {"status": "approved", "time": "2026-01-01T00:00:00"}}


def make_gives(folder: Path) -> None:
    folder.mkdir(parents=True)
    on(OFF_GREEN, figure(3)).save(folder / "side.png")


CASES = [
    {"name": "all", "args": {"seed": 5}, "gives": ["side.png"] * 3},
    {"name": "no_seed", "args": {}, "gives": ["side.png"] * 3},
    {"name": "only_top", "args": {"seed": 2, "only": ["top"]}, "gives": ["side.png"]},
    # a string is read as Python reads it: by substring
    {"name": "only_string", "args": {"seed": 3, "only": "back,right"}, "gives": ["side.png"] * 2},
    {"name": "only_empty", "args": {"seed": 4, "only": []}, "gives": ["side.png"] * 3},
    {"name": "painted", "args": {"seed": 6}, "gives": ["side.png"] * 3, "inputs": {"style": "painted"}},
    {"name": "own_prompt", "args": {"seed": 7, "only": ["top"]}, "gives": ["side.png"],
     "inputs": {"prompt_overrides": {"02_ortho/top.png": "the prop from above, my words"}}},
    # drawn again over older views
    {"name": "again", "args": {"seed": 8, "only": ["back"]}, "gives": ["side.png"], "old": True},
    # refusals
    {"name": "not_approved", "args": {"seed": 1}, "gives": [], "stages": {"anchor": {"status": "review", "time": "2026-01-01T00:00:00"}}},
    {"name": "no_anchor_stage", "args": {"seed": 1}, "gives": [], "stages": {}},
    {"name": "unknown_style", "args": {"seed": 1}, "gives": [], "inputs": {"style": "oil"}},
    {"name": "anchor_gone", "args": {"seed": 1}, "gives": [], "no_anchor": True},
    {"name": "only_number", "args": {"seed": 1, "only": 3}, "gives": []},
    # ComfyUI gives one picture, then nothing: the front and back stay, the stage is not set
    {"name": "comfy_stops", "args": {"seed": 9}, "gives": ["side.png"]},
]


def build(case: dict, folder: Path) -> None:
    root = folder / "made_up" / "j1"
    (root / "01_anchor").mkdir(parents=True)
    if not case.get("no_anchor"):
        on(OFF_GREEN, figure(0)).save(root / "01_anchor" / "anchor.png")
    meta = job_meta({"asset_type": "prop", **case.get("inputs", {})}, case.get("stages", APPROVED))
    (root / "job.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
    if case.get("old"):
        (root / "02_ortho").mkdir()
        for v in ("front", "back", "top"):
            Image.new("RGB", (32, 32), (90, 30, 30)).save(root / "02_ortho" / f"{v}.png")


def run(case: dict, tmp: Path) -> dict:
    folder = tmp / case["name"]
    shutil.copytree(OUT / "cases" / case["name"], folder)
    root = folder / "made_up" / "j1"
    client = StandIn(OUT / "gives", case["gives"])
    a = case["args"]
    try:
        out = stack_stage.ortho(Job.open(root), client, seed=a.get("seed"), only=a.get("only"))
    except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
        out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
    meta = json.loads((root / "job.json").read_text(encoding="utf-8"))
    for s in meta["stages"].values():
        if s.get("time") != "2026-01-01T00:00:00":
            s["time"] = "TIME"
    calls = client.calls
    seeds = None
    if "seed" not in a:                     # a new one each, in [0, 2**31)
        got = [c["values"]["seed"] for c in calls]
        seeds = {"count": len(got), "distinct": len(set(got)) == len(got), "in_range": all(0 <= s < 2**31 for s in got)}
        for c in calls:
            c["values"]["seed"] = "SEED"
        for p in meta["provenance"]:
            if "seed" in p.get("values", {}):
                p["values"]["seed"] = "SEED"
    d = root / "02_ortho"
    result = {"out": out, "calls": calls, "seeds": seeds, "stages": meta["stages"], "provenance": meta["provenance"],
              "files": files(d) if d.exists() else None}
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
        print(case["name"], "->", o.get("error") if "error" in o else f"{len(result['calls'])} drawn; {len(result['files'] or {})} files")
    (OUT / "ortho.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
