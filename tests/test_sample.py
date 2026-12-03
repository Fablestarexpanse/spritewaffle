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
