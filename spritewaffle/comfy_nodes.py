"""Our ComfyUI node pack (comfyui/nodes/spritewaffle_pixel): the SpriteWaffle pixelizer as ComfyUI nodes, for people
who run our workflows in ComfyUI itself. Installing copies the pack into ComfyUI's custom_nodes and vendors
spritewaffle/pixel beside it (as sw_pixel), so ComfyUI needs nothing pip-installed. Only a folder carrying our
marker file is ever overwritten; ComfyUI must be restarted to load new nodes."""
from __future__ import annotations

import json
import os
import shutil
from pathlib import Path

from . import __version__

REPO = Path(__file__).resolve().parent.parent
PACK = REPO / "comfyui" / "nodes" / "spritewaffle_pixel"
PIXEL = Path(__file__).resolve().parent / "pixel"
NAME = "spritewaffle_pixel"
MARKER = ".spritewaffle_pack.json"
NODES = ("SpriteWafflePixelize", "SpriteWaffleBackground", "SpriteWaffleSaveSprite")


def custom_nodes(comfy: str | Path | None = None) -> Path:
    """ComfyUI's custom_nodes folder from a ComfyUI folder, a custom_nodes folder, or SPRITEWAFFLE_COMFY_DIR."""
    comfy = comfy or os.environ.get("SPRITEWAFFLE_COMFY_DIR")
    if not comfy:
        raise ValueError("say where ComfyUI is (its folder or its custom_nodes folder), or set SPRITEWAFFLE_COMFY_DIR")
    p = Path(comfy)
    if p.name != "custom_nodes":
        p = p / "custom_nodes"
    if not p.is_dir():
        raise FileNotFoundError(f"no custom_nodes folder at {p}")
    return p


def status(comfy: str | Path | None = None) -> dict:
    dest = custom_nodes(comfy) / NAME
    if not dest.exists():
        return {"installed": False, "path": str(dest), "current": __version__}
    try:
        mark = json.loads((dest / MARKER).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {"installed": True, "ours": False, "path": str(dest), "current": __version__}
    return {"installed": True, "ours": True, "path": str(dest), "version": mark.get("version"),
            "current": __version__, "up_to_date": mark.get("version") == __version__}


def install(comfy: str | Path | None = None) -> dict:
    """Copy (or refresh) the pack into custom_nodes. Refuses a same-named folder that is not ours."""
    if not PACK.is_dir():
        raise FileNotFoundError(f"node pack not found: {PACK} (needs a source checkout)")
    dest = custom_nodes(comfy) / NAME
    if dest.exists():
        if not (dest / MARKER).exists():
            raise FileExistsError(f"{dest} exists and is not a SpriteWaffle install; move it away first")
        shutil.rmtree(dest)
    shutil.copytree(PACK, dest, ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    shutil.copytree(PIXEL, dest / "sw_pixel", ignore=shutil.ignore_patterns("__pycache__", "*.pyc"))
    (dest / MARKER).write_text(json.dumps({"version": __version__, "nodes": list(NODES)}, indent=2), encoding="utf-8")
    return {"installed": True, "path": str(dest), "version": __version__, "nodes": list(NODES),
            "note": "restart ComfyUI to load the nodes (category: SpriteWaffle)"}
