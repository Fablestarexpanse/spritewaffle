"""Agent redraw: an agent redraws a piece of concept art as real pixel art, placing the pixels itself.

A redraw is a small folder (<jobs>/_redraws/<name>/): the crop of the concept art, a canvas at the exact
size the user chose, and a fixed palette. The agent draws with ops (rows of palette indexes, line, rect,
fill, mirror...), looks at the side-by-side picture, fixes, and finishes. Nothing is generated: every
pixel is one the agent placed (or, with rough=True, a first pass from the crop that it then redraws).

The size and palette come from the caller, never from the concept art (Ronan 2026-12-07: grids and
swatches drawn in concept art are just what the generator drew)."""
from __future__ import annotations

import json
import re
import time
from pathlib import Path

import numpy as np
from PIL import Image

from .. import paths
from ..pixel import presets
from ..pixel.color import hex_to_rgb, srgb_to_oklab

MAX_SIDE = 256                       # canvas px; a redraw is a sprite or a tile, not a scene
MAX_COLOURS = 36                     # one character per colour in a row: 0-9 then a-z
MAX_OPS = 2000
MAX_UNDO = 20                        # earlier canvases kept per redraw
ANCHOR = 2048                        # a sprite job's anchor canvas (rule 3: exact #00FF00 behind it)
DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz"
CLEAR = "."
NAME = re.compile(r"[a-z0-9][a-z0-9_-]{0,39}")


def _dir(base=None) -> Path:
    return (Path(base) if base else paths.jobs()) / "_redraws"


def _folder(name, base=None) -> Path:
    if not isinstance(name, str) or not NAME.fullmatch(name):
        raise ValueError("name: lower-case letters, digits, - and _, at most 40, starting with a letter or digit")
    return _dir(base) / name


def _load(name, base=None) -> tuple[Path, dict, np.ndarray]:
    folder = _folder(name, base)
    if not (folder / "redraw.json").exists():
        raise ValueError(f"no redraw named {name!r}")
    meta = json.loads((folder / "redraw.json").read_text(encoding="utf-8"))
    with Image.open(folder / "canvas.png") as image:
        return folder, meta, np.array(image.convert("RGBA"))


def _save(folder: Path, meta: dict, canvas: np.ndarray) -> None:
    Image.fromarray(canvas, "RGBA").save(folder / "canvas.png")
    (folder / "redraw.json").write_text(json.dumps(meta, indent=1), encoding="utf-8")


def _whole(value, what, low, high) -> int:
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"{what} must be a whole number from {low} to {high}")
    return value


def _palette(colours, palette, crop: Image.Image) -> list[str]:
    """The fixed colour list: given hex colours, a preset name, or `colours` fitted to the crop."""
    if isinstance(palette, list):
        try:
            found = ["#%02x%02x%02x" % tuple(hex_to_rgb(h)) for h in palette]
        except (ValueError, TypeError, AttributeError, IndexError) as error:
            raise ValueError("palette colours are hex strings like #a9a8c8") from error
    elif palette:
        found = list(presets.get(palette))
    else:
        from . import cleanup_tools
        _whole(colours, "colours", 2, MAX_COLOURS)
        reduced, _ = cleanup_tools.run(crop, "reduce_colours", colours=colours)
        pixels = np.asarray(reduced)
        found = ["#%02x%02x%02x" % tuple(c) for c in np.unique(pixels[pixels[..., 3] > 0][:, :3], axis=0)]
        found.sort(key=lambda h: sum(c * w for c, w in zip(hex_to_rgb(h), (0.299, 0.587, 0.114))))   # dark to light
    if not 2 <= len(found) <= MAX_COLOURS or len(set(found)) != len(found):
        raise ValueError(f"the palette needs 2 to {MAX_COLOURS} different colours")
    return found


def _rows(canvas: np.ndarray, palette: list[str]) -> list[str]:
    """The canvas as text, one character per pixel: the palette index, or '.' for a clear pixel."""
    lookup = {tuple(hex_to_rgb(h)): DIGITS[i] for i, h in enumerate(palette)}
    return ["".join(lookup.get(tuple(p[:3]), "?") if p[3] else CLEAR for p in row) for row in canvas]


