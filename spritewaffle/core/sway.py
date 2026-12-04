"""Wind sway for props (borrowed idea: SpriteCast sways trees in the wind; ours is code only, no render).

The approved facing (for a prop with no facings: the approved anchor, as S) is pixelized once at the profile's sprite height (like the flow transfer), then each frame
shifts every row sideways by `amp * u**2 * sin(phase - lag * u)`, u = 0 at the stiff base .. 1 at the top: the
base stays put, the top moves most and a little later, like a tree or a banner. Pixel art moves whole pixels
(rows step, no blur, colours stay the facing's own); other styles move smoothly. A cycle is one loop, so the
12- and 24-frame sets both loop seamlessly. Writes the same 04_pixel layout as any action, method 'sway'.
"""
from __future__ import annotations

import json

import numpy as np
from PIL import Image

from ..export import receipt
from .job import Job
from .profile import GameProfile

ACTION = "sway"
DEFAULTS = {"strength": 0.5, "stiffness": 0.3}


def frames(rgba: np.ndarray, n: int, strength: float = 0.5, stiffness: float = 0.3, lag: float = 0.9,
           pixel: bool = True) -> list[np.ndarray]:
    """n looping frames of rgba swaying. strength 0-1 (top moves up to 8% of the sprite height),
    stiffness 0-0.9 (the bottom part of the sprite that does not move, e.g. a trunk)."""
    a = rgba[..., 3] > 0
    rows = np.flatnonzero(a.any(1))
    if not len(rows) or n < 1:
        return [rgba.copy() for _ in range(max(n, 0))]
    top, base = rows[0], rows[-1] + 1
    hgt = max(1, base - top)
    amp = strength * 0.08 * hgt
    y = np.arange(rgba.shape[0])
    u = np.clip((base - 0.5 - y) / hgt, 0, 1)
    u = np.clip((u - stiffness) / max(1e-6, 1 - stiffness), 0, 1)
    out = []
    for i in range(n):
        ph = 2 * np.pi * i / n
        dx = amp * u ** 2 * np.sin(ph - lag * u)
        f = np.zeros_like(rgba)
        if pixel:
            for r in rows:
                s = int(np.rint(dx[r]))
                f[r] = np.roll(rgba[r], s, axis=0)
                if s > 0:
                    f[r, :s] = 0
                elif s < 0:
                    f[r, s:] = 0
        else:
            import cv2
            h, w = rgba.shape[:2]
            mx = (np.arange(w)[None, :] - dx[:, None]).astype(np.float32)
            my = np.repeat(y[:, None], w, 1).astype(np.float32)
            f = cv2.remap(rgba, mx, my, cv2.INTER_LINEAR, borderMode=cv2.BORDER_CONSTANT, borderValue=0)
        out.append(f)
    return out


def settings(job: Job) -> dict:
    s = dict(DEFAULTS)
    s.update({k: float(v) for k, v in (job.read_meta()["inputs"].get("sway") or {}).items() if k in DEFAULTS})
    return s


def source(job: Job, facing: str):
    """The picture that sways: the facing when there is one, else (props have no facings, only an anchor and a
    stack) the approved anchor stands in for S. None when neither exists."""
    face = job.root / "02_facings" / f"{facing}.png"
    if face.exists():
        return face
    anchor = job.root / "01_anchor" / "anchor.png"
    if facing == "S" and anchor.exists() and job.read_meta()["stages"].get("anchor", {}).get("status") == "approved":
        return anchor
    return None


def facings(job: Job) -> list[str]:
    """Every facing that can sway: the generated facings, else S from the anchor."""
    have = sorted(p.stem for p in (job.root / "02_facings").glob("*.png") if p.stem in ("S", "SW", "W", "NW", "N", "NE", "E", "SE"))
    return have or (["S"] if source(job, "S") else [])


