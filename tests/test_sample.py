"""The shipped sample project (spritewaffle/sample.py)."""
from fastapi.testclient import TestClient

from spritewaffle import sample
from spritewaffle.core import manifest
from spritewaffle.core.job import Job
from spritewaffle.ui.server import create_app


def test_sample_installs_once_and_opens(tmp_path):
    r = sample.install(tmp_path)
    assert r["installed"] == ["knight/sample"] and r["open"] == "knight/sample"
    j = Job.open(tmp_path / "knight" / "sample")
    assert j.read_meta()["stages"]["facings"]["status"] == "approved"
    assert len(list((j.root / "02_facings").glob("*.png"))) == 8
    m = manifest.build(j)
    assert any(a["action"] == "walk" for a in m["animations"])
    (j.root / "note.txt").write_text("mine")
    assert sample.install(tmp_path)["installed"] == []            # never overwrites
    assert (j.root / "note.txt").exists()
    with TestClient(create_app(tmp_path / "other", worker=False)) as c:
        assert c.post("/api/sample").json()["open"] == "knight/sample"
        assert c.get("/api/jobs/knight/sample").json()["inputs"]["sample"] is True


def test_sample_clips_show_on_the_animations_tab(tmp_path):
    """The sample ships finished frames (04_pixel) but no raw renders (03_actions): its clips must still be listed."""
    sample.install(tmp_path)
    assert not (tmp_path / "knight" / "sample" / "03_actions").exists()
    with TestClient(create_app(tmp_path, worker=False)) as c:
        acts = c.get("/api/jobs/knight/sample").json()["actions"]
    assert {(a["facing"], a["action"]) for a in acts} >= {("E", "walk"), ("S", "idle")}
    assert all(not a["has_clip"] and a["sets"]["12f"]["has_frames"] and a["sets"]["12f"]["frames"] for a in acts)
