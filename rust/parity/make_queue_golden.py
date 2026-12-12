"""Write the golden file for the Rust queue and approvals (sw-job/src/queue.rs, write.rs approve/unapprove).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_queue_golden.py
A made-up job only. Recorded from the real Python code:
  1. `Queue.submit` for the two stages the Rust app queues: the task file each writes
     (id, seq, created and the job's path replaced, they differ every run).
  2. `generate.approve` and `generate.unapprove`: job.json's stages afterwards and what unapprove returns.
  3. `Queue.submit_animate` (the guide's "Approve and animate"): every task it queues, in order, each `after` as
     the index of the task it waits for.
"""
import json
import tempfile
from pathlib import Path

from spritewaffle.core import generate
from spritewaffle.core.job import Job
from spritewaffle.core.queue import Queue

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-job" / "tests" / "golden" / "queue.json"
START = {
    "character": "made_up", "job_id": "j1", "inputs": {"asset_type": "character", "description": "a guard", "profile": "human104"},
    "stages": {"anchor": {"status": "review", "time": "2026-01-01T00:00:00", "source": "editor"},
               "facings": {"status": "approved", "time": "2026-01-01T00:00:00", "views": 8},
               "views": {"status": "done"}},
    "provenance": [],
}
SUBMITS = [["anchor", {"describe": "a guard", "asset_type": "character"}, "human104"],
           ["facings", {"only": ["E"]}, None],
           ["facings", {}, "human104"]]


FACINGS8 = ["S", "SE", "E", "NE", "N", "NW", "W", "SW"]
# name, facings, actions, mirror, action args, mirror policy, pixel reports already there {facing/action: report}
ANIMATES = [
    ["all8_two_actions", FACINGS8, ["walk", "idle"], True, {}, None, {}],
    ["no_mirror_args", ["E", "W", "N"], ["attack"], False, {"seconds": 1.5, "seed": 3}, None, {}],
    ["partner_not_asked", ["W", "NW"], ["walk"], True, {}, None, {}],
    # E is done and W is currently a flip of it: drawing E again flips W again after it
    ["mirrored_follow", ["E", "SW"], ["walk"], True, {}, None,
     {"E/walk": {"method": "render"}, "W/walk": {"method": "mirror", "source": "E"}, "SE/walk": {"method": "render"}}],
    ["policy_none", ["E", "W"], ["walk"], True, {}, "none", {}],
    # a library motion drawn on ComfyUI (TARA): transfer instead of action, the rest the same
    ["tara_motion", ["E", "W", "S"], ["walk"], True, {"motion": "walker", "seed": 4, "size": 512}, None, {}],
    # moved pixel for pixel (flow): flow picks and pixelizes itself; only counts and loop go with it
    ["flow_motion", ["E", "W", "S"], ["walk"], True, {"motion": "walker", "method": "flow", "counts": [12], "loop": True, "seed": 2}, None, {}],
    # no motion named: drawn as an action
    ["motion_none", ["E"], ["walk"], True, {"motion": None, "method": "flow", "seconds": 1.0}, None, {}],
]


def animate(base: Path, case: list) -> list:
    name, facings, actions, mirror, args, policy, reports = case
    root = base / name / "made_up" / "j1"
    root.mkdir(parents=True)
    meta = json.loads(json.dumps(START))
    meta["stages"]["anchor"]["status"] = "approved"
    if policy:
        meta["inputs"]["mirror_policy"] = policy
    (root / "job.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
    for clip, report in reports.items():
        (root / "04_pixel" / clip).mkdir(parents=True)
        (root / "04_pixel" / clip / "pixel_report.json").write_text(json.dumps(report), encoding="utf-8")
    tasks = Queue(base / name).submit_animate(root, facings, actions, "human104", mirror=mirror, **args)
    index = {t["id"]: i for i, t in enumerate(tasks)}
    return [masked(t) | {"after": [index[a] for a in t["after"]]} for t in tasks]


def masked(task: dict) -> dict:
    return task | {"id": "ID", "seq": "SEQ", "created": "TIME", "job": "JOB"}


def stages(job: Job) -> dict:
    return {k: v | ({"time": "TIME"} if "time" in v else {}) for k, v in job.read_meta()["stages"].items()}


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        root = base / "made_up" / "j1"
        for clip in ("S/walk", "S/idle", "E/walk"):
            (root / "03_actions" / clip).mkdir(parents=True)
        (root / "job.json").write_text(json.dumps(START, indent=2), encoding="utf-8")
        job, queue = Job.open(root), Queue(base)
        tasks = [masked(queue.submit(root, stage, args, profile)) for stage, args, profile in SUBMITS]
        on_disk = [masked(t) for t in queue.list()]
        assert on_disk == tasks
        out = {"start": START, "submits": SUBMITS, "tasks": tasks}
        generate.approve(job, "anchor")
        out["after_approve"] = stages(job)
        out["unapprove"] = generate.unapprove(job, "anchor")
        out["after_unapprove"] = stages(job)
        out["unapprove_facings"] = generate.unapprove(job, "facings")
        refusals = {}
        for name, call in (("approve_missing", lambda: generate.approve(job, "ortho")), ("unapprove_review", lambda: generate.unapprove(job, "anchor"))):
            try:
                call()
            except ValueError as e:
                refusals[name] = str(e)
        out["refusals"] = refusals
        out["animate"] = [{"case": case, "tasks": animate(base / "animate", case)} for case in ANIMATES]
    OUT.write_text(json.dumps(out, indent=1), encoding="utf-8", newline="\n")
    print("wrote", OUT)