def _info(meta: dict, canvas: np.ndarray) -> dict:
    return {**meta, "palette_key": {DIGITS[i]: h for i, h in enumerate(meta["palette"])} | {CLEAR: "clear"},
            "rows": _rows(canvas, meta["palette"]), "filled": int((canvas[..., 3] > 0).sum())}


def start(image, name: str, width: int, height: int, *, box=None, colours=16, palette=None,
          rough: bool = False, base=None, picture: Image.Image | None = None, for_job: str | None = None) -> dict:
    """Open a redraw of `image` (a file path), or of the `box` [left, top, right, bottom] inside it.
    The canvas is width x height and starts clear; rough=True starts from the crop shrunk onto the palette.
    `picture` is the concept already loaded (anchor_start keys the green away first); `image` then only names it."""
    folder = _folder(name, base)
    if folder.exists():
        raise ValueError(f"a redraw named {name!r} already exists; pick another name")
    _whole(width, "width", 4, MAX_SIDE), _whole(height, "height", 4, MAX_SIDE)
    try:
        if picture is not None:
            crop = picture.convert("RGBA")
        else:
            with Image.open(image) as source:
                source.load()
                crop = source.convert("RGBA")
    except (OSError, SyntaxError, Image.DecompressionBombError) as error:
        raise ValueError(f"could not read the picture {str(image)!r}") from error
    if box is not None:
        if not (isinstance(box, (list, tuple)) and len(box) == 4 and all(type(v) is int for v in box)
                and 0 <= box[0] < box[2] <= crop.width and 0 <= box[1] < box[3] <= crop.height):
            raise ValueError(f"box is [left, top, right, bottom] in pixels inside the {crop.width} x {crop.height} picture")
        crop = crop.crop(tuple(box))
    colours_list = _palette(colours, palette, crop)
    canvas = np.zeros((height, width, 4), np.uint8)
    if rough:
        small = np.asarray(crop.resize((width, height), Image.Resampling.BOX))
        rgb = np.array([hex_to_rgb(h) for h in colours_list], np.uint8)
        distance = ((srgb_to_oklab(small[..., :3].astype(float))[:, :, None] - srgb_to_oklab(rgb.astype(float))) ** 2).sum(-1)
        canvas[..., :3] = rgb[distance.argmin(-1)]
        canvas[..., 3] = np.where(small[..., 3] >= 128, 255, 0)
    folder.mkdir(parents=True)
    crop.save(folder / "crop.png")
    meta = {"name": name, "source": str(image), "box": list(box) if box else None, "width": width, "height": height,
            "palette": colours_list, "rough": bool(rough), "passes": 0, "status": "drawing",
            "created": time.strftime("%Y-%m-%dT%H:%M:%S")}
    if for_job:
        meta["for_job"] = for_job
    _save(folder, meta, canvas)
    return _info(meta, canvas)


def _colour(value, palette, what="c"):
    """A palette index (number or its row character) as RGBA; '.' or None is clear."""
    if value is None or value == CLEAR:
        return (0, 0, 0, 0)
    if isinstance(value, str) and len(value) == 1 and value in DIGITS:
        value = DIGITS.index(value)
    if type(value) is not int or not 0 <= value < len(palette):
        raise ValueError(f"{what}: a palette index from 0 to {len(palette) - 1}, or '.' for clear")
    return (*hex_to_rgb(palette[value]), 255)


