"""Floor shadows per frame, cast from the frame's own silhouette (borrowed idea: SpriteCast bakes a shadow
from its 3D body; ours needs no 3D: the sprite is laid down on the floor from its foot line).

Each opaque pixel at height h above the foot line lands on the floor at (x + h * slant, foot - h * squash):
`squash` is how flat the shadow lies (0.3: a low sun or a raised camera), `slant` how far it leans
sideways per pixel of height (+ falls to screen right, - to the left). Pixel-art jobs get a hard shadow
of one colour at `opacity`; other styles a soft one (blurred edge). Written next to each frame as
NNN_shadow.png, the same size as the frame, so foot alignment and the manifest treat it like the
depth / normal maps; the character export writes them as their own full-cell sheet (a cast shadow reaches
past the sprite, so it cannot share the colour atlas's trimmed rectangles).
"""
from __future__ import annotations

import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

from ..frames import layout
from ..frames.video import colour_frames
from . import alignment
from .job import Job

DEFAULTS = {"squash": 0.3, "slant": 0.45, "opacity": 0.45, "blur": 1.2}
# Light presets: a named light fills the settings, so every job in a scene can use the same one. slant + = the
# shadow falls to screen right (light on the left). blur only softens non-pixel styles (pixel art stays hard).
LIGHTS = {
    "afternoon": dict(DEFAULTS),                                                   # the old default
    "midday": {"squash": 0.12, "slant": 0.1, "opacity": 0.5, "blur": 1.0},         # sun overhead: short, under the feet
    "morning": {"squash": 0.55, "slant": 1.1, "opacity": 0.4, "blur": 1.5},        # low sun on the left: long, to the right
    "evening": {"squash": 0.55, "slant": -1.1, "opacity": 0.4, "blur": 1.5},       # low sun on the right: long, to the left
    "grey_day": {"squash": 0.08, "slant": 0.0, "opacity": 0.3, "blur": 3.0},       # overcast: a faint soft pool
    "lamp_left": {"squash": 0.6, "slant": 1.0, "opacity": 0.6, "blur": 0.8},       # a near lamp: long, dark, sharp
    "lamp_right": {"squash": 0.6, "slant": -1.0, "opacity": 0.6, "blur": 0.8},
}


def settings(job: Job) -> dict:
    saved = job.read_meta()["inputs"].get("shadow") or {}
    s = dict(DEFAULTS)
    s.update({k: float(v) for k, v in saved.items() if k in DEFAULTS})
    s["light"] = saved.get("light") or ""
    return s


def cast(rgba: np.ndarray, squash: float = 0.3, slant: float = 0.45, opacity: float = 0.45, soft: bool = False,
         foot: list[float] | None = None, blur: float = 1.2) -> np.ndarray:
    """The frame's floor shadow as RGBA (black, alpha = opacity), same size as the frame."""
    h, w = rgba.shape[:2]
    out = np.zeros((h, w, 4), np.uint8)
    foot = foot or layout.foot_point(rgba)
    if foot is None:
        return out
    fy = foot[1]
    ys, xs = np.nonzero(rgba[..., 3] > 0)
    up = np.clip(fy - (ys + 0.5), 0, None)                 # height of each pixel above the floor line
    sx = np.rint(xs + up * slant).astype(int)
    sy = np.rint(fy - 0.5 - up * squash).astype(int)
    ok = (sx >= 0) & (sx < w) & (sy >= 0) & (sy < h)
    mask = np.zeros((h, w), bool)
    mask[sy[ok], sx[ok]] = True
    # close the one-pixel gaps a squash leaves between rows
    grow = mask.copy()
    grow[1:] |= mask[:-1]
    grow[:, 1:] |= mask[:, :-1]
    a = grow.astype(np.float32) * opacity
    if soft and blur > 0:
        a = np.asarray(Image.fromarray((a * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(blur)), np.float32) / 255
    out[..., 3] = np.clip(a * 255, 0, 255).astype(np.uint8)
    return out


def make(job: Job, facing: str | None = None, action: str | None = None) -> dict:
    """Write NNN_shadow.png next to every frame of every frame set (or one facing / action). CPU only."""
    from ..prompts import styles
    s = settings(job)
    soft = styles.get(styles.of_job(job))["post"] != "pixel"
    done = 0
    for sd in sorted((job.root / "04_pixel").glob("*/*/*f")):
        f, a = sd.parent.parent.name, sd.parent.name
        if (facing and f != facing) or (action and a != action):
            continue
        for frame in colour_frames(sd / "frames"):
            rgba = np.array(Image.open(frame).convert("RGBA"))
            Image.fromarray(cast(rgba, s["squash"], s["slant"], s["opacity"], soft, blur=s["blur"])).save(
                alignment.map_path(frame, "shadow"))
            done += 1
    if done:
        from . import manifest
        manifest.refresh(job)
    return {"frames": done, "settings": s, "soft": soft}


def set_settings(job: Job, squash: float | None = None, slant: float | None = None, opacity: float | None = None,
                 blur: float | None = None, light: str | None = None) -> dict:
    """Save the shadow settings. light: a LIGHTS name fills all four first; numbers given with it override it
    (then the light is kept as the starting point). Numbers alone mark the light as custom."""
    s = settings(job)
    if light:
        if light not in LIGHTS:
            raise ValueError(f"light must be one of {', '.join(LIGHTS)}")
        s.update(LIGHTS[light], light=light)
    elif any(v is not None for v in (squash, slant, opacity, blur)):
        s["light"] = ""
    for k, v, lo, hi in (("squash", squash, 0.05, 1.0), ("slant", slant, -2.0, 2.0), ("opacity", opacity, 0.05, 1.0),
                         ("blur", blur, 0.0, 6.0)):
        if v is not None:
            if not lo <= float(v) <= hi:
                raise ValueError(f"{k} must be between {lo} and {hi}")
            s[k] = float(v)
    job.update_inputs(shadow=s)
    return s


def sheet(anims: list[dict], out_dir: Path, base: str) -> dict | None:
    """Full-cell shadow sheet for the character export: one row per animation, frames left to right."""
    rows = [a for a in anims if a.get("shadow") is not None]
    if not rows:
        return None
    ch, cw = rows[0]["shadow"].shape[1:3]
    n = max(len(a["shadow"]) for a in rows)
    img = np.zeros((ch * len(rows), cw * n, 4), np.uint8)
    index = {}
    for r, a in enumerate(rows):
        for i, cell in enumerate(a["shadow"]):
            img[r * ch:(r + 1) * ch, i * cw:(i + 1) * cw] = cell
        index[a["name"]] = {"row": r, "frames": len(a["shadow"])}
    p = out_dir / f"{base}_shadows.png"
    Image.fromarray(img).save(p)
    j = out_dir / f"{base}_shadows.json"
    j.write_text(json.dumps({"image": p.name, "cell": [int(cw), int(ch)], "animations": index,
                             "note": "draw each frame's shadow cell under its sprite at the same cell origin"}, indent=2))
    return {"image": p.name, "json": j.name}
