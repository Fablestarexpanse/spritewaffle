"""Clean-up tools for any picture, no job needed: remove the background, pixelize, reduce colours, resize.

Each tool is the pipeline's own code (the keyer, the pixelizer, the palette fitter) run on one image.
Nothing is generated and nothing is stored: a picture goes in, a picture comes out."""
from __future__ import annotations

import numpy as np
from PIL import Image

from ..pixel import chroma, palette as palmod, presets, quantize
from ..pixel.color import hex_to_rgb, oklab_to_srgb, srgb_to_oklab
from ..pixel.pipeline import PixelParams, pixelize

TOOLS = ("remove_background", "pixelize", "reduce_colours", "resize")
MAX_PIXELS = 16 * 1024**2
MAX_COLOURS = 64
MAX_SIDE = 4096


def _palette(colours, palette):
    """A fixed colour list from a preset name, or a colour count."""
    if palette:
        return presets.get(palette)
    if type(colours) is not int or not 2 <= colours <= MAX_COLOURS:
        raise ValueError(f"colours must be a whole number from 2 to {MAX_COLOURS}, or name a palette preset")
    return colours


def _reduce(rgba: np.ndarray, colours, palette) -> np.ndarray:
    """Fewer colours at the same size. The background is left alone (nothing is keyed)."""
    wanted = _palette(colours, palette)
    alpha = rgba[..., 3] >= 128
    lab = srgb_to_oklab(rgba[..., :3].astype(float))
    if isinstance(wanted, list):
        rgb = np.array([hex_to_rgb(h) for h in wanted], np.uint8)
        pal = srgb_to_oklab(rgb.astype(float))
    else:
        pal = palmod.fit(lab[None], alpha[None], wanted) if alpha.any() else np.zeros((1, 3))
        rgb = np.clip(np.rint(oklab_to_srgb(pal)), 0, 255).astype(np.uint8)
    index = quantize.assign(lab[None], alpha[None], pal)[0]
    out = np.zeros_like(rgba)
    out[alpha, :3] = rgb[index[alpha]]
    out[alpha, 3] = 255
    return out


def _resize(image: Image.Image, scale) -> Image.Image:
    """Whole steps only, so pixel art stays pixel art: 2 to 8 enlarges, -2 to -8 shrinks by that factor."""
    if type(scale) is not int or not 2 <= abs(scale) <= 8:
        raise ValueError("scale must be a whole number: 2 to 8 to enlarge, -2 to -8 to shrink")
    if scale > 0:
        size = (image.width * scale, image.height * scale)
        if max(size) > MAX_SIDE:
            raise ValueError(f"the result would be {size[0]} x {size[1]}; the largest side allowed is {MAX_SIDE} px")
    else:
        if image.width % -scale or image.height % -scale:
            raise ValueError(f"{image.width} x {image.height} does not divide by {-scale}; pick a factor that divides both sides")
        size = (image.width // -scale, image.height // -scale)
    return image.resize(size, Image.NEAREST)


def run(image: Image.Image, tool: str, *, colours=16, palette: str | None = None, height: int | None = None,
        scale=2) -> tuple[Image.Image, dict]:
    """Run one tool. Returns the new picture and what was done to it."""
    if tool not in TOOLS:
        raise ValueError(f"unknown tool {tool!r}; tools: {', '.join(TOOLS)}")
    if image.width * image.height > MAX_PIXELS:
        raise ValueError("Choose an image with at most 16,777,216 pixels.")
    rgba = np.asarray(image.convert("RGBA"))
    opaque = bool((rgba[..., 3] == 255).all())
    info: dict = {"tool": tool, "from": [image.width, image.height]}
    if tool == "remove_background":
        if not opaque:
            raise ValueError("This picture already has a transparent background.")
        out = Image.fromarray(chroma.remove_specks(chroma.key(rgba[..., :3], despill="edge"), 16))
    elif tool == "pixelize":
        if height is not None and (type(height) is not int or not 8 <= height <= 512):
            raise ValueError("height must be a whole number of pixels from 8 to 512")
        result = pixelize([rgba if not opaque else rgba[..., :3]], PixelParams(palette=_palette(colours, palette), target_height=height))
        if result.grid.source == "fallback" and not height:
            raise ValueError("No pixel grid was found in this picture. Give the sprite height in pixels and it is drawn at that size.")
        out = Image.fromarray(result.rgba(0))
        info.update(grid=result.grid.size, grid_found=result.info.get("grid_source"), background_removed=opaque)
    elif tool == "reduce_colours":
        out = Image.fromarray(_reduce(rgba, colours, palette))
    else:
        out = _resize(image.convert("RGBA"), scale)
    made = np.asarray(out)
    visible = made[made[..., 3] > 0][:, :3]
    info.update(to=[out.width, out.height], colours=int(len(np.unique(visible, axis=0))) if len(visible) else 0)
    if not len(visible):
        raise ValueError("The result came out empty. The picture may be a single flat colour.")
    return out, info


def run_file(source, dest, tool: str, **options) -> dict:
    """The same for files on disk (CLI and MCP). The source is never overwritten."""
    from pathlib import Path
    source, dest = Path(source), Path(dest)
    if dest.resolve() == source.resolve():
        raise ValueError("Write the result to a different file; the original is kept.")
    if dest.suffix.lower() != ".png":
        raise ValueError("The result is a PNG: give a file name ending in .png")
    with Image.open(source) as image:
        image.load()
        out, info = run(image, tool, **options)
    dest.parent.mkdir(parents=True, exist_ok=True)
    out.save(dest)
    return {**info, "file": str(dest)}
