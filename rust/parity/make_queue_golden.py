"""Write the golden file for the Rust queue and approvals (sw-job/src/queue.rs, write.rs approve/unapprove).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_queue_golden.py
A made-up job only. Recorded from the real Python code:
  1. `Queue.submit` for the two stages the Rust app queues: the task file each writes
     (id, seq, created and the job's path replaced, they differ every run).
  2. `generate.approve` and `generate.unapprove`: job.json's stages afterwards and what unapprove returns.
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
    OUT.write_text(json.dumps(out, indent=1), encoding="utf-8", newline="\n")
    print("wrote", OUT)
