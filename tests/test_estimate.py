"""Time estimates: per-stage typical durations, batch estimate before queueing, queue time left."""
from fastapi.testclient import TestClient

from spritewaffle.core.job import Job
from spritewaffle.core.queue import TYPICAL, Queue
from spritewaffle.ui.server import create_app


def test_typical_switches_to_this_machines_times_after_three(tmp_path):
    q = Queue(tmp_path)
    assert q.typical()["action"] == TYPICAL["action"]
    for s in (100, 110):
        q.record_time("action", s)
    assert q.typical()["action"] == TYPICAL["action"]          # two are not enough
    q.record_time("action", 120)
    assert q.typical()["action"] == 110


def test_estimate_counts_renders_and_mirrors_without_queueing(tmp_path):
    j = Job.create("hero", "h", base=tmp_path)
    q = Queue(tmp_path)
    e = q.estimate_animate(j.root, ["S", "E", "W", "N"], ["walk", "run"])
    assert e["renders"] == 6 and e["mirrored"] == 2 and e["render_stage"] == "action"
    assert e["gpu_seconds"] == 6 * TYPICAL["action"] and e["seconds"] > e["gpu_seconds"]
    assert q.list() == []
    flow = q.estimate_animate(j.root, ["S"], ["walk"], motion="walk_S_mannequin", method="flow")
    assert flow["gpu_seconds"] == 0 and flow["render_stage"] == "flow"


def test_queue_eta_runs_gpu_one_at_a_time(tmp_path):
    j = Job.create("hero", "h", base=tmp_path)
    q = Queue(tmp_path)
    for _ in range(3):
        q.submit(j.root, "action", {"facing": "S", "action": "walk"})
    q.submit(j.root, "qa", {"facing": "S", "action": "walk"})
    eta = q.eta()
    assert eta["gpu_seconds"] == 3 * TYPICAL["action"] and eta["seconds"] == 3 * TYPICAL["action"]


def test_estimate_and_eta_over_http(tmp_path):
    Job.create("hero", "h", base=tmp_path)
    with TestClient(create_app(tmp_path, worker=False)) as c:
        r = c.post("/api/jobs/hero/h/estimate", json={"facings": ["S", "E"], "actions": ["idle"]}).json()
        assert r["renders"] == 2
        st = c.get("/api/status").json()
        assert "eta" in st["queue"] and st["queue"]["typical"]["action"] == TYPICAL["action"]
