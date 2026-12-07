"""Write the golden files for putting a drawing into a job (sw-edit/src/anchor.rs, sw-job/src/write.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_put_golden.py
Made-up pictures and a made-up job only. Two things are recorded from the real Python code:
  1. `redraw._anchor_picture` on small drawings: the enlargement and the whole anchor picture.
  2. `takes.stash` + `Job.log_provenance` + `Job.set_stage` in the order `redraw.anchor_use` runs them:
     the job.json and the takes index afterwards (clock values replaced by "TIME" / "STAMP").
"""
import json
import re
import tempfile
from pathlib import Path

import numpy as np

from spritewaffle.core import redraw, takes
from spritewaffle.core.job import Job

RUST = Path(__file__).resolve().parents[1] / "crates"
ANCHORS = RUST / "sw-edit" / "tests" / "golden"
PUT = RUST / "sw-job" / "tests" / "golden" / "put.json"

# width, height, then pixels as [x, y, r, g, b, a]; everything else is transparent
DRAWINGS = {
    "dot": (8, 8, [[3, 4, 255, 0, 0, 255]]),
    "tall": (16, 24, [[x, y, 40 + 9 * y, 60, 200 - 7 * x, 255] for y in range(2, 22) for x in range(5, 11)]),
    "wide_soft": (40, 12, [[x, y, 250, 240, 10 + x, 255 if (x + y) % 3 else 128] for y in range(4, 9) for x in range(1, 39)]),
}


def anchors() -> dict:
    ANCHORS.mkdir(parents=True, exist_ok=True)
    out = {}
    for name, (w, h, pixels) in DRAWINGS.items():
        canvas = np.zeros((h, w, 4), np.uint8)
        for x, y, *c in pixels:
            canvas[y, x] = c
        picture, zoom = redraw._anchor_picture(canvas)
        picture.save(ANCHORS / f"anchor_{name}.png", optimize=True)
        out[name] = {"width": w, "height": h, "pixels": pixels, "zoom": zoom}
    return out


START = {
    "character": "made_up", "job_id": "j1", "inputs": {"asset_type": "character", "description": "café guard"},
    "stages": {"anchor": {"status": "approved", "time": "2026-01-01T00:00:00"}, "facings": {"status": "approved"}},
    "provenance": [{"output": "01_anchor\\anchor.png", "seed": 7, "model": "m1"},
                   {"output": "02_facings/S.png", "seed": 8}],
}


def put() -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "made_up" / "j1"
        (root / "01_anchor").mkdir(parents=True)
        (root / "job.json").write_text(json.dumps(START, indent=2), encoding="utf-8")
        dest = root / "01_anchor" / "anchor.png"
        dest.write_bytes(b"old anchor")
        job = Job.open(root)
        kept = takes.stash(job, dest)
        dest.write_bytes(b"new anchor")
        job.log_provenance("01_anchor/anchor.png", source="editor", drawing="made up walk S frame 1", zoom=15)
        job.set_stage("anchor", "review", source="editor")
        meta = job.read_meta()
        meta["stages"]["anchor"]["time"] = "TIME"
        index = json.loads((dest.parent / "takes" / "index.json").read_text())
        assert re.fullmatch(r"anchor_\d{8}_\d{6}\.png", kept.name) and index[0]["take"] == kept.name
        index[0]["take"], index[0]["kept"] = "STAMP", "STAMP"
        return {"start": START, "job": meta, "index": index, "take_holds": kept.read_bytes().decode()}


if __name__ == "__main__":
    (ANCHORS / "anchors.json").write_text(json.dumps(anchors()), encoding="utf-8")
    PUT.write_text(json.dumps(put(), indent=1), encoding="utf-8")
    print("wrote", ANCHORS / "anchors.json", "and", PUT)
