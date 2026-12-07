"""Write the golden file for the Rust job model (crates/sw-job).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_job_golden.py
Each case is a made-up job (its job.json, the files that exist, the queue's tasks). The Python code
(core/guide.py and the /api/jobs listing) gives the expected answers; the Rust tests rebuild the same
folders and must give the same. No real job data goes into this file.
"""
import json
import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import guide
from spritewaffle.core.job import Job
from spritewaffle.ui.server import create_app

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-job" / "tests" / "golden" / "jobs.json"
ANCHOR, N = "01_anchor/anchor.png", "02_facings/N.png"
CLIP = "04_pixel/S/idle/pixel_report.json"
EXPORT = "06_export/character/sheet.png"


def meta(asset_type=None, stages=None, top=None, **inputs):
    if asset_type:
        inputs["asset_type"] = asset_type
    return {"character": "hero", "job_id": "x", **(top or {}), "inputs": inputs,
            "stages": {k: {"status": v, "time": "2026-01-01T00:00:00"} for k, v in (stages or {}).items()}, "provenance": []}


def task(stage, status="queued", job="$JOB"):
    return {"id": "t", "job": job, "stage": stage, "status": status}


OK2 = {"anchor": "approved", "facings": "approved"}
CASES = [
    # (name, meta, files, tasks)
    ("no description", meta(), [], []),
    ("described, no anchor", meta("character", description="a knight"), [], []),
    ("anchor being drawn", meta("character", description="a knight"), [], [task("anchor", "running")]),
    ("anchor to check", meta("character", {"anchor": "review"}, description="a knight"), [ANCHOR], []),
    ("anchor file but no stage", meta("creature"), [ANCHOR], []),
    ("anchor approved, no facings", meta("character", {"anchor": "approved"}), [ANCHOR], []),
    ("facings being drawn", meta("character", {"anchor": "approved"}), [ANCHOR], [task("facings")]),
    ("sheet being drawn", meta("animal", {"anchor": "approved"}), [ANCHOR], [task("sheet", "running")]),
    ("facings to check", meta("character", {"anchor": "approved", "facings": "review"}), [ANCHOR, N], []),
    ("facings to check, picked moves", meta("character", {"anchor": "approved", "facings": "review"}, guide={"actions": ["idle", "run", "attack"]}), [ANCHOR, N], []),
    ("facings approved, no clips", meta("base_body", OK2), [ANCHOR, N], []),
    ("no clips, empty picked moves", meta("character", OK2, guide={"actions": []}), [ANCHOR, N], []),
    ("animating, 3 left", meta("character", OK2), [ANCHOR, N], [task("action", "running"), task("pixelize"), task("qa"), task("anchor", "done")]),
    ("another job's task is not ours", meta("character", OK2), [ANCHOR, N], [task("action", "running", "$BASE/other/y")]),
    ("a finished task is not busy", meta("character", OK2), [ANCHOR, N, CLIP], [task("action", "done"), task("qa", "failed")]),
    ("clips, not exported", meta("character", OK2), [ANCHOR, N, CLIP], []),
    ("exported", meta("character", {**OK2, "export:character": "done"}), [ANCHOR, N, CLIP, EXPORT], []),
    ("item has no guided path", meta("item", OK2, description="a cloak", fits="human"), [ANCHOR, N], []),
    ("prop", meta("prop", {"anchor": "approved"}), [ANCHOR], []),
    ("effect", meta("effect", {"effect:burst": "done", "effect:loop": "done"}, preset="aura"), [], []),
    ("tileset", meta("tileset"), [], []),
    ("variant with project, tags, base and item", meta("base_body", OK2, {"project": "Tanks", "tags": ["player", 3, "crew"]},
                                                   base_job="F:\\jobs\\human\\body1", item_job="/srv/jobs/blue_cloak/v1",
                                                   profile="human104", style="painted"), [ANCHOR, N], []),
    ("odd project and tags are ignored", meta("character", {}, {"project": 7, "tags": "player"}, style=""), [], []),
]


def main() -> None:
    cases = []
    picture = Image.new("RGB", (32, 32), "#00ff00")
    picture.paste("#804020", (12, 8, 20, 28))
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        for i, (name, m, files, tasks) in enumerate(CASES):
            m = {**m, "job_id": f"j{i:02d}"}
            root = base / m["character"] / m["job_id"]
            root.mkdir(parents=True)
            (root / "job.json").write_text(json.dumps(m), encoding="utf-8")
            for f in files:
                (root / f).parent.mkdir(parents=True, exist_ok=True)
                if f.endswith(".png"):                                  # a real picture: the Python list crops a thumbnail
                    picture.save(root / f)
                else:
                    (root / f).write_bytes(b"")
            real = [{**t, "job": t["job"].replace("$JOB", str(root)).replace("$BASE", str(base))} for t in tasks]
            cases.append({"name": name, "meta": m, "files": files, "tasks": tasks,
                          "next_step": guide.next_step(Job.open(root), real)})
        (base / "_library" / "x").mkdir(parents=True)                    # a store: never listed
        (base / "_library" / "x" / "job.json").write_text(json.dumps(meta()), encoding="utf-8")
        (base / "hero" / "no_job_file").mkdir()
        with TestClient(create_app(base, worker=False)) as client:
            rows = {r["job_id"]: {k: v for k, v in r.items() if k not in ("thumb", "updated")} for r in client.get("/api/jobs").json()}
        assert len(rows) == len(cases), (len(rows), len(cases))
        for case in cases:
            case["row"] = rows[case["meta"]["job_id"]]
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps({"cases": cases}, indent=1, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT}: {len(cases)} cases")


if __name__ == "__main__":
    main()
