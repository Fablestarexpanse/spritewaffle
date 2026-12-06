import asyncio

import pytest
from fastapi.testclient import TestClient

from spritewaffle.core import storage
from spritewaffle.core.job import Job
from spritewaffle.ui.server import create_app


def test_an_archived_job_comes_back_whole_from_http_cli_and_mcp(tmp_path, monkeypatch, capsys):
    from spritewaffle import cli
    from spritewaffle.mcp_server import build
    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(tmp_path))
    job = Job.create("knight", "one", base=tmp_path)
    (job.root / "01_anchor").mkdir(exist_ok=True)
    (job.root / "01_anchor" / "note.txt").write_text("kept", encoding="utf-8")
    live = tmp_path / "knight" / "one"

    with TestClient(create_app(tmp_path, worker=False)) as client:
        path = "/api/jobs/knight/one"
        client.post(path + "/archive", json={}).raise_for_status()
        assert client.get(path).status_code == 404
        assert client.post("/api/storage/restore", json={"id": "knight/nope"}).status_code == 400
        assert client.post("/api/storage/restore", json={"id": "../knight"}).status_code == 400
        out = client.post("/api/storage/restore", json={"id": "knight/one"}).raise_for_status().json()
        assert out == {"restored": "knight/one", "character": "knight", "job_id": "one"}
        assert client.get(path).status_code == 200
        assert (live / "01_anchor" / "note.txt").read_text(encoding="utf-8") == "kept"
        assert not (tmp_path / "_archive" / "knight").exists()                  # the empty archive folder is gone
        page = client.get("/").text
        assert "data-srestore" in page and "/api/storage/restore" in page

    Job.open(live).archive()
    Job.create("knight", "one", base=tmp_path)                                  # the name is taken again
    with pytest.raises(FileExistsError, match="already in the job list"):
        storage.restore_archived("knight/one", tmp_path)
    assert (tmp_path / "_archive" / "knight" / "one" / "01_anchor" / "note.txt").exists()   # the archived copy is untouched
    live.rename(tmp_path / "knight" / "two")

    assert cli.main(["unarchive", "knight/one"]) == 0
    assert '"restored": "knight/one"' in capsys.readouterr().out
    Job.open(live).archive()
    mcp, _ = build(tmp_path)
    asyncio.run(mcp.call_tool("unarchive_job", {"id": "knight/one"}))
    assert (live / "01_anchor" / "note.txt").exists()
