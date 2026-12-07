"""Agent redraw: concept art redrawn as pixel art by placing pixels (core, HTTP, CLI, MCP)."""
import asyncio
import json

import numpy as np
import pytest
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle import cli
from spritewaffle.core import redraw
from spritewaffle.mcp_server import build
from spritewaffle.ui.server import create_app

PALETTE = ["#101020", "#808090", "#f0f0ff"]


def _concept(tmp_path):
    """A 64 x 48 picture: dark ground with a grey block that has a light top edge."""
    art = np.zeros((48, 64, 3), np.uint8)
    art[...] = (16, 16, 32)
    art[8:40, 16:48] = (128, 128, 144)
    art[8:12, 16:48] = (240, 240, 255)
    path = tmp_path / "concept.png"
    Image.fromarray(art).save(path)
    return path


def test_start_draw_view_finish(tmp_path):
    concept = _concept(tmp_path)
    info = redraw.start(concept, "block", 8, 8, box=[16, 8, 48, 40], palette=PALETTE, base=tmp_path)
    assert info["rows"] == ["........"] * 8 and info["palette_key"]["1"] == "#808090" and info["filled"] == 0

    info = redraw.draw("block", [
        {"op": "rect", "x": 0, "y": 0, "w": 8, "h": 8, "c": 1},
        {"op": "line", "x1": 0, "y1": 0, "x2": 7, "y2": 0, "c": 2},
        {"op": "rows", "y": 6, "x": 3, "rows": ["0 .", "00"]},          # a space leaves the pixel, '.' clears it
        {"op": "set", "x": 0, "y": 7, "c": "."},
    ], tmp_path)
    assert info["rows"][0] == "22222222" and info["rows"][6] == "11101.11" and info["rows"][7] == ".1100111"
    assert info["passes"] == 1 and info["filled"] == 62

    info = redraw.draw("block", [{"op": "fill", "x": 7, "y": 7, "c": 0}, {"op": "mirror", "axis": "x"},
                                 {"op": "replace", "from": 2, "to": 0}], tmp_path)
    assert info["rows"][0] == "00000000" and all(r == r[::-1] for r in info["rows"])

    sheet = redraw.view("block", tile=True, base=tmp_path)
    assert sheet.mode == "RGB" and sheet.width > 8 * 48 * 2                  # crop and canvas side by side, enlarged

    done = redraw.finish("block", tmp_path / "out" / "block.png", tmp_path)
    assert done["status"] == "finished" and Image.open(tmp_path / "out" / "block.png").size == (8, 8)
    assert [m["name"] for m in redraw.list_all(tmp_path)] == ["block"]
    with pytest.raises(ValueError, match="finished"):
        redraw.draw("block", [{"op": "clear"}], tmp_path)


def test_palette_from_the_piece_and_a_rough_start(tmp_path):
    info = redraw.start(_concept(tmp_path), "rough", 16, 12, colours=3, rough=True, base=tmp_path)
    assert len(info["palette"]) == 3 and info["filled"] == 16 * 12
    assert "?" not in "".join(info["rows"])                                  # every pixel is a palette colour
    assert info["rows"][0][0] == "0" and info["rows"][2][8] == "2"           # dark ground, light top edge


