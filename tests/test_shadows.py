"""Floor shadows per frame (core/shadows.py)."""
import numpy as np
import pytest
from PIL import Image

from spritewaffle.core import alignment, manifest, shadows
from spritewaffle.export import character as char_export
from test_manifest import _pixel_job


def test_shadow_lies_on_the_floor_and_leans_with_the_slant():
    f = np.zeros((40, 40, 4), np.uint8)
    f[10:30, 18:22, 3] = 255                                   # a 20 px tall post standing on y = 30
    s = shadows.cast(f, squash=0.3, slant=0.5, opacity=0.5)
    ys, xs = np.nonzero(s[..., 3])
    assert ys.max() <= 30 and ys.min() >= 30 - 0.3 * 20 - 2     # flat: about 6 px tall
    assert xs.max() >= 22 + 8                                    # leans right by about half the height
    assert set(np.unique(s[..., 3])) <= {0, 127}                 # hard, one alpha
    left = shadows.cast(f, slant=-0.5)
    assert np.nonzero(left[..., 3])[1].min() <= 18 - 8
    assert shadows.cast(np.zeros((8, 8, 4), np.uint8))[..., 3].max() == 0


def test_settings_are_checked():
    class J:
        def __init__(self): self.i = {}
        def read_meta(self): return {"inputs": self.i}
        def update_inputs(self, **k): self.i.update(k)
    j = J()
    assert shadows.set_settings(j, squash=0.5)["squash"] == 0.5
    with pytest.raises(ValueError):
        shadows.set_settings(j, slant=5)


def test_make_writes_a_shadow_per_frame_into_manifest_and_export(tmp_path):
    j, prof = _pixel_job(tmp_path)
    r = shadows.make(j)
    assert r["frames"] > 0
    frames = [f for a in manifest.read(j)["animations"] for f in a["frames"]]
    assert all(f["shadow"] for f in frames)
    first = sorted((j.root / "04_pixel" / "S" / "walk" / "12f" / "frames").glob("[0-9][0-9][0-9].png"))[0]
    assert alignment.map_path(first, "shadow").exists()
    from spritewaffle.core import stages
    for f in ("S", "E", "W"):
        stages.qa(j, prof, f, "walk")
    out = tmp_path / "exp"
    out.mkdir()
    res = char_export.export(j.root, out, "knight", prof.fps)
    assert res["shadows"]["image"] == "knight_atlas_shadows.png" and (out / "knight_atlas_shadows.json").exists()
    sheet = Image.open(out / "knight_atlas_shadows.png")
    assert sheet.height % 64 == 0


class _Meta:
    def __init__(self): self.i = {}
    def read_meta(self): return {"inputs": self.i}
    def update_inputs(self, **k): self.i.update(k)


def test_light_preset_fills_every_setting_and_numbers_mark_it_custom():
    j = _Meta()
    s = shadows.set_settings(j, light="evening")
    assert s["light"] == "evening" and {k: s[k] for k in shadows.DEFAULTS} == shadows.LIGHTS["evening"]
    assert shadows.settings(j)["slant"] < 0                    # evening sun on the right: shadow to the left
    assert shadows.set_settings(j, opacity=0.2)["light"] == ""  # hand-tuned now
    with pytest.raises(ValueError):
        shadows.set_settings(j, light="moonlight")
    with pytest.raises(ValueError):
        shadows.set_settings(j, blur=9)
    assert shadows.settings(_Meta())["light"] == "" and shadows.settings(_Meta())["blur"] == 1.2   # old jobs unchanged


def test_lights_differ_in_length_side_and_softness():
    f = np.zeros((60, 140, 4), np.uint8)                        # wide: a lamp shadow reaches ~50 px sideways
    f[20:50, 68:72, 3] = 255
    shape = {k: shadows.cast(f, soft=True, **v) for k, v in shadows.LIGHTS.items()}
    span = {k: np.ptp(np.nonzero(a[..., 3])[0]) for k, a in shape.items()}
    assert span["midday"] < span["afternoon"] < span["morning"] and span["afternoon"] < span["lamp_left"]
    assert np.nonzero(shape["morning"][..., 3])[1].max() > 90 and np.nonzero(shape["evening"][..., 3])[1].min() < 50
    soft_grey = shape["grey_day"][..., 3]
    assert len(np.unique(soft_grey)) > 3                       # blurred edge
    hard = shadows.cast(f, soft=False, **shadows.LIGHTS["grey_day"])
    assert len(np.unique(hard[..., 3])) == 2                   # pixel art stays hard whatever the blur


def test_light_reaches_the_task_from_mcp_and_http(tmp_path):
    import asyncio
    import json
    from fastapi.testclient import TestClient
    from spritewaffle.mcp_server import build
    from spritewaffle.ui.server import create_app
    j, _ = _pixel_job(tmp_path)
    m, q = build(tmp_path)
    ch, jid = j.root.parent.name, j.root.name
    out = asyncio.run(m.call_tool("floor_shadows", {"character": ch, "job_id": jid, "light": "lamp_left"}))
    t = json.loads((out[0] if isinstance(out, tuple) else out)[0].text)["tasks"][0]
    assert q.get(t)["args"] == {"light": "lamp_left"}
    with pytest.raises(Exception):
        asyncio.run(m.call_tool("floor_shadows", {"character": ch, "job_id": jid, "light": "disco"}))
    with TestClient(create_app(tmp_path, worker=False)) as c:
        assert set(c.get("/api/shadow_lights").json()) == set(shadows.LIGHTS)