def _apply(canvas: np.ndarray, op: dict, palette: list[str]) -> None:
    height, width = canvas.shape[:2]
    if not isinstance(op, dict):
        raise ValueError("each op is an object with an 'op' name")
    kind = op.get("op")

    def at(x_key, y_key):
        return _whole(op.get(x_key), x_key, 0, width - 1), _whole(op.get(y_key), y_key, 0, height - 1)

    if kind == "rows":
        x0, y0 = _whole(op.get("x", 0), "x", 0, width - 1), _whole(op.get("y", 0), "y", 0, height - 1)
        rows = op.get("rows")
        if not isinstance(rows, list) or not rows or not all(isinstance(r, str) and r for r in rows):
            raise ValueError("rows: a list of strings, one character per pixel")
        if y0 + len(rows) > height or any(x0 + len(r) > width for r in rows):
            raise ValueError(f"rows run past the {width} x {height} canvas")
        for dy, row in enumerate(rows):
            for dx, char in enumerate(row):
                if char != " ":                                    # a space leaves the pixel as it is
                    canvas[y0 + dy, x0 + dx] = _colour(char, palette, "row character")
    elif kind == "set":
        x, y = at("x", "y")
        canvas[y, x] = _colour(op.get("c"), palette)
    elif kind == "line":
        (x1, y1), (x2, y2), colour = at("x1", "y1"), at("x2", "y2"), _colour(op.get("c"), palette)
        steps = max(abs(x2 - x1), abs(y2 - y1))
        for i in range(steps + 1):
            t = i / steps if steps else 0
            canvas[round(y1 + (y2 - y1) * t), round(x1 + (x2 - x1) * t)] = colour
    elif kind == "rect":
        x, y = at("x", "y")
        w, h = _whole(op.get("w"), "w", 1, width - x), _whole(op.get("h"), "h", 1, height - y)
        colour = _colour(op.get("c"), palette)
        if op.get("fill", True):
            canvas[y:y + h, x:x + w] = colour
        else:
            canvas[y, x:x + w] = canvas[y + h - 1, x:x + w] = colour
            canvas[y:y + h, x] = canvas[y:y + h, x + w - 1] = colour
    elif kind == "fill":
        x, y = at("x", "y")
        colour, old = np.array(_colour(op.get("c"), palette), np.uint8), canvas[y, x].copy()
        if (old != colour).any():
            stack = [(x, y)]
            while stack:
                px, py = stack.pop()
                if 0 <= px < width and 0 <= py < height and (canvas[py, px] == old).all():
                    canvas[py, px] = colour
                    stack += [(px + 1, py), (px - 1, py), (px, py + 1), (px, py - 1)]
    elif kind == "replace":
        old, new = _colour(op.get("from"), palette, "from"), _colour(op.get("to"), palette, "to")
        canvas[(canvas == np.array(old, np.uint8)).all(-1)] = new
    elif kind == "mirror":
        if op.get("axis") == "x":                                  # left half onto the right
            canvas[:, width - width // 2:] = canvas[:, :width // 2][:, ::-1]
        elif op.get("axis") == "y":                                # top half onto the bottom
            canvas[height - height // 2:] = canvas[:height // 2][::-1]
        else:
            raise ValueError("mirror axis: 'x' copies the left half onto the right, 'y' the top onto the bottom")
    elif kind == "clear":
        canvas[...] = 0
    else:
        raise ValueError(f"unknown op {kind!r}; ops: rows, set, line, rect, fill, replace, mirror, clear")


def draw(name: str, ops: list, base=None) -> dict:
    """Apply drawing ops in order. All of them or none: one bad op leaves the canvas as it was."""
    folder, meta, canvas = _load(name, base)
    if meta["status"] == "finished":
        raise ValueError("this redraw is finished; start a new one to draw again")
    if not isinstance(ops, list) or not 1 <= len(ops) <= MAX_OPS:
        raise ValueError(f"ops: a list of 1 to {MAX_OPS} drawing ops")
    for number, op in enumerate(ops, 1):
        try:
            _apply(canvas, op, meta["palette"])
        except ValueError as error:
            raise ValueError(f"op {number}: {error}") from error
    history = folder / "history"
    history.mkdir(exist_ok=True)
    (history / f"{meta['passes']:04d}.png").write_bytes((folder / "canvas.png").read_bytes())   # for undo
    for old in sorted(history.glob("*.png"))[:-MAX_UNDO]:
        old.unlink()
    meta["passes"] += 1
    _save(folder, meta, canvas)
    return _info(meta, canvas)


def undo(name: str, base=None) -> dict:
    """Take back the last draw call (up to MAX_UNDO of them, newest first)."""
    folder, meta, _ = _load(name, base)
    if meta["status"] == "finished":
        raise ValueError("this redraw is finished; start a new one to draw again")
    kept = sorted((folder / "history").glob("*.png"))
    if not kept:
        raise ValueError("nothing to undo")
    with Image.open(kept[-1]) as image:
        canvas = np.array(image.convert("RGBA"))
    kept[-1].unlink()
    meta["passes"] -= 1
    _save(folder, meta, canvas)
    return _info(meta, canvas)


def add_colours(name: str, colours: list, base=None) -> dict:
    """Add colours to the end of the palette (existing indexes keep their meaning). A fitted palette is
    weighted by area, so a small accent such as a blue cockpit can be missing from it."""
    folder, meta, canvas = _load(name, base)
    if meta["status"] == "finished":
        raise ValueError("this redraw is finished; start a new one to draw again")
    try:
        new = ["#%02x%02x%02x" % tuple(hex_to_rgb(h)) for h in colours]
    except (ValueError, TypeError, AttributeError, IndexError) as error:
        raise ValueError("colours: a list of hex strings like #2a7fd4") from error
    new = [h for i, h in enumerate(new) if h not in meta["palette"] and h not in new[:i]]
    if not new:
        raise ValueError("those colours are already in the palette")
    if len(meta["palette"]) + len(new) > MAX_COLOURS:
        raise ValueError(f"the palette can hold at most {MAX_COLOURS} colours")
    meta["palette"] += new
    _save(folder, meta, canvas)
    return _info(meta, canvas)


def read(name: str, base=None) -> dict:
    _, meta, canvas = _load(name, base)
    return _info(meta, canvas)


def view(name: str, tile: bool = False, base=None) -> Image.Image:
    """The side-by-side picture: the concept crop, the canvas enlarged, then the canvas at true size
    (tile=True: repeated 3 x 3, to check that the edges meet)."""
    folder, meta, canvas = _load(name, base)
    width, height = meta["width"], meta["height"]
    zoom = max(1, min(384 // height, 512 // width))
    with Image.open(folder / "crop.png") as image:
        crop = image.convert("RGBA")
    scale = height * zoom / crop.height
    left = crop.resize((max(1, round(crop.width * scale)), height * zoom), Image.Resampling.NEAREST)
    art = Image.fromarray(canvas, "RGBA")
    big = art.resize((width * zoom, height * zoom), Image.Resampling.NEAREST)
    small_zoom = max(1, zoom // 4)
    repeat = 3 if tile else 1
    small = Image.new("RGBA", (width * repeat, height * repeat))
    for i in range(repeat * repeat):
        small.paste(art, (i % repeat * width, i // repeat * height))
    small = small.resize((small.width * small_zoom, small.height * small_zoom), Image.Resampling.NEAREST)
    gap = 12
    sheet = Image.new("RGBA", (left.width + big.width + small.width + gap * 4,
                               max(big.height, small.height + height + gap) + gap * 2), (20, 18, 28, 255))
    checker = np.indices((big.height, big.width)).sum(0) // max(4, zoom // 2) % 2          # shows clear pixels
    backdrop = Image.fromarray(np.where(checker[..., None], (58, 54, 72), (44, 41, 56)).astype(np.uint8), "RGB")
    sheet.paste(left, (gap, gap), left)
    sheet.paste(backdrop, (left.width + gap * 2, gap))
    sheet.paste(big, (left.width + gap * 2, gap), big)
    x = left.width + big.width + gap * 3
    sheet.paste(small, (x, gap), small)
    sheet.paste(art, (x, small.height + gap * 2), art)                                     # true size
    return sheet.convert("RGB")


def finish(name: str, out=None, base=None) -> dict:
    """Mark the redraw done and write the pixel art (result.png in its folder; also `out` when given)."""
    folder, meta, canvas = _load(name, base)
    if not (canvas[..., 3] > 0).any():
        raise ValueError("the canvas is empty; draw something first")
    files = [folder / "result.png"]
    if out:
        out = Path(out)
        if out.suffix.lower() != ".png":
            raise ValueError("The result is a PNG: give a file name ending in .png")
        if out.exists():
            raise ValueError(f"{out} already exists; pick another file name")
        out.parent.mkdir(parents=True, exist_ok=True)
        files.append(out)
    for file in files:
        Image.fromarray(canvas, "RGBA").save(file)
    meta["status"] = "finished"
    _save(folder, meta, canvas)
    return {**_info(meta, canvas), "files": [str(f) for f in files]}


def to_job(name: str, character: str, kind: str = "sprite", *, asset_type: str = "prop", job_id: str | None = None,
           tile: int | None = None, project: str | None = None, base=None) -> dict:
    """Turn a redraw into a job, for a person to review. kind 'sprite': a new job of `asset_type` whose anchor
    is the redraw, enlarged by a whole step onto the green anchor canvas; it waits for approval like any
    anchor. kind 'tileset': a new tileset job with the redraw imported as its tile sheet (`tile` px square,
    default the canvas's shorter side). The redraw is finished first if it was not."""
    from ..prompts import builder
    from . import tileset
    from .job import Job
    root = Path(base) if base else paths.jobs()
    if kind not in ("sprite", "tileset"):
        raise ValueError("kind: 'sprite' or 'tileset'")
    if kind == "sprite" and (asset_type not in builder.ASSET_TYPES or asset_type == "effect"):
        raise ValueError(f"asset_type: one of {', '.join(sorted(set(builder.ASSET_TYPES) - {'effect'}))}")
    if (not isinstance(character, str) or not character.strip() or character.startswith("_")
            or any(c in character + (job_id or "") for c in '/\\:*?"<>|')):
        raise ValueError("character (and job_id) must be plain names")
    character = character.strip()
    if job_id and (root / character / job_id).exists():
        raise ValueError(f"{character}/{job_id} already exists; pick another job_id")
    folder, meta, canvas = _load(name, base)
    width, height = meta["width"], meta["height"]
    if kind == "tileset":
        tile = min(width, height) if tile is None else _whole(tile, "tile", 1, MAX_SIDE)
        if width % tile or height % tile:
            raise ValueError(f"the {width} x {height} canvas does not divide into {tile} px tiles")
    if meta["status"] != "finished":
        finish(name, base=base)
        folder, meta, canvas = _load(name, base)
    in_project = {"project": project} if project else {}
    if kind == "tileset":
        job = tileset.create(root, character, job_id, project)
        tileset.import_file(job, folder / "result.png", {"tile_width": tile, "tile_height": tile})
    else:
        anchor, zoom = _anchor_picture(canvas)
        job = Job.create(character, job_id, root, asset_type=asset_type,
                         description=f"hand-drawn pixel art, {width} x {height} px, from the redraw '{name}'", **in_project)
        dest = job.stage_dir("01_anchor") / "anchor.png"
        anchor.save(dest)
        job.log_provenance(str(dest.relative_to(job.root)), source=str(folder / "result.png"), redraw=name, zoom=zoom)
        job.set_stage("anchor", "review", source="redraw")         # a person approves it; never approved here
    meta["job"] = f"{character}/{job.root.name}"
    _save(folder, meta, canvas)
    return {"character": character, "job_id": job.root.name, "kind": kind, "redraw": name}


def _anchor_picture(canvas: np.ndarray) -> tuple[Image.Image, int]:
    """The drawn figure enlarged by a whole step onto the green anchor canvas, feet on the usual foot line."""
    ys, xs = np.nonzero(canvas[..., 3])
    figure = Image.fromarray(canvas[ys.min():ys.max() + 1, xs.min():xs.max() + 1], "RGBA")
    zoom = max(1, min(int(ANCHOR * 0.45) // figure.height, int(ANCHOR * 0.9) // figure.width))
    figure = figure.resize((figure.width * zoom, figure.height * zoom), Image.Resampling.NEAREST)
    anchor = Image.new("RGB", (ANCHOR, ANCHOR), (0, 255, 0))
    foot = int(ANCHOR * (0.5 + 0.45 / 2))                          # the same foot line imported sheets use
    anchor.paste(figure, ((ANCHOR - figure.width) // 2, foot - figure.height), figure)
    return anchor, zoom


def _job(character, job_id, base=None):
    from .job import Job
    if not all(isinstance(v, str) and v and not v.startswith("_") and v.strip(".") and not any(c in v for c in '/\\:*?"<>|')
               for v in (character, job_id)):
        raise ValueError("character and job_id must be plain names")
    root = (Path(base) if base else paths.jobs()) / character / job_id
    if not (root / "job.json").exists():
        raise ValueError(f"no job {character}/{job_id}")
    return Job.open(root)


def anchor_start(character: str, job_id: str, *, width: int | None = None, height: int | None = None,
                 colours: int | None = None, palette=None, rough: bool = False, name: str | None = None,
                 base=None) -> dict:
    """Open a redraw of a job's anchor, so an agent can redraw it as real pixel art. The anchor's green is
    keyed away and the figure cropped; the canvas defaults to the job's game profile (sprite height, the
    width following the figure's shape) and the palette to the profile's colour count. Changes nothing in
    the job; anchor_use puts the finished redraw back."""
    from ..pixel import chroma
    from .profile import resolve
    job = _job(character, job_id, base)
    source = job.root / "01_anchor" / "anchor.png"
    if not source.exists():
        raise ValueError(f"{character}/{job_id} has no anchor to redraw yet")
    with Image.open(source) as opened:
        keyed = chroma.key(np.asarray(opened.convert("RGB")))
    ys, xs = np.nonzero(keyed[..., 3])
    if not len(ys):
        raise ValueError("the anchor is all background; there is nothing to redraw")
    figure = Image.fromarray(keyed[ys.min():ys.max() + 1, xs.min():xs.max() + 1], "RGBA")
    if height is None or (colours is None and palette is None):    # only then is the profile needed
        try:
            profile = resolve(job.read_meta()["inputs"].get("profile"))
        except FileNotFoundError as error:
            raise ValueError(f"{error}; give the height and the colours yourself") from error
    if height is None:
        height = min(MAX_SIDE, profile.sprite_height_px)
    _whole(height, "height", 4, MAX_SIDE)
    if width is None:
        width = max(4, min(MAX_SIDE, round(height * figure.width / figure.height)))
    if colours is None and palette is None:
        colours = max(2, min(MAX_COLOURS, profile.palette_size))
    if palette is None:                # fitted on a small copy: the full-size anchor took 9 s, this under 1 s
        step = max(1, max(figure.size) // 256)
        palette = _palette(colours, None, figure.resize((max(1, figure.width // step), max(1, figure.height // step)),
                                                        Image.Resampling.BOX))
    if name is None:
        stem = re.sub(r"[^a-z0-9_-]+", "-", f"{character}-{job_id}".lower()).strip("-_")[:34] or "anchor"
        name, n = f"{stem}-px", 2
        while _folder(name, base).exists():
            name, n = f"{stem}-px{n}", n + 1
    return start(str(source), name, width, height, colours=colours if colours is not None else 16, palette=palette,
                 rough=rough, base=base, picture=figure, for_job=f"{character}/{job_id}")


def anchor_use(name: str, character: str | None = None, job_id: str | None = None, base=None) -> dict:
    """Make a redraw the anchor of an existing job (by default the job it was opened from). The anchor it
    replaces is kept as a take, and the anchor goes back to waiting for a person: nothing is approved here.
    The redraw is finished first if it was not."""
    from . import takes
    folder, meta, canvas = _load(name, base)
    if character is None and job_id is None:
        if not meta.get("for_job"):
            raise ValueError("this redraw was not opened from a job's anchor; give character and job_id")
        character, job_id = meta["for_job"].split("/", 1)
    job = _job(character, job_id, base)
    if job.read_meta()["inputs"].get("asset_type") == "effect" or (job.root / "01_tileset").exists():
        raise ValueError("only a sprite job has an anchor to replace")
    if meta["status"] != "finished":
        finish(name, base=base)
        folder, meta, canvas = _load(name, base)
    anchor, zoom = _anchor_picture(canvas)
    dest = job.stage_dir("01_anchor") / "anchor.png"
    kept = takes.stash(job, dest)
    anchor.save(dest)
    job.log_provenance(str(dest.relative_to(job.root)), source=str(folder / "result.png"), redraw=name, zoom=zoom)
    job.set_stage("anchor", "review", source="redraw")             # a person approves it; never approved here
    meta["job"] = f"{character}/{job.root.name}"
    _save(folder, meta, canvas)
    return {"character": character, "job_id": job.root.name, "redraw": name, "zoom": zoom,
            "kept_take": kept.name if kept else None}


def for_job(character: str, job_id: str, base=None) -> list[dict]:
    """The redraws opened from this job's anchor, newest first."""
    return [m for m in list_all(base) if m.get("for_job") == f"{character}/{job_id}"]


def list_all(base=None) -> list[dict]:
    """Every redraw, newest first (without the rows)."""
    found = []
    for file in _dir(base).glob("*/redraw.json"):
        try:
            found.append(json.loads(file.read_text(encoding="utf-8")))
        except (OSError, ValueError):
            continue
    return sorted(found, key=lambda m: m.get("created", ""), reverse=True)
