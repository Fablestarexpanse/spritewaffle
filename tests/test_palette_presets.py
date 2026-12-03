"""Named palette presets (pixel/presets.py)."""
import re

import pytest
from fastapi.testclient import TestClient

from spritewaffle.core import job_palette
from spritewaffle.core.job import Job
from spritewaffle.pixel import presets
from spritewaffle.pixel.color import hex_to_rgb, srgb_to_oklab
from spritewaffle.ui.server import create_app


def test_every_preset_is_valid_hex_and_named():
    for p in presets.names():
        cols = presets.get(p["id"])
        assert cols and len(cols) == p["colours"] and all(re.fullmatch(r"#[0-9a-f]{6}", c) for c in cols)
        assert len(set(cols)) == len(cols)
    assert presets.get("pico8")[8] == "#ff004d" and len(presets.get("gameboy")) == 4
    with pytest.raises(ValueError):
        presets.get("nope")


def test_own_ramps_run_dark_to_light_and_shift_hue():
    r = presets.ramp(140, 4)
    L = [float(srgb_to_oklab(__import__("numpy").array(hex_to_rgb(c), float))[0]) for c in r]
    assert L == sorted(L) and L[-1] - L[0] > 0.4


def test_preset_becomes_the_job_palette_over_http(tmp_path):
    Job.create("hero", "h", base=tmp_path)
    with TestClient(create_app(tmp_path, worker=False)) as c:
        assert any(p["id"] == "db16" for p in c.get("/api/palette_presets").json())
        r = c.post("/api/jobs/hero/h/palette", json={"op": "preset", "name": "db16"})
        assert r.status_code == 200
        assert c.post("/api/jobs/hero/h/palette", json={"op": "preset", "name": "x"}).status_code == 400
    p = job_palette.get(Job.open(tmp_path / "hero" / "h"))
    assert p["colours"][0] == "#140c1c" and "DawnBringer" in p["source"]
