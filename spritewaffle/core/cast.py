"""Cast height chart: every character, creature and animal at its in-game pixel size on one floor line,
so a cast's relative heights can be checked at a glance (borrowed idea, our own form: SpriteCast keeps a
height chart of its mannequins; ours is drawn from the jobs' own game frames).

Each job is shown by its first finished game frame (04_pixel/S/<idle or any action>/12f, cropped), or,
before any animation exists, by its anchor scaled to the profile's sprite height.
"""
from __future__ import annotations

from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

from .. import paths
from . import camera, generate
from .job import Job

TYPES = ("character", "creature", "animal", "base_body")


def _game_frame(job: Job) -> tuple[np.ndarray | None, str]:
    pix = job.root / "04_pixel" / "S"
    actions = (["idle"] if (pix / "idle").is_dir() else []) + sorted(p.name for p in pix.iterdir() if p.is_dir()) \
        if pix.is_dir() else []
    for a in actions:
        frames = sorted((pix / a / "12f" / "frames").glob("[0-9][0-9][0-9].png"))
        if frames:
            return np.array(Image.open(frames[0]).convert("RGBA")), f"S/{a}"
    a = job.root / "01_anchor" / "anchor.png"
    if not a.exists():
        return None, ""
    rgba = generate._rgba(a)
    ys, xs = (rgba[..., 3] > 0).nonzero()
    if not len(ys):
        return None, ""
    cut = Image.fromarray(rgba[ys.min():ys.max() + 1, xs.min():xs.max() + 1])
    h = camera.job_profile(job).sprite_height_px
    cut = cut.resize((max(1, round(cut.width * h / cut.height)), h), Image.LANCZOS)
    return np.array(cut), "anchor (no game frames yet)"


def entries(base: str | Path | None = None) -> list[dict]:
    base = Path(base) if base else paths.jobs()
    out = []
    for jf in sorted(base.glob("*/*/job.json")):
        if jf.parts[-3].startswith("_"):
            continue
        job = Job.open(jf.parent)
        inputs = job.read_meta()["inputs"]
        if inputs.get("asset_type", "character") not in TYPES:
            continue
        img, source = _game_frame(job)
        if img is None:
            continue
        ys, xs = (img[..., 3] > 0).nonzero()
        prof = camera.job_profile(job)
        out.append({"id": f"{jf.parts[-3]}/{jf.parts[-2]}", "type": inputs.get("asset_type", "character"),
                    "profile": prof.name, "height_px": int(ys.max() - ys.min() + 1), "width_px": int(xs.max() - xs.min() + 1),
                    "profile_height_px": prof.sprite_height_px, "source": source,
                    "variant_of": Path(inputs["base_job"]).parent.name + "/" + Path(inputs["base_job"]).name
                    if inputs.get("base_job") else None})
    return out


def warnings(es: list[dict]) -> list[str]:
    """Plain hints about the cast's heights (the human decides; nothing is changed)."""
    out = []
    kinds = {e["type"] for e in es}
    hs = [e["height_px"] for e in es]
    if len(es) >= 3 and len(kinds) > 1 and max(hs) - min(hs) <= 3:
        out.append(f"All {len(es)} are about {round(sum(hs) / len(hs))} px tall, people and animals alike. Give each its "
                   "own height: Job settings -> Profile sizes (sprite height), then re-process its clips.")
    for e in es:
        if abs(e["height_px"] - e["profile_height_px"]) > max(4, 0.15 * e["profile_height_px"]):
            out.append(f"{e['id']} is {e['height_px']} px but its profile says {e['profile_height_px']} px: "
                       "re-process its clips, or check its profile.")
    return out


def render(base: str | Path | None = None, dest: str | Path | None = None, scale: int = 3) -> Path:
    """The chart as a PNG: sprites in a row on one floor line, a ruler every 16 game pixels."""
    base = Path(base) if base else paths.jobs()
    es = entries(base)
    if not es:
        raise FileNotFoundError("no characters, creatures or animals with an anchor yet")
    sprites = []
    for e in es:
        job = Job.open(base / e["id"])
        img, _ = _game_frame(job)
        ys, xs = (img[..., 3] > 0).nonzero()
        sprites.append(Image.fromarray(img[ys.min():ys.max() + 1, xs.min():xs.max() + 1]))
    top = max(s.height for s in sprites)
    gap, label_h, pad, col = 10, 30, 8, 46                 # col: room for the name under a narrow sprite
    W = sum(max(s.width, col) for s in sprites) + gap * (len(sprites) + 1) + 40
    H = top + label_h + pad * 2
    chart = Image.new("RGBA", (W, H), (34, 30, 46, 255))
    d = ImageDraw.Draw(chart)
    floor = pad + top
    for y in range(0, top + 1, 16):                       # ruler: a line every 16 game pixels
        d.line([(36, floor - y), (W, floor - y)], fill=(70, 64, 92, 255))
        d.text((2, floor - y - 6), str(y), fill=(150, 140, 180, 255))
    x = 40 + gap
    for s, e in zip(sprites, es):
        w = max(s.width, col)
        chart.alpha_composite(s, (x + (w - s.width) // 2, floor - s.height))
        d.text((x, floor + 4), e["id"].replace("/", " ")[:9], fill=(230, 225, 240, 255))
        d.text((x, floor + 16), f"{e['height_px']} px", fill=(160, 150, 190, 255))
        x += w + gap
    dest = Path(dest) if dest else base / "_cast_chart.png"
    chart.resize((W * scale, H * scale), Image.NEAREST).save(dest)
    return dest
