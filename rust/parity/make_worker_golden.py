"""Write the golden file for the Rust worker (crates/sw-job/src/worker.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_worker_golden.py
A made-up job and made-up stages (no ComfyUI, no GPU). The real Python `Worker` runs a queue that has
every case in it: a plain success, a task after it, a failure a retry cannot fix, a GPU failure that is
retried once with the seed dropped and then fails, a task blocked by a failed one, a task after one that
is no longer on disk, and a task left "running" by a worker that died. Recorded: the task files before
and after. The Rust test starts from the same files with the same stages and must end the same.
"""
import json
import tempfile
from pathlib import Path

from spritewaffle.core.queue import Queue, Worker

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-job" / "tests" / "golden" / "worker.json"
CLOCK = ("created", "started", "finished")


def stage(job, profile, args):
    if args["do"] == "bad":
        raise ValueError("a wrong setting")
    if args["do"] == "flaky":
        raise RuntimeError("the GPU fell over")
    return {"made": args["do"], "job": job.root.name}


def plain(task: dict) -> dict:
    """A task without what differs every run. Python's error is "TypeName: message"; the type is kept apart."""
    t = {k: v for k, v in task.items() if k != "trace"}
    for k in CLOCK:
        if t.get(k):
            t[k] = "TIME"
    t["job"] = "JOB"
    return t


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        root = base / "made_up" / "j1"
        root.mkdir(parents=True)
        (root / "job.json").write_text(json.dumps({"inputs": {}, "stages": {}, "provenance": []}), encoding="utf-8")
        q = Queue(base)
        a = q.submit(root, "export", {"do": "first"})
        b = q.submit(root, "export", {"do": "second"}, after=[a["id"]])
        c = q.submit(root, "export", {"do": "bad"})
        d = q.submit(root, "anchor", {"do": "flaky", "seed": 5})
        e = q.submit(root, "export", {"do": "never"}, after=[c["id"]])
        gone = q.submit(root, "export", {"do": "cleared"})
        f = q.submit(root, "export", {"do": "after cleared"}, after=[gone["id"]])
        q._path(gone["id"]).unlink()
        g = q.submit(root, "export", {"do": "left running"})
        q.update(g["id"], status="running", started="2026-01-01T00:00:00")
        order = {t["id"]: name for name, t in zip("abcdefg", (a, b, c, d, e, f, g))}
        before = [plain(t) for t in q.list()]
        registry = {name: ("cpu", stage) for name in ("export", "anchor")}
        Worker(q, registry=registry, poll=0.02).run_until_idle(timeout=30)
        after = [plain(t) for t in q.list()]
        timings = json.loads((q.dir / "timings.txt").read_text())
        out = {"names": order, "gone": gone["id"], "before": before, "after": after,
               "timed": {k: len(v) for k, v in timings.items()}}
    OUT.write_text(json.dumps(out, indent=1), encoding="utf-8", newline="\n")
    print("wrote", OUT)
    for t in after:
        print(order[t["id"]], t["status"], t.get("attempt"), t["error"], t["result"])