def test_what_it_refuses(tmp_path):
    concept = _concept(tmp_path)
    for bad, match in [(dict(name="Bad Name"), "name"), (dict(width=2), "width"), (dict(height=999), "height"),
                       (dict(box=[0, 0, 900, 10]), "box"), (dict(palette=["#ffffff"]), "2 to 36"),
                       (dict(palette=["#ffffff", "nope"]), "hex"), (dict(colours=99), "colours")]:
        args = dict(name="x", width=8, height=8) | bad
        with pytest.raises(ValueError, match=match):
            redraw.start(concept, args.pop("name"), args.pop("width"), args.pop("height"), base=tmp_path, **args)
    with pytest.raises(ValueError, match="could not read"):
        redraw.start(tmp_path / "missing.png", "x", 8, 8, base=tmp_path)
    assert not (tmp_path / "_redraws").exists()                              # a refused start leaves nothing behind

    redraw.start(concept, "x", 8, 8, palette=PALETTE, base=tmp_path)
    with pytest.raises(ValueError, match="already exists"):
        redraw.start(concept, "x", 8, 8, palette=PALETTE, base=tmp_path)
    with pytest.raises(ValueError, match="empty"):
        redraw.finish("x", base=tmp_path)
    for ops, match in [([{"op": "set", "x": 8, "y": 0, "c": 0}], "op 2: x"), ([{"op": "set", "x": 0, "y": 0, "c": 3}], "palette index"),
                       ([{"op": "rows", "y": 7, "rows": ["0", "0"]}], "run past"), ([{"op": "spray"}], "unknown op"), ([], "ops")]:
        with pytest.raises(ValueError, match=match):
            redraw.draw("x", [{"op": "rect", "x": 0, "y": 0, "w": 8, "h": 8, "c": 1}, *ops] if ops else ops, tmp_path)
    assert redraw.read("x", tmp_path)["filled"] == 0                         # a bad op draws nothing, even after good ones
    with pytest.raises(ValueError, match="no redraw"):
        redraw.read("nope", tmp_path)


def test_http_cli_and_mcp(tmp_path, monkeypatch, capsys):
    concept = _concept(tmp_path)
    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(tmp_path))
    with TestClient(create_app(tmp_path, worker=False)) as client:
        made = client.post("/api/redraws", json={"image": str(concept), "name": "web", "width": 8, "height": 8, "palette": PALETTE})
        assert made.status_code == 200 and made.json()["filled"] == 0
        drawn = client.post("/api/redraws/web/draw", json={"ops": [{"op": "rect", "x": 1, "y": 1, "w": 6, "h": 6, "c": 2}]})
        assert drawn.json()["filled"] == 36 and client.get("/api/redraws/web").json()["passes"] == 1
        for path in ("/api/redraws/web/view.png?tile=true", "/api/redraws/web/canvas.png"):
            assert client.get(path).headers["content-type"] == "image/png"
        assert client.post("/api/redraws/web/draw", json={"ops": [{"op": "nope"}]}).status_code == 400
        assert client.post("/api/redraws", json={"image": str(concept), "name": "web", "width": 8, "height": 8}).status_code == 400
        assert client.post("/api/redraws/web/finish").json()["status"] == "finished"
        assert [m["name"] for m in client.get("/api/redraws").json()] == ["web"]
        assert client.get("/api/jobs").json() == []                          # a redraw is not a job

    ops = tmp_path / "ops.json"
    ops.write_text(json.dumps([{"op": "rect", "x": 0, "y": 0, "w": 8, "h": 8, "c": 0}]), encoding="utf-8")
    assert cli.main(["redraw", "start", str(concept), "term", "--width", "8", "--height", "8", "--palette", "#101020,#f0f0ff"]) == 0
    assert cli.main(["redraw", "draw", "term", str(ops)]) == 0
    assert cli.main(["redraw", "view", "term", str(tmp_path / "side.png")]) == 0 and (tmp_path / "side.png").exists()
    assert cli.main(["redraw", "finish", "term", "--out", str(tmp_path / "term.png")]) == 0
    capsys.readouterr()
    assert cli.main(["redraw", "list"]) == 0 and "term" in capsys.readouterr().out

    mcp, _ = build(tmp_path)
    call = lambda tool, **args: asyncio.run(mcp.call_tool(tool, args))
    call("redraw", action="start", image=str(concept), name="agent", width=8, height=8, palette=PALETTE)
    call("redraw", action="draw", name="agent", ops=[{"op": "rows", "y": 0, "rows": ["01210"]}])
    assert redraw.read("agent", tmp_path)["rows"][0] == "01210..."
    picture = call("redraw_view", name="agent")
    assert "ImageContent" in repr(picture)
    call("redraw", action="add_colours", name="agent", add=["#ff0000"])
    call("redraw", action="draw", name="agent", ops=[{"op": "set", "x": 7, "y": 7, "c": 3}])
    call("redraw", action="undo", name="agent")
    call("redraw", action="to_job", name="agent", character="drawn", job_id="a1")
    assert (tmp_path / "drawn" / "a1" / "01_anchor" / "anchor.png").exists()
    with TestClient(create_app(tmp_path, worker=False)) as client:
        assert client.post("/api/redraws/agent/undo").status_code == 400            # finished by to_job
        made = client.post("/api/redraws/web/job", json={"character": "tiles", "kind": "tileset", "tile": 8})
        assert made.json()["kind"] == "tileset" and client.get("/api/jobs/tiles/" + made.json()["job_id"]).status_code == 200
        assert client.post("/api/redraws/web/job", json={"character": "x", "kind": "tileset", "tile": 3}).status_code == 400
    assert cli.main(["redraw", "job", "term", "termjob", "--asset-type", "prop"]) == 0


