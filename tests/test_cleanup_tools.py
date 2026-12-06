import asyncio
import base64
import io

import numpy as np
import pytest
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import cleanup_tools
from spritewaffle.ui.server import create_app


def _picture(scale=8):
    """A 12 x 16 red figure with a blue belt on flat green, drawn at `scale` screen pixels per art pixel."""
    art = np.zeros((24, 20, 3), np.uint8)
    art[...] = (0, 255, 0)
    art[4:20, 4:16] = (200, 40, 40)
    art[10:12, 4:16] = (40, 60, 200)
    noise = np.random.default_rng(1).integers(-6, 7, (24 * scale, 20 * scale, 3))
    big = np.kron(art, np.ones((scale, scale, 1), np.uint8)).astype(int)
    big[np.kron((art != (0, 255, 0)).any(-1), np.ones((scale, scale), bool))] += noise[np.kron((art != (0, 255, 0)).any(-1), np.ones((scale, scale), bool))]
    return Image.fromarray(np.clip(big, 0, 255).astype(np.uint8))


def test_each_tool_does_its_one_job_and_leaves_the_input_alone():
    source = _picture()
    before = source.tobytes()

    cut, info = cleanup_tools.run(source, "remove_background")
    cut = np.asarray(cut)
    assert cut.shape[:2] == (192, 160) and cut[0, 0, 3] == 0 and cut[80, 80, 3] == 255

    small, info = cleanup_tools.run(source, "pixelize", colours=4, height=16)
    assert info["background_removed"] and info["colours"] <= 4 and 14 <= np.asarray(small)[..., 3].any(1).sum() <= 18
    smooth = Image.fromarray(np.dstack([np.tile(np.linspace(0, 255, 96, dtype=np.uint8), (96, 1))] * 3))
    with pytest.raises(ValueError, match="No pixel grid"):
        cleanup_tools.run(smooth, "pixelize")                                             # no grid, no height: say so

    flat, info = cleanup_tools.run(source, "reduce_colours", colours=3)
    assert flat.size == source.size and info["colours"] <= 3
    assert np.asarray(flat)[0, 0, 3] == 255                                               # the background is not keyed

    named, info = cleanup_tools.run(source, "reduce_colours", palette="gameboy")
    assert info["colours"] <= 4

    up, _ = cleanup_tools.run(small, "resize", scale=3)
    assert up.size == (small.width * 3, small.height * 3)
    down, _ = cleanup_tools.run(up, "resize", scale=-3)
    assert down.tobytes() == small.convert("RGBA").tobytes()                              # whole steps round-trip exactly
    assert source.tobytes() == before


def test_bad_requests_are_refused_with_a_reason():
    source = _picture()
    for tool, options in (("sharpen", {}), ("reduce_colours", {"colours": 1}), ("reduce_colours", {"colours": 65}),
                          ("reduce_colours", {"palette": "nope"}), ("resize", {"scale": 1}), ("resize", {"scale": 2.5}),
                          ("resize", {"scale": -7}), ("resize", {"scale": 8 * 8}), ("pixelize", {"height": 4})):
        with pytest.raises(ValueError):
            cleanup_tools.run(source, tool, **options)
    with pytest.raises(ValueError, match="largest side"):
        cleanup_tools.run(Image.new("RGB", (1000, 10)), "resize", scale=8)
    with pytest.raises(ValueError, match="already has a transparent"):
        cleanup_tools.run(Image.new("RGBA", (8, 8)), "remove_background")


def test_tools_are_reachable_from_http_cli_and_mcp(tmp_path, monkeypatch, capsys):
    from spritewaffle import cli
    from spritewaffle.mcp_server import build
    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(tmp_path))
    source = tmp_path / "in.png"
    _picture().save(source)
    with TestClient(create_app(tmp_path, worker=False)) as client:
        body = {"tool": "reduce_colours", "options": {"colours": 3}, "image_data": base64.b64encode(source.read_bytes()).decode()}
        out = client.post("/api/tools/cleanup", json=body).raise_for_status().json()
        assert out["colours"] <= 3 and Image.open(io.BytesIO(base64.b64decode(out["png"]))).size == (160, 192)
        assert client.post("/api/tools/cleanup", json={**body, "tool": "nope"}).status_code == 400
        assert client.post("/api/tools/cleanup", json={**body, "image_data": "not base64!"}).status_code == 400
        assert client.post("/api/tools/cleanup", json={**body, "options": {"path": "C:/x"}}).status_code == 400
        page = client.get("/").text
        assert 'id="btnCleanup"' in page and "function showCleanup" in page

    assert cli.main(["cleanup", "pixelize", str(source), str(tmp_path / "cli.png"), "--colours", "4", "--height", "16"]) == 0
    assert (tmp_path / "cli.png").exists() and '"colours"' in capsys.readouterr().out
    with pytest.raises(ValueError, match="different file"):
        cleanup_tools.run_file(source, source, "resize", scale=2)

    mcp, _ = build(tmp_path)
    asyncio.run(mcp.call_tool("cleanup_image", {"tool": "resize", "image": str(source), "out": str(tmp_path / "mcp.png"), "scale": 2}))
    assert Image.open(tmp_path / "mcp.png").size == (320, 384)
    assert not list(tmp_path.glob("*/*/job.json"))                                         # no job is made
