"""Cast height chart (core/cast.py)."""
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import cast
from spritewaffle.core.job import Job
from spritewaffle.ui.server import create_app
from synth import draw_sprite, render


def _job(base, char, t="character"):
    j = Job.create(char, "a", base=base, asset_type=t)
    Image.fromarray(render(draw_sprite(0), scale=8, offset=(60, 40), canvas=(256, 256))).save(j.root / "01_anchor" / "anchor.png")
    return j


def test_chart_lists_people_and_animals_and_warns_when_all_match(tmp_path):
    _job(tmp_path, "knight"); _job(tmp_path, "cat", "animal"); _job(tmp_path, "goblin", "creature")
    Job.create("tiles", "a", base=tmp_path, asset_type="tileset")
    es = cast.entries(tmp_path)
    assert sorted(e["id"] for e in es) == ["cat/a", "goblin/a", "knight/a"]
    assert all(e["height_px"] == 48 and e["source"].startswith("anchor") for e in es)
    assert "people and animals alike" in cast.warnings(es)[0]
    p = cast.render(tmp_path, tmp_path / "c.png")
    assert Image.open(p).width > 3 * 46
    with TestClient(create_app(tmp_path, worker=False)) as c:
        assert len(c.get("/api/cast").json()["entries"]) == 3
        assert c.get("/api/cast.png").headers["content-type"] == "image/png"
        assert 'id="btnCast"' in c.get("/").text
