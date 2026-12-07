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