def test_undo_and_more_colours(tmp_path):
    redraw.start(_concept(tmp_path), "u", 8, 8, palette=PALETTE, base=tmp_path)
    with pytest.raises(ValueError, match="nothing to undo"):
        redraw.undo("u", tmp_path)
    redraw.draw("u", [{"op": "rect", "x": 0, "y": 0, "w": 8, "h": 8, "c": 1}], tmp_path)
    redraw.draw("u", [{"op": "clear"}], tmp_path)
    info = redraw.undo("u", tmp_path)
    assert info["filled"] == 64 and info["passes"] == 1
    assert redraw.undo("u", tmp_path)["filled"] == 0

    info = redraw.add_colours("u", ["#2A7FD4", "#808090"], tmp_path)          # the second is already there
    assert info["palette"] == [*PALETTE, "#2a7fd4"] and info["palette_key"]["3"] == "#2a7fd4"
    assert redraw.draw("u", [{"op": "set", "x": 0, "y": 0, "c": 3}], tmp_path)["rows"][0][0] == "3"
    for colours, match in [(["#808090"], "already"), (["blue"], "hex"), ([f"#0000{i:02x}" for i in range(40)], "at most")]:
        with pytest.raises(ValueError, match=match):
            redraw.add_colours("u", colours, tmp_path)


def test_a_redraw_becomes_a_sprite_job_or_a_tileset(tmp_path):
    from spritewaffle.core import tileset
    from spritewaffle.core.job import Job
    concept = _concept(tmp_path)
    redraw.start(concept, "ship", 8, 12, palette=PALETTE, base=tmp_path)
    redraw.draw("ship", [{"op": "rect", "x": 2, "y": 1, "w": 4, "h": 10, "c": 1}], tmp_path)
    made = redraw.to_job("ship", "scout", "sprite", asset_type="prop", project="Space", base=tmp_path)
    job = Job(tmp_path / "scout" / made["job_id"])
    meta = job.read_meta()
    assert meta["stages"]["anchor"]["status"] == "review"                                     # waits for a person
    anchor = np.array(Image.open(job.root / "01_anchor" / "anchor.png"))
    assert anchor.shape == (2048, 2048, 3) and tuple(anchor[0, 0]) == (0, 255, 0)
    figure = (anchor != (0, 255, 0)).any(-1)
    ys, xs = np.nonzero(figure)
    assert (ys.max() - ys.min() + 1, xs.max() - xs.min() + 1) == (10 * 92, 4 * 92)            # whole-step enlargement
    assert len(np.unique(anchor[figure], axis=0)) == 1                                        # no blended pixels
    read = redraw.read("ship", tmp_path)
    assert read["job"] == f"scout/{made['job_id']}" and read["status"] == "finished"

    redraw.start(concept, "floor", 16, 8, palette=PALETTE, base=tmp_path)
    redraw.draw("floor", [{"op": "rect", "x": 0, "y": 0, "w": 16, "h": 8, "c": 2}], tmp_path)
    made = redraw.to_job("floor", "deck", "tileset", base=tmp_path)
    sheet = tileset.inspect(Job(tmp_path / "deck" / made["job_id"]))["tileset"]
    assert (sheet["grid"]["columns"], sheet["grid"]["rows"], sheet["grid"]["tile_width"]) == (2, 1, 8)

    for args, match in [(dict(kind="poster"), "kind"), (dict(asset_type="effect"), "asset_type"), (dict(character="_x"), "plain"),
                        (dict(kind="tileset", tile=5), "does not divide"), (dict(job_id=made["job_id"], character="deck"), "already exists")]:
        with pytest.raises(ValueError, match=match):
            redraw.to_job("floor", **({"character": "new"} | args), base=tmp_path)
    assert not (tmp_path / "new").exists()                                                    # a refusal makes no job


