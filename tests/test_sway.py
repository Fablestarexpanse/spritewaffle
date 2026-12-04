"""Wind sway for props (core/sway.py)."""
import asyncio
import json

import numpy as np
import pytest
from PIL import Image

from spritewaffle.core import processing, sway
from spritewaffle.core.job import Job
from spritewaffle.core.profile import GameProfile


def _tree(h=40, w=30):
    f = np.zeros((h + 10, w + 20, 4), np.uint8)
    f[5:h + 5, 23:27] = (90, 60, 30, 255)                      # trunk
    f[5:25, 12:38] = (40, 140, 50, 255)                        # crown
    return f


def test_base_stays_top_moves_and_it_loops():
    f = _tree()
    fr = sway.frames(f, 12, strength=1.0, stiffness=0.3)
    assert len(fr) == 12
    bottom = slice(35, 45)
    assert all(np.array_equal(x[bottom], f[bottom]) for x in fr)                 # stiff base: still
    tops = [np.flatnonzero(x[6, :, 3])[0] for x in fr]
    assert max(tops) - min(tops) >= 2                                             # the crown moves
    colours = lambda x: {tuple(c) for c in x[x[..., 3] > 0][:, :3]}
    assert all(colours(x) <= colours(f) for x in fr)                              # pixel art: no new colours
    assert np.array_equal(sway.frames(f, 12, 1.0)[0], sway.frames(f, 24, 1.0)[0])
    assert all(np.array_equal(x, f) for x in sway.frames(f, 6, strength=0.0))   # no wind: no change


def _prop(tmp_path):
    j = Job.create("tree", "t1", base=tmp_path, asset_type="prop")
    face = np.full((256, 256, 3), (0, 255, 0), np.uint8)
    face[40:220, 118:138] = (90, 60, 30)
    face[40:120, 70:186] = (40, 140, 50)
    (j.root / "02_facings").mkdir(parents=True, exist_ok=True)
    Image.fromarray(face).save(j.root / "02_facings" / "S.png")
    j.set_stage("facings", "approved")
    return j, GameProfile(name="p", cell_size=64, sprite_height_px=40)


def test_make_writes_a_looping_action_that_stays_current(tmp_path):
    j, prof = _prop(tmp_path)
    r = sway.make(j, prof, "S", strength=0.8)
    assert r["sets"] == {"12": 12, "24": 24}
    frames = sorted((j.root / "04_pixel/S/sway/12f/frames").glob("[0-9][0-9][0-9].png"))
    assert len(frames) == 12
    assert json.loads((j.root / "03_actions/S/sway/selection_report.json").read_text())["loop"] is True
    assert processing.status(j, prof, "S", "sway")["status"] == "current"
    assert j.read_meta()["stages"]["action:S/sway"]["status"] == "review"
    sway.make(j, prof, "S", strength=0.8)
    j.update_inputs(sway={"strength": 0.2, "stiffness": 0.3})                      # settings changed, frames not
    assert processing.status(j, prof, "S", "sway")["status"] == "stale"
    with pytest.raises(ValueError):
        sway.make(j, prof, "S", strength=2)


def test_sway_reachable_from_mcp_and_cli(tmp_path, capsys):
    from spritewaffle.mcp_server import build
    j, _ = _prop(tmp_path)
    m, q = build(tmp_path)
    out = asyncio.run(m.call_tool("wind_sway", {"character": "tree", "job_id": "t1", "strength": 0.4}))
    t = json.loads((out[0] if isinstance(out, tuple) else out)[0].text)["tasks"][0]
    assert q.get(t)["stage"] == "sway" and q.get(t)["args"] == {"strength": 0.4}


def test_prop_without_facings_sways_its_approved_anchor_as_S(tmp_path):
    from spritewaffle.core import queue
    j, prof = _prop(tmp_path)
    face = j.root / "02_facings" / "S.png"
    (j.root / "01_anchor").mkdir(parents=True, exist_ok=True)
    face.replace(j.root / "01_anchor" / "anchor.png")           # a sprite-stack prop: anchor only
    assert sway.facings(j) == []                                # anchor not approved yet: refuses
    with pytest.raises(FileNotFoundError):
        sway.make(j, prof, "S")
    j.set_stage("anchor", "approved")
    assert sway.facings(j) == ["S"] and sway.source(j, "E") is None
    sway.make(j, prof, "S")
    assert len(list((j.root / "04_pixel/S/sway/12f/frames").glob("[0-9][0-9][0-9].png"))) == 12
    assert processing.status(j, prof, "S", "sway")["status"] == "current"
    assert "sway" in queue.STAGE_NAMES


def test_sway_task_runs_qa_so_the_animation_export_takes_it(tmp_path):
    from spritewaffle.core.queue import _stages
    from spritewaffle.export import character
    j, prof = _prop(tmp_path)
    _stages()["sway"][1](j, prof, {"strength": 0.5})
    assert (j.root / "05_qa/S/sway/12f/report.json").exists()
    r = character.export(j.root, tmp_path / "out", "tree", lambda a: 12, profile=prof)
    assert "sway" in json.dumps(r)
    from spritewaffle.core.queue import Queue
    redo = Queue(tmp_path).submit_action_pipeline(j.root, "S", "sway", generate=False)
    assert [t["stage"] for t in redo] == ["sway"] and redo[0]["args"] == {"facing": "S"}
