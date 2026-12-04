"""Texture matched to a character: tiles snap to a copy of that character's palette; the anchor is only
sent to the image model as a style reference when asked."""
import asyncio
import json

import numpy as np
import pytest
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import job_palette
from spritewaffle.core import texture as tx
from spritewaffle.core.job import Job
from spritewaffle.core.profile import resolve
from spritewaffle.mcp_server import build
from spritewaffle.ui.server import create_app
from tests.test_texture import FakeComfy

KNIGHT = ["#101010", "#c03020", "#3050c0", "#e0c090"]


def _knight(tmp_path, approved=True):
    k = Job.create("knight", "k1", base=tmp_path)
    (k.root / "01_anchor").mkdir(parents=True, exist_ok=True)
    Image.new("RGB", (64, 64), (0, 255, 0)).save(k.root / "01_anchor" / "anchor.png")
    job_palette.save(k, KNIGHT, "test")
    if approved:
        k.set_stage("anchor", "approved")
    return k


def _tex(tmp_path, **kw):
    j = Job.create("cobble", "t1", base=tmp_path, asset_type=tx.TYPE, style="pixel")
    tx.configure(j, description="mossy cobblestone ground", tile_size=16, variants=2, **kw)
    return j


def test_match_snaps_tiles_to_the_characters_palette_and_keeps_a_copy(tmp_path):
    k = _knight(tmp_path)
    j = _tex(tmp_path, match="knight/k1", match_extra=0)                     # strict
    s = tx.settings(j)
    assert s["match"] == "knight/k1" and s["palette"] == KNIGHT and s["match_style"] is False
    c = FakeComfy()
    tx.generate(j, client=c, seed=3)
    assert {slot for slot, _ in c.calls} == {"anchor_still"}                  # palette only: plain text render
    tile = np.asarray(Image.open(j.root / "02_facings" / "tile_0.png").convert("RGB"))
    allowed = {tuple(int(h[i:i + 2], 16) for i in (1, 3, 5)) for h in KNIGHT}
    assert {tuple(p) for p in tile.reshape(-1, 3)} <= allowed
    job_palette.save(k, ["#ffffff", "#000000"], "edited later")
    assert tx.settings(j)["palette"] == KNIGHT                               # the copy, not a live link
    tx.configure(j, match="")
    assert tx.settings(j)["match"] == "" and tx.settings(j)["palette"] is None


def test_match_style_sends_the_anchor_as_reference(tmp_path):
    k = _knight(tmp_path)
    j = _tex(tmp_path, match="knight/k1", match_style=True)
    c = FakeComfy()
    tx.generate(j, client=c, seed=1)
    slot, vals = c.calls[0]
    assert slot == "facing_multiref" and vals["ref_images"] == [k.root / "01_anchor" / "anchor.png"]
    assert vals["prompt"].startswith(tx.STYLE_REF) and "Do not draw the character" in vals["prompt"]


def test_match_refuses_unknown_or_unapproved(tmp_path):
    _knight(tmp_path, approved=False)
    j = _tex(tmp_path)
    for bad in ("knight/k1", "nobody/x", "knight"):
        with pytest.raises(ValueError):
            tx.configure(j, match=bad)
    assert tx.characters(tmp_path) == []


def test_match_without_fixed_palette_fits_one_from_stills(tmp_path, monkeypatch):
    k = Job.create("knight", "k1", base=tmp_path)
    k.set_stage("anchor", "approved")
    monkeypatch.setattr(job_palette, "from_stills", lambda job, prof: ["#123456", "#abcdef"])
    assert job_palette.current(k, resolve(k.read_meta().get("profile"))) is None
    assert tx.configure(_tex(tmp_path), match="knight/k1")["palette"] == ["#123456", "#abcdef"]
    assert job_palette.get(k) is None                                        # nothing written to the character


def test_match_api_and_mcp(tmp_path):
    _knight(tmp_path)
    with TestClient(create_app(tmp_path, worker=False)) as c:
        r = c.post("/api/jobs", json={"character": "sand", "asset_type": "texture"}).json()
        path = f"/api/jobs/sand/{r['job_id']}"
        assert c.get(path).json()["match_choices"] == ["knight/k1"]
        assert c.post(path + "/texture", json={"match": "knight/k1"}).json()["palette"] == KNIGHT
        assert c.post(path + "/texture", json={"match": "ghost/g1"}).status_code == 400
    m, _ = build(tmp_path)
    out = asyncio.run(m.call_tool("texture", {"character": "water", "action": "setup", "description": "water",
                                              "match": "knight/k1", "match_style": True}))
    s = json.loads((out[0] if isinstance(out, tuple) else out)[0].text)["settings"]
    assert s["match"] == "knight/k1" and s["match_style"] is True


def test_extra_colours_add_what_the_palette_cannot_draw_shared_by_all_variants(tmp_path):
    _knight(tmp_path)
    j = _tex(tmp_path, match="knight/k1")
    assert tx.settings(j)["match_extra"] == tx.MATCH_EXTRA == 4
    green = np.full((256, 256, 3), (40, 150, 50), np.uint8)
    green[::8] = (192, 48, 32)                                               # a knight red stripe too
    pal = tx.extended_palette([green], {**tx.settings(j), "match_extra": 2})
    assert pal[:4] == KNIGHT and 4 < len(pal) <= 6
    added = [tuple(int(h[i:i + 2], 16) for i in (1, 3, 5)) for h in pal[4:]]
    assert any(g > r + 40 and g > b + 40 for r, g, b in added)               # a green was added
    rep = tx.generate(j, client=FakeComfy(), seed=5)
    used = rep["palette_used"]
    assert used[:4] == KNIGHT and len(used) <= 8
    allowed = {tuple(int(h[i:i + 2], 16) for i in (1, 3, 5)) for h in used}
    for k in (0, 1):                                                         # every variant, one palette
        t = np.asarray(Image.open(j.root / "02_facings" / f"tile_{k}.png").convert("RGB"))
        assert {tuple(p) for p in t.reshape(-1, 3)} <= allowed
    with pytest.raises(ValueError):
        tx.configure(j, match_extra=9)
    tx.configure(j, match_extra=0)
    assert "palette_used" not in tx.retile(j)                                # strict again: no stale list
