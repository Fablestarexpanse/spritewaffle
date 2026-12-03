"""Quick character and the next-step guide (core/guide.py)."""
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import guide
from spritewaffle.core.job import Job
from spritewaffle.core.queue import Queue
from spritewaffle.ui.server import create_app
from synth import draw_sprite, render


def _img(p):
    Image.fromarray(render(draw_sprite(0), scale=8, offset=(60, 40), canvas=(256, 256))).save(p)


def test_steps_follow_the_job_and_never_skip_an_approval(tmp_path):
    j = Job.create("hero", "h", base=tmp_path, description="a knight", guide={"actions": ["walk"]})
    g = guide.next_step(j, [])
    assert g["step"] == 1 and g["action"]["kind"] == "run" and g["action"]["stage"] == "anchor"
    q = Queue(tmp_path)
    q.submit(j.root, "anchor", {"describe": "a knight"})
    assert guide.next_step(j, q.list())["action"]["kind"] == "wait"
    _img(j.root / "01_anchor" / "anchor.png")
    j.set_stage("anchor", "review")
    g = guide.next_step(j, [])
    assert g["action"] == {"kind": "approve_and_run", "approve": "anchor", "stage": "facings", "args": {},
                           "label": "Approve and draw 8 directions"}
    j.set_stage("anchor", "approved")
    for f in ("S", "SE", "E", "NE", "N", "NW", "W", "SW"):
        _img(j.root / "02_facings" / f"{f}.png")
    j.set_stage("facings", "review")
    g = guide.next_step(j, [])
    assert g["step"] == 2 and g["action"]["approve"] == "facings" and g["action"]["args"]["actions"] == ["walk"]
    j.set_stage("facings", "approved")
    assert guide.next_step(j, [])["action"]["stage"] == "animate"
    (j.root / "04_pixel" / "S" / "walk").mkdir(parents=True)
    (j.root / "04_pixel" / "S" / "walk" / "pixel_report.json").write_text("{}")
    assert guide.next_step(j, [])["action"]["kind"] == "export"
    (j.root / "06_export" / "character").mkdir(parents=True)
    assert guide.next_step(j, [])["done"]


def test_quick_character_over_http(tmp_path):
    with TestClient(create_app(tmp_path, worker=False)) as c:
        r = c.post("/api/jobs", json={"character": "rogue", "asset_type": "character", "description": "a rogue",
                                     "guide": {"actions": ["walk", "dance"]}}).json()
        j = c.get(f"/api/jobs/{r['character']}/{r['job_id']}").json()
        assert j["inputs"]["guide"] == {"actions": ["walk"]} and j["guide"]["action"]["stage"] == "anchor"
        c.post(f"/api/jobs/{r['character']}/{r['job_id']}/settings", json={"guide": None})
        assert c.get(f"/api/jobs/{r['character']}/{r['job_id']}").json()["guide"] is None
