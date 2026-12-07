"""Size previews for the size pickers: the SpriteWaffle mascot drawn by the pixelizer at an exact
sprite height, standing in its cell (Ronan 2026-12-05: show the actual sprite size with its pixels).

The mascot is one transparent cut-out (ui/static/brand/mascot.png, made from an approved anchor); every
size is pixelized from it on request, so custom sizes work too. Without the cut-out this falls back to
the grey mannequin (core/mannequin.still)."""
from __future__ import annotations

from pathlib import Path

import numpy as np

MASCOT = Path(__file__).resolve().parents[1] / "ui" / "static" / "brand" / "mascot.png"
OVERSAMPLE = 8          # source px per sprite px handed to the pixelizer (a fixed grid, so the height is exact)


def render(height_px: int, cell_px: int, mascot: Path = MASCOT):
    """RGBA PIL image cell_px square: the sprite `height_px` tall, centred, feet 1 px above the bottom."""
    from PIL import Image

    if not 4 <= height_px <= cell_px - 2:
        raise ValueError("the height does not fit the cell")
    if not mascot.exists():
        from . import mannequin
        return mannequin.still(height_px, cell_px)
    from ..pixel.pipeline import PixelParams, pixelize

    src = Image.open(mascot).convert("RGBA")
    src = src.crop(src.getbbox())
    width = max(1, round(src.width * height_px / src.height))
    big = np.array(src.resize((width * OVERSAMPLE, height_px * OVERSAMPLE), Image.Resampling.LANCZOS))
    big[..., 3] = np.where(big[..., 3] >= 128, 255, 0)
    palette = 8 if height_px <= 24 else 16 if height_px <= 64 else 24          # small sprites, few colours
    sprite = pixelize([big], PixelParams(palette=palette, pixel_size=OVERSAMPLE, speck_px=0)).rgba(0)
    ys, xs = np.nonzero(sprite[..., 3])
    sprite = sprite[ys.min():ys.max() + 1, xs.min():xs.max() + 1]
    cell = Image.new("RGBA", (cell_px, cell_px))
    figure = Image.fromarray(sprite, "RGBA")
    cell.paste(figure, ((cell_px - figure.width) // 2, cell_px - 1 - figure.height))
    return cell
