"""Phaser 3 module and Unity component written by the character export (export/engines.py)."""
import json
import shutil
import subprocess

import pytest

from spritewaffle.core import stages
from spritewaffle.export import character as char_export
from test_manifest import _pixel_job


@pytest.fixture
def exported(tmp_path):
    j, prof = _pixel_job(tmp_path)
    for f in ("S", "E", "W"):
        stages.qa(j, prof, f, "walk")
    out = tmp_path / "exp"
    res = char_export.export(j.root, out, "knight", prof.fps, mirror="flip")
    return out, res


def test_helpers_are_written_with_every_animation(exported):
    out, res = exported
    js = (out / "knight_phaser.js").read_text(encoding="utf-8")
    data = json.loads(js.split("export const DATA = ", 1)[1].split(";\nexport const TEXTURES", 1)[0])
    names = {a["name"] for a in data["animations"]}
    assert {"walk_S", "walk_E", "walk_W"} <= names
    w = next(a for a in data["animations"] if a["name"] == "walk_W")
    assert w["flip_x_of"] == "walk_E" and w["frames"] == []          # mirrored: played flipped
    e = next(a for a in data["animations"] if a["name"] == "walk_E")
    assert e["frames"] and all(f["texture"] in {p["key"] for p in data["pages"]} for f in e["frames"])
    assert (out / "SpriteWaffleDirection.cs").exists() and any(p.endswith("knight_phaser.js") for p in res["engines"])


@pytest.mark.skipif(not shutil.which("node"), reason="node not installed")
def test_phaser_module_runs_against_a_fake_scene(exported, tmp_path):
    out, _ = exported
    (tmp_path / "t.mjs").write_text(f"""
import * as k from "{(out / 'knight_phaser.js').as_uri()}";
const loaded = [], anims = {{}};
const scene = {{load: {{atlas: (...a) => loaded.push(a)}}, anims: {{exists: n => n in anims, create: c => anims[c.key] = c}}}};
k.preload(scene, "a/"); k.createAnimations(scene);
const s = {{flip: null, played: null, setFlipX(v) {{ this.flip = v; }}, play(key) {{ this.played = key; }}}};
const r1 = k.play(s, "walk", {{x: -1, y: 0}});
console.log(JSON.stringify({{pages: loaded.length, anims: Object.keys(anims).sort(), r1, flip: s.flip, played: s.played,
  r2: k.facingFor("walk", {{x: 0, y: 1}}), r3: k.facingFor("walk", "SW"), r4: k.facingFor("walk", "NE")}}));
""", encoding="utf-8")
    r = json.loads(subprocess.run(["node", str(tmp_path / "t.mjs")], capture_output=True, text=True, check=True).stdout)
    assert r["pages"] >= 1 and "knight_walk_E" in r["anims"] and "knight_walk_W" not in r["anims"]
    assert r["r1"] == "W" and r["flip"] is True and r["played"] == "knight_walk_E"
    assert r["r2"] == "S"
    assert r["r3"] in ("S", "W") and r["r4"] == "E"         # a facing the export lacks: the nearest it has
