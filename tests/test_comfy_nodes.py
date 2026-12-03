"""Our ComfyUI node pack: the nodes run on plain tensors, and the installer only ever replaces its own folder."""
import importlib.util
import json
import sys

import numpy as np
import pytest

try:
    import torch
except ImportError:                       # our venv has no torch: a numpy stand-in with the calls the nodes use
    import types
    torch = types.ModuleType("torch")
    torch.from_numpy, torch.cat, torch.ones, torch.equal = np.asarray, np.concatenate, np.ones, np.array_equal
    sys.modules["torch"] = torch

from spritewaffle import comfy_nodes  # noqa: E402


def _load(path):
    spec = importlib.util.spec_from_file_location("sw_pack_" + str(abs(hash(str(path)))), path / "__init__.py",
                                                  submodule_search_locations=[str(path)])
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _sprite(bg=(0, 255, 0), scale=4):
    """A 16x24 two-colour figure blown up by `scale` with soft resampling, on a flat background."""
    art = np.zeros((24, 16, 3), np.uint8) + np.array(bg, np.uint8)
    art[4:22, 4:12] = (180, 40, 40)
    art[2:8, 5:11] = (240, 200, 160)
    big = np.kron(art, np.ones((scale, scale, 1), np.uint8))
    return torch.from_numpy(big.astype(np.float32)[None] / 255.0)


@pytest.fixture(scope="module")
def pack():
    return _load(comfy_nodes.PACK)


def test_pixelize_green_gives_real_size_alpha_and_info(pack):
    node = pack.NODE_CLASS_MAPPINGS["SpriteWafflePixelize"]()
    img = torch.cat([_sprite(), _sprite()])
    pixels, mask, preview, info = node.run(img, "green", 24, 0, 8, "none", "none", True, 4, 24)
    assert pixels.shape[0] == 2 and pixels.shape[-1] == 3
    assert pixels.shape[1] < img.shape[1]                     # really downscaled
    assert mask.shape == pixels.shape[:3]
    assert float(mask[0, 0, 0]) == 1.0                        # background corner is transparent (1 = transparent)
    assert float(mask.min()) == 0.0                           # some opaque sprite
    assert preview.shape[1] == pixels.shape[1] * 4
    meta = json.loads(info)
    assert meta["frames"] == 2 and len(meta["palette"]) <= 8
    assert torch.equal(pixels[0], pixels[1])                  # same input, same grid and palette


def test_border_background_keeps_inner_same_colour(pack):
    rgb = np.full((40, 40, 3), 30, np.uint8)
    rgb[5:35, 5:35] = (200, 200, 60)
    rgb[15:25, 15:25] = 30                                    # background colour INSIDE the sprite
    alpha = pack.nodes.border_cutout(rgb, 10)
    assert alpha[0, 0] == 0 and alpha[10, 10] == 255
    assert alpha[20, 20] == 255                               # not connected to the border: kept


def test_mask_input_and_preset_palette(pack):
    node = pack.NODE_CLASS_MAPPINGS["SpriteWafflePixelize"]()
    img = _sprite(bg=(90, 90, 90))
    m = torch.ones(img.shape[:3])
    m[:, 8:88, 16:48] = 0                                     # opaque where the figure is
    pixels, mask, _, info = node.run(img, "mask", 24, 4, 16, "pico8", "none", False, 1, 24, mask=m, trim=False)
    assert pixels.shape[1:3] == (24, 16)                      # pixel_size 4 forced
    assert float(mask[0, 0, 0]) == 1.0
    from spritewaffle.pixel import presets
    allowed = {h.lower() for h in presets.get("pico8")}
    assert set(json.loads(info)["palette"]) <= allowed


def test_background_node(pack):
    img, mask = pack.NODE_CLASS_MAPPINGS["SpriteWaffleBackground"]().run(_sprite(), "green", 24)
    assert img.shape == _sprite().shape and float(mask[0, 0, 0]) == 1.0 and float(mask[0, 40, 32]) == 0.0


def test_install_vendors_pixel_and_refuses_foreign_folder(tmp_path):
    cn = tmp_path / "ComfyUI" / "custom_nodes"
    cn.mkdir(parents=True)
    r = comfy_nodes.install(tmp_path / "ComfyUI")
    dest = cn / comfy_nodes.NAME
    assert r["installed"] and (dest / "sw_pixel" / "pipeline.py").exists() and (dest / comfy_nodes.MARKER).exists()
    assert not list(dest.rglob("__pycache__"))
    assert comfy_nodes.status(cn)["up_to_date"]
    mod = _load(dest)                                         # the installed copy imports its vendored pixelizer
    assert mod.nodes.pixelize.__module__.endswith("sw_pixel.pipeline")
    comfy_nodes.install(cn)                                   # refresh our own folder: fine
    other = tmp_path / "B" / "custom_nodes" / comfy_nodes.NAME
    other.mkdir(parents=True)
    (other / "keep.txt").write_text("x")
    with pytest.raises(FileExistsError):
        comfy_nodes.install(other.parent)
    assert (other / "keep.txt").exists()
    assert comfy_nodes.status(other.parent)["ours"] is False


def test_custom_nodes_needs_a_place(tmp_path, monkeypatch):
    monkeypatch.delenv("SPRITEWAFFLE_COMFY_DIR", raising=False)
    with pytest.raises(ValueError):
        comfy_nodes.custom_nodes(None)
    with pytest.raises(FileNotFoundError):
        comfy_nodes.custom_nodes(tmp_path)


def test_trim_one_box_for_the_batch(pack):
    a = np.zeros((10, 10, 4), np.uint8)
    b = a.copy()
    a[2, 3, 3] = 255
    b[6, 7, 3] = 255
    out = pack.nodes.trim_batch([a, b])
    assert out[0].shape == out[1].shape == (7, 7, 4)          # rows 1..7, cols 2..8
    assert out[0][1, 1, 3] == 255 and out[1][5, 5, 3] == 255