def _job_with_anchor(tmp_path, character="knight", job_id="j1"):
    """A sprite job whose anchor is a 40 x 80 blue block with a red top, on the green canvas."""
    from spritewaffle.core.job import Job
    job = Job.create(character, job_id, tmp_path, asset_type="character")
    art = np.zeros((256, 256, 3), np.uint8)
    art[...] = (0, 255, 0)
    art[100:180, 108:148] = (40, 60, 200)
    art[100:120, 108:148] = (200, 40, 40)
    Image.fromarray(art).save(job.stage_dir("01_anchor") / "anchor.png")
    job.set_stage("anchor", "approved")
    return job


def test_a_jobs_anchor_is_redrawn_and_put_back_for_review(tmp_path):
    job = _job_with_anchor(tmp_path)
    before = (job.root / "01_anchor" / "anchor.png").read_bytes()
    info = redraw.anchor_start("knight", "j1", height=16, colours=2, base=tmp_path)
    assert (info["name"], info["width"], info["height"], info["filled"]) == ("knight-j1-px", 8, 16, 0)   # width follows the shape
    assert len(info["palette"]) == 2 and not any(h == "#00ff00" for h in info["palette"])       # the green is keyed away first
    crop = Image.open(tmp_path / "_redraws" / "knight-j1-px" / "crop.png")
    assert crop.mode == "RGBA" and crop.size == (40, 80)                                         # the figure, not the canvas
    assert (job.root / "01_anchor" / "anchor.png").read_bytes() == before                        # opening changes nothing
    assert job.read_meta()["stages"]["anchor"]["status"] == "approved"
    assert redraw.anchor_start("knight", "j1", height=16, colours=2, base=tmp_path)["name"] == "knight-j1-px2"
    assert [m["name"] for m in redraw.for_job("knight", "j1", tmp_path)] == ["knight-j1-px2", "knight-j1-px"] or \
        {m["name"] for m in redraw.for_job("knight", "j1", tmp_path)} == {"knight-j1-px", "knight-j1-px2"}

    with pytest.raises(ValueError, match="empty"):
        redraw.anchor_use("knight-j1-px", base=tmp_path)                                         # nothing drawn: not an anchor
    redraw.draw("knight-j1-px", [{"op": "rect", "x": 1, "y": 0, "w": 6, "h": 16, "c": 1, "fill": True}], tmp_path)
    used = redraw.anchor_use("knight-j1-px", base=tmp_path)
    assert used["character"] == "knight" and used["job_id"] == "j1" and used["kept_take"]
    assert (job.root / "01_anchor" / "takes" / used["kept_take"]).read_bytes() == before         # the old anchor is a take
    stage = job.read_meta()["stages"]["anchor"]
    assert stage["status"] == "review" and stage["source"] == "redraw"                           # a person approves again
    anchor = np.array(Image.open(job.root / "01_anchor" / "anchor.png"))
    assert anchor.shape == (2048, 2048, 3) and tuple(anchor[0, 0]) == (0, 255, 0)
    ys, xs = np.nonzero((anchor != (0, 255, 0)).any(-1))
    assert (ys.max() - ys.min() + 1, xs.max() - xs.min() + 1) == (16 * 57, 6 * 57)               # whole-step enlargement
    assert redraw.read("knight-j1-px", tmp_path)["job"] == "knight/j1"

    concept = _concept(tmp_path)
    redraw.start(concept, "loose", 8, 8, palette=PALETTE, base=tmp_path)
    redraw.draw("loose", [{"op": "set", "x": 1, "y": 1, "c": 1}], tmp_path)
    with pytest.raises(ValueError, match="not opened from a job"):
        redraw.anchor_use("loose", base=tmp_path)
    for character, job_id, match in [("knight", "nope", "no job"), ("..", "j1", "plain"), ("_redraws", "loose", "plain")]:
        with pytest.raises(ValueError, match=match):
            redraw.anchor_start(character, job_id, height=16, colours=2, base=tmp_path)
    from spritewaffle.core.job import Job
    Job.create("bare", "j1", tmp_path, asset_type="prop")
    with pytest.raises(ValueError, match="no anchor"):
        redraw.anchor_start("bare", "j1", height=16, colours=2, base=tmp_path)
    assert redraw.anchor_use("loose", "bare", "j1", base=tmp_path)["kept_take"] is None          # a named job takes any redraw


