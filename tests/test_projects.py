"""Projects: names inside one jobs folder, so the app can show one project's jobs at a time."""
import json

import pytest
from fastapi.testclient import TestClient

from spritewaffle import cli
from spritewaffle.core import project
from spritewaffle.core.job import Job
from spritewaffle.mcp_server import build
from spritewaffle.ui.server import create_app
from test_mcp import call, text


@pytest.fixture
def jobs(tmp_path, monkeypatch):
    monkeypatch.setenv("SPRITEWAFFLE_HOME", str(tmp_path))
    base = tmp_path / "jobs"
    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(base))
    base.mkdir()
    return base


def test_jobs_without_a_project_keep_loading_and_count_as_none(jobs):
    old = Job.create("knight", "j1", base=jobs)
    assert "project" not in old.read_meta()                      # no new field written for "no project"
    assert project.summary(jobs) == {"projects": [], "no_project": 1}


def test_new_job_joins_project_and_variants_follow_their_base(jobs):
    a = Job.create("knight", "j1", base=jobs, project="  Dungeon   game ")
    assert a.read_meta()["project"] == "Dungeon game"
    assert project.names(jobs) == ["Dungeon game"]
    v = Job.create("knight", "v1", base=jobs, base_job=str(a.root))
    assert v.read_meta()["project"] == "Dungeon game"
    assert Job.create("knight", "j2", base=jobs, project="dungeon GAME").read_meta()["project"] == "Dungeon game"


def test_move_and_bad_names(jobs):
    j = Job.create("slash", "j1", base=jobs)
    assert project.move_job(j, "Space game") == "Space game"
    assert project.summary(jobs) == {"projects": [{"name": "Space game", "jobs": 1}], "no_project": 0}
    assert project.move_job(j, "") == "" and "project" not in j.read_meta()
    for bad in ("", "  ", "x" * 61, "a\x07b", 3):
        with pytest.raises(ValueError):
            project.add(jobs, bad)


def test_project_style_and_palette_replace_the_shared_ones(jobs):
    project.set_style(jobs, {"target_engine": "Godot 4"})
    project.set_palette(jobs, ["#000000", "#ffffff"])
    project.add(jobs, "Space")
    assert project.style(jobs, "Space") == {"project_id": "jobs", "project": "Space", "own": False,
                                            "style": project.style(jobs)["style"]}
    assert project.palette(jobs, "Space") == ["#000000", "#ffffff"]
    project.set_style(jobs, {"art_direction": "neon"}, "Space")       # starts from the shared guide
    project.set_palette(jobs, ["#ff00ff"], "Space")
    own = project.style(jobs, "Space")
    assert own["own"] and own["style"]["target_engine"] == "Godot 4" and own["style"]["art_direction"] == "neon"
    assert project.style(jobs)["style"]["art_direction"] == ""        # the shared guide is untouched
    made = Job.create("ship", "j1", base=jobs, project="Space").read_meta()["inputs"]
    assert made["style_guide"]["art_direction"] == "neon" and made["project_palette"] == ["#ff00ff"]
    shared = Job.create("rock", "j1", base=jobs).read_meta()["inputs"]
    assert shared["project_palette"] == ["#000000", "#ffffff"] and "style_guide" in shared
    assert project.set_palette(jobs, None, "Space") == ["#000000", "#ffffff"]   # back to the shared palette
    assert not project.set_style(jobs, None, "Space")["own"]
    with pytest.raises(ValueError, match="Unknown project"):
        project.style(jobs, "Nope")


def test_http_cli_and_mcp_reach_projects(jobs, capsys):
    client = TestClient(create_app(jobs, worker=False))
    assert client.post("/api/projects", json={"name": "Dungeon"}).json() == {"name": "Dungeon"}
    assert client.post("/api/jobs", json={"character": "knight", "project": "Dungeon"}).status_code == 200
    assert client.post("/api/jobs", json={"character": "loose"}).status_code == 200
    assert client.post("/api/jobs", json={"character": "tiles", "asset_type": "tileset", "project": "Dungeon"}).status_code == 200
    listed = {j["character"]: j["project"] for j in client.get("/api/jobs").json()}
    assert listed == {"knight": "Dungeon", "loose": "", "tiles": "Dungeon"}
    got = client.get("/api/projects").json()
    assert [(p["name"], p["jobs"]) for p in got["projects"]] == [("Dungeon", 2)] and got["none"]["jobs"] == 1
    jid = next(j["job_id"] for j in client.get("/api/jobs").json() if j["character"] == "loose")
    assert client.post(f"/api/jobs/loose/{jid}/project", json={"project": "Space"}).json() == {"project": "Space"}
    assert client.post("/api/project/palette", json={"colours": ["#123456"], "project": "Space"}).json()["colours"] == ["#123456"]
    assert client.get("/api/project/palette", params={"project": "Space"}).json() == {"colours": ["#123456"], "project": "Space", "own": True}
    assert client.get("/api/project/palette").json() == {"colours": None}
    assert client.post("/api/jobs", json={"character": "x", "project": "\n"}).status_code == 400

    assert cli.main(["projects"]) == 0
    assert json.loads(capsys.readouterr().out)["projects"] == [{"name": "Dungeon", "jobs": 2}, {"name": "Space", "jobs": 1}]
    assert cli.main(["projects", "move", f"loose/{jid}", ""]) == 0
    assert json.loads(capsys.readouterr().out) == {"project": ""}
    assert cli.main(["project-palette", "--project", "Space"]) == 0
    assert json.loads(capsys.readouterr().out) == {"colours": ["#123456"]}

    m, _ = build(jobs)
    assert text(call(m, "projects", action="create", project_name="Forest")) == {"name": "Forest"}
    assert text(call(m, "projects", action="move", project_name="Forest", character="loose", job_id=jid)) == {"project": "Forest"}
    assert text(call(m, "projects"))["no_project"] == 0
    assert text(call(m, "project_style", project_name="Forest"))["own"] is False
    assert text(call(m, "studio", operation="projects"))["result"]["none"]["jobs"] == 0
