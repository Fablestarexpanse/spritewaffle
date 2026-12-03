"""2026-12-03 fixes: plain QA / facing warnings, queue pruning, disk use and deletes, describe anchor."""
import json
import time
from pathlib import Path

import pytest
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import generate, storage
from spritewaffle.core.job import Job
from spritewaffle.core.queue import Queue, Worker
from spritewaffle.qa.checks import plain, review
from spritewaffle.ui.server import create_app, plain_facing_warning


def test_qa_messages_read_as_sentences():
    assert plain("motion pops between frames [(1, 2), (5, 6)]").startswith("The silhouette jumps between frames 1-2, 5-6")
    assert "bigger cell" in plain("sprite touches cell border in frames [2, 3]")
    assert plain("40 colours used > palette 16") == "Uses 40 colours; the palette allows 16."
    assert "loop visibly jumps" in plain("loop seam 0.40 vs median step 0.10")
    assert plain("odd new message") == "Odd new message"
    r = review({"status": "pass", "errors": [], "warnings": ["motion pops between frames [(1, 2)]"], "frame_count": 4})
    assert r["classification"] == "warn" and r["summary"][0].startswith("The silhouette jumps")


def test_old_asymmetry_warning_is_shown_with_plain_numbers():
    old = "anchor is asymmetric ({'silhouette': 0.16734365700084586, 'color': 0.15786681226282312, 'asymmetric': True}); x"
    assert plain_facing_warning(old) == "anchor is asymmetric (silhouette 0.17, colour 0.16); x"
    assert plain_facing_warning("other warning") == "other warning"


def test_worker_prunes_old_finished_tasks_and_ignores_missing_dependencies(tmp_path):
    q = Queue(tmp_path)
    j = Job.create("a", "b", base=tmp_path)
    old = q.submit(j.root, "qa", {"facing": "S", "action": "walk"})
    q.update(old["id"], status="done", finished=time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(time.time() - 9 * 86400)))
    new = q.submit(j.root, "qa", {"facing": "S", "action": "walk"})
    q.update(new["id"], status="done", finished=time.strftime("%Y-%m-%dT%H:%M:%S"))
    failed = q.submit(j.root, "qa", {"facing": "S", "action": "walk"})
    q.update(failed["id"], status="failed", finished="2020-01-01T00:00:00")
    assert q.prune() == 1
    ids = {t["id"] for t in q.list()}
    assert old["id"] not in ids and new["id"] in ids and failed["id"] in ids      # failed stay until cleared
    later = q.submit(j.root, "qa", {"facing": "S", "action": "walk"}, after=[new["id"]])
    q.clear()                                                                       # its dependency file goes
    ok, why = Worker(q, lock=False)._ready(q.get(later["id"]))
    assert ok and why is None


def _job_tree(base: Path, rel: str, mb: int = 1):
    root = base / rel
    (root / "02_facings" / "takes").mkdir(parents=True)
    (root / "job.json").write_text("{}")
    (root / "02_facings" / "takes" / "t.png").write_bytes(b"x" * mb * 1000)
    return root


def test_disk_use_and_permanent_deletes_stay_in_their_folders(tmp_path):
    a = _job_tree(tmp_path, "_archive/orc/o1", 5)
    _job_tree(tmp_path, "hero/h1")
    (tmp_path / "_backup" / "old").mkdir(parents=True)
    (tmp_path / "_backup" / "old" / "f.bin").write_bytes(b"x" * 3000)
    u = storage.usage(tmp_path)
    assert [e["id"] for e in u["archived"]] == ["orc/o1"] and u["backups"][0]["id"] == "old"
    assert u["jobs"][0]["id"] == "hero/h1" and u["jobs"][0]["takes_bytes"] == 1000
    for bad in ("../hero/h1", "orc", "orc/../../hero/h1"):
        with pytest.raises((ValueError, FileNotFoundError)):
            storage.delete_archived(bad, tmp_path)
    with pytest.raises(FileNotFoundError):
        storage.delete_archived("hero/h1", tmp_path)                  # not archived: refused
    for bad in ("..", "a/b", ""):
        with pytest.raises(ValueError):
            storage.delete_backup(bad, tmp_path)
    assert storage.delete_archived("orc/o1", tmp_path)["bytes"] == 5002
    assert not a.exists() and not (tmp_path / "_archive" / "orc").exists()
    assert storage.delete_backup("old", tmp_path)["files"] == 1
    r = storage.delete_takes(Job.open(tmp_path / "hero" / "h1"))
    assert r["bytes"] == 1000 and (tmp_path / "hero" / "h1" / "job.json").exists()


def test_disk_use_over_http(tmp_path):
    _job_tree(tmp_path, "_archive/orc/o1")
    with TestClient(create_app(tmp_path, worker=False)) as c:
        assert c.get("/api/storage").json()["archived"][0]["id"] == "orc/o1"
        assert c.post("/api/storage/delete", json={"kind": "archived", "id": "../x"}).status_code == 400
        assert c.post("/api/storage/delete", json={"kind": "archived", "id": "orc/o1"}).json()["deleted"] == "_archive/orc/o1"
        assert 'id="btnDisk"' in c.get("/").text


def test_describe_anchor_writes_the_description(tmp_path, monkeypatch):
    from spritewaffle.prompts import writer
    j = Job.create("hero", "h", base=tmp_path)
    Image.new("RGB", (64, 64), (0, 255, 0)).save(j.root / "01_anchor" / "anchor.png")
    seen = {}
    monkeypatch.setattr(writer, "describe", lambda idea, t, image=None, client=None, seed=0: seen.setdefault("img", image) and "a knight in blue")
    assert generate.describe_anchor(j, client=object()) == "a knight in blue"
    assert j.read_meta()["inputs"]["description"] == "a knight in blue" and seen["img"].name == "anchor.png"
    t = Queue(tmp_path).submit(j.root, "describe", {})
    assert t["resource"] == "gpu"