def snapshot(job: Job, facing: str, s: dict, palette) -> dict:
    """What the sway frames depend on (processing receipt): the source picture and the settings."""
    from ..prompts import styles
    src = source(job, facing)
    return receipt.snapshot(job.root, [src if src else job.root / "02_facings" / f"{facing}.png"],
                            {"sway": {k: s[k] for k in DEFAULTS}, "style": styles.of_job(job), "palette": palette})


def make(job: Job, profile: GameProfile, facing: str, strength: float | None = None, stiffness: float | None = None,
         counts=(12, 24)) -> dict:
    """Write the 'sway' action for one facing (CPU, a second or two). Left in review."""
    from ..pixel import chroma
    from ..pixel.pipeline import PixelParams, pixelize
    from ..prompts import styles
    from . import job_palette, stages
    face = source(job, facing)
    if face is None:
        raise FileNotFoundError(f"facing {facing} not generated (and no approved anchor to sway)")
    if face.parent.name == "02_facings":
        job.require_approved("facings")
    s = settings(job)
    for k, v, lo, hi in (("strength", strength, 0.0, 1.0), ("stiffness", stiffness, 0.0, 0.9)):
        if v is not None:
            if not lo <= float(v) <= hi:
                raise ValueError(f"{k} must be between {lo} and {hi}")
            s[k] = float(v)
    job.update_inputs(sway=s)
    rgb = np.array(Image.open(face).convert("RGB"))
    key = chroma.key(rgb)
    ys = np.where((key[..., 3] > 0).any(1))[0]
    if not len(ys):
        raise ValueError(f"facing {facing} is empty")
    pixel = styles.get(styles.of_job(job))["post"] == "pixel"
    if pixel:
        pal = job_palette.resolve(job, profile)[0]
        size = profile.pixel_size or max(1, round((ys[-1] - ys[0] + 1) / profile.sprite_height_px))
        res = pixelize([rgb], PixelParams(palette=pal, pixel_size=size, outline=profile.outline, despill=profile.despill))
        if not isinstance(pal, list):
            job_palette.lock_from_clip(job, res.palette, f"{facing}/{ACTION}")
        art, palette = res.rgba(0), res.palette
        grid = {"size": res.grid.size, "source": res.grid.source, "resample": res.resample}
    else:
        k = profile.sprite_height_px / (ys[-1] - ys[0] + 1)
        im = Image.fromarray(key)
        art = np.array(im.resize((max(1, round(im.width * k)), max(1, round(im.height * k))), Image.LANCZOS))
        palette, grid = None, {"size": 1, "source": "resize", "resample": "lanczos"}
    pal_hex = None if palette is None else [f"#{r:02x}{g:02x}{b:02x}" for r, g, b in np.asarray(palette).tolist()]
    tracked = {"version": 1, "profile_palette": profile.locked_palette is not None, "counts": list(counts),
               "loop": True, "inputs": snapshot(job, facing, s, pal_hex)}
    sets = {str(n): (frames(art, n, s["strength"], s["stiffness"], pixel=pixel), list(range(n))) for n in counts}
    info = stages._write_pixel_sets(job, profile, facing, ACTION, sets, palette,
                                    {"grid": grid, "method": "sway", "sway": s, "processing": tracked})
    d = job.action_dir(facing, ACTION)
    d.mkdir(parents=True, exist_ok=True)
    (d / "selection_report.json").write_text(json.dumps(          # the loop flag playback and the manifest read
        {"loop": True, "sets": {n: {"indices": list(range(int(n)))} for n in sets}, "source": {"method": "sway"}},
        indent=2))
    (d / "action_report.json").write_text(json.dumps({"mode_used": "sway", "facing": facing, "action": ACTION,
                                                      "settings": s, "loop": True}, indent=2))
    job.set_stage(f"action:{facing}/{ACTION}", "review", mode="sway", **s)
    return {"facing": facing, "sets": {n: v["frames"] for n, v in info["sets"].items()}, "settings": s}
