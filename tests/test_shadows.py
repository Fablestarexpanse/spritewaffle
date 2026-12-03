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