def test_anchor_redraw_over_http_cli_mcp_and_studio(tmp_path, monkeypatch, capsys):
    from spritewaffle import studio
    _job_with_anchor(tmp_path)
    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(tmp_path))
    assert studio.OPERATIONS["redraw-anchor"] == ("POST", "/api/jobs/{char}/{jid}/anchor_redraw")
    assert studio.OPERATIONS["redraw-to-anchor"] == ("POST", "/api/redraws/{name}/anchor")
    with TestClient(create_app(tmp_path, worker=False)) as client:
        made = client.post("/api/jobs/knight/j1/anchor_redraw", json={"height": 16, "colours": 2, "name": "web"})
        assert made.status_code == 200 and made.json()["width"] == 8
        assert client.post("/api/jobs/knight/j1/anchor_redraw", json={"size": 3}).status_code == 400
        assert client.post("/api/jobs/knight/missing/anchor_redraw", json={"height": 16, "colours": 2}).status_code == 400
        listed = client.get("/api/jobs/knight/j1").json()["anchor_redraws"]
        assert [(r["name"], r["passes"], r["colours"], r["used"]) for r in listed] == [("web", 0, 2, False)]
        assert client.post("/api/redraws/web/anchor", json={}).status_code == 400                # empty canvas
        client.post("/api/redraws/web/draw", json={"ops": [{"op": "rect", "x": 0, "y": 0, "w": 8, "h": 16, "c": 0, "fill": True},
                                                            {"op": "rect", "x": 0, "y": 0, "w": 8, "h": 4, "c": 1, "fill": True}]})
        assert client.post("/api/redraws/web/anchor", json={"oops": 1}).status_code == 400
        assert client.post("/api/redraws/web/anchor", json={}).json()["kept_take"]
        job = client.get("/api/jobs/knight/j1").json()
        assert job["stages"]["anchor"]["status"] == "review" and job["anchor_redraws"][0]["used"] and len(job["anchor_takes"]) == 1

    assert cli.main(["redraw", "anchor", "knight", "j1", "--height", "16", "--colours", "2", "--name", "term"]) == 0
    redraw.draw("term", [{"op": "rect", "x": 0, "y": 0, "w": 8, "h": 16, "c": 0, "fill": True},
                         {"op": "rect", "x": 0, "y": 0, "w": 8, "h": 4, "c": 1, "fill": True}], tmp_path)
    assert cli.main(["redraw", "to-anchor", "term"]) == 0
    capsys.readouterr()

    mcp, _ = build(tmp_path)
    call = lambda tool, **args: asyncio.run(mcp.call_tool(tool, args))
    call("redraw", action="anchor_start", character="knight", job_id="j1", height=16, colours=2, name="agent")
    call("redraw", action="draw", name="agent", ops=[{"op": "rows", "y": 0, "rows": ["0110"]}])
    call("redraw", action="to_anchor", name="agent")
    assert redraw.read("agent", tmp_path)["job"] == "knight/j1"
    from spritewaffle.core.job import Job
    assert Job(tmp_path / "knight" / "j1").read_meta()["stages"]["anchor"]["status"] == "review"   # never approved by a tool
