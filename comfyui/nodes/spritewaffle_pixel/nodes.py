"""SpriteWaffle pixel nodes for ComfyUI: turn AI renders into true pixel art inside a workflow.

Our own pipeline (spritewaffle.pixel), the same one the SpriteWaffle app uses: background keying, grid detection
with a target-height fallback, one grid and ONE palette for the whole batch (a clip's frames stay consistent),
OKLab palette fitting or a named preset, orphan-pixel cleanup and outlines. The installer copies spritewaffle/pixel
into ./sw_pixel so the pack needs nothing pip-installed (numpy and OpenCV ship with ComfyUI).

ComfyUI conventions: IMAGE is a float tensor [B, H, W, C] in 0..1; MASK is [B, H, W] where 1 = transparent
(as LoadImage gives it), so JoinImageWithAlpha / SaveImage-with-alpha nodes get the cut-out back.
"""
from __future__ import annotations

import json
import os

import numpy as np

try:                                                   # vendored copy (installed pack)
    from .sw_pixel import chroma, presets
    from .sw_pixel.pipeline import PixelParams, pixelize
except ImportError:                                    # running from the SpriteWaffle repo
    from spritewaffle.pixel import chroma, presets
    from spritewaffle.pixel.pipeline import PixelParams, pixelize

PRESETS = ["none"] + [p["id"] for p in presets.names()]
BACKGROUNDS = ["green", "border", "mask", "none"]


def _to_u8(image) -> list[np.ndarray]:
    a = image.detach().cpu().numpy() if hasattr(image, "detach") else np.asarray(image)
    return [np.clip(np.rint(f[..., :3] * 255), 0, 255).astype(np.uint8) for f in a]


def _to_tensor(frames: list[np.ndarray]):
    import torch
    return torch.from_numpy(np.stack(frames).astype(np.float32) / 255.0)


def border_cutout(rgb: np.ndarray, tolerance: int = 24) -> np.ndarray:
    """Alpha for a sprite on a plain background of any colour: the background colour is the median of the
    image border, and only background pixels CONNECTED to the border go transparent, so the same colour
    inside the sprite survives."""
    import cv2
    h, w = rgb.shape[:2]
    edge = np.concatenate([rgb[0], rgb[-1], rgb[:, 0], rgb[:, -1]]).astype(np.int16)
    bg = np.median(edge, axis=0)
    near = (np.abs(rgb.astype(np.int16) - bg).max(-1) <= tolerance).astype(np.uint8)
    seeds = np.zeros((h + 2, w + 2), np.uint8)
    filled = near.copy()
    for y, x in [(0, i) for i in range(w)] + [(h - 1, i) for i in range(w)] + [(i, 0) for i in range(h)] + [(i, w - 1) for i in range(h)]:
        if filled[y, x] == 1:
            cv2.floodFill(filled, seeds, (x, y), 2)
    return np.where(filled == 2, 0, 255).astype(np.uint8)


def _rgba(frames: list[np.ndarray], background: str, mask, tolerance: int) -> list[np.ndarray]:
    out = []
    m = None
    if background == "mask" and mask is not None:
        m = (mask.detach().cpu().numpy() if hasattr(mask, "detach") else np.asarray(mask))
        if m.ndim == 2:
            m = m[None]
    for i, f in enumerate(frames):
        if background == "green":
            out.append(chroma.key(f, despill="all"))
        elif background == "border":
            out.append(np.dstack([f, border_cutout(f, tolerance)]))
        elif background == "mask" and m is not None:
            a = np.rint((1.0 - m[min(i, len(m) - 1)]) * 255).astype(np.uint8)
            out.append(np.dstack([f, a]))
        else:
            out.append(np.dstack([f, np.full(f.shape[:2], 255, np.uint8)]))
    return out


def trim_batch(cells: list[np.ndarray], margin: int = 1) -> list[np.ndarray]:
    """Crop RGBA frames to the union of their opaque pixels plus a margin: one box, so frames stay aligned."""
    seen = np.any(np.stack([c[..., 3] > 0 for c in cells]), axis=0)
    if not seen.any():
        return cells
    ys, xs = np.nonzero(seen)
    h, w = seen.shape
    y0, y1 = max(0, ys.min() - margin), min(h, ys.max() + 1 + margin)
    x0, x1 = max(0, xs.min() - margin), min(w, xs.max() + 1 + margin)
    return [c[y0:y1, x0:x1] for c in cells]


def _preview(rgba: np.ndarray, scale: int) -> np.ndarray:
    """Upscaled by whole pixels on a two-tone checker, so transparency reads in ComfyUI's preview."""
    big = np.kron(rgba, np.ones((scale, scale, 1), np.uint8))
    h, w = big.shape[:2]
    cell = max(4, scale * 2)
    yy, xx = np.mgrid[0:h, 0:w]
    checker = np.where(((yy // cell + xx // cell) % 2)[..., None] == 0, 46, 62).astype(np.uint8) * np.ones(3, np.uint8)
    a = big[..., 3:4].astype(np.float32) / 255
    return np.rint(big[..., :3] * a + checker * (1 - a)).astype(np.uint8)


class SpriteWafflePixelize:
    """AI render(s) -> true pixel art: one pixel per art pixel, one shared grid and palette for the batch."""

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {
                    "image": ("IMAGE",),
                    "background": (BACKGROUNDS, {"default": "green",
                                                 "tooltip": "green: key #00FF00; border: remove the plain colour around the sprite; mask: use the mask input; none: keep everything"}),
                    "target_height": ("INT", {"default": 64, "min": 0, "max": 1024,
                                              "tooltip": "Sprite height in art pixels when no clean grid is found. 0: only use the detected grid"}),
                    "pixel_size": ("INT", {"default": 0, "min": 0, "max": 128,
                                           "tooltip": "Source pixels per art pixel; 0 detects it (falls back to target_height)"}),
                    "palette_size": ("INT", {"default": 16, "min": 2, "max": 256}),
                    "palette_preset": (PRESETS, {"default": "none", "tooltip": "Use a named palette instead of fitting one"}),
                    "outline": (["none", "dark_1px", "selout"], {"default": "none"}),
                    "cleanup": ("BOOLEAN", {"default": True, "tooltip": "Remove lone stray pixels"}),
                    "preview_scale": ("INT", {"default": 8, "min": 1, "max": 32}),
                    "border_tolerance": ("INT", {"default": 24, "min": 0, "max": 255}),
                },
                "optional": {"mask": ("MASK",),
                             "trim": ("BOOLEAN", {"default": True,
                                                  "tooltip": "Crop every frame to the sprite (one box for the whole batch, 1 px margin)"})}}

    RETURN_TYPES = ("IMAGE", "MASK", "IMAGE", "STRING")
    RETURN_NAMES = ("pixels", "mask", "preview", "info")
    FUNCTION = "run"
    CATEGORY = "SpriteWaffle"

    def run(self, image, background, target_height, pixel_size, palette_size, palette_preset, outline, cleanup,
            preview_scale, border_tolerance, mask=None, trim=True):
        rgba = _rgba(_to_u8(image), background, mask, border_tolerance)
        palette = presets.get(palette_preset) if palette_preset != "none" else palette_size
        res = pixelize(rgba, PixelParams(palette=palette, pixel_size=pixel_size or None,
                                         target_height=target_height or None, outline=outline,
                                         orphan_delta=0.1 if cleanup else 0.0))
        cells = [res.rgba(i) for i in range(len(rgba))]
        if trim:
            cells = trim_batch(cells)
        pixels = _to_tensor([c[..., :3] for c in cells])
        alpha = np.stack([1.0 - c[..., 3].astype(np.float32) / 255 for c in cells])
        import torch
        info = {"frames": len(cells), "size": [int(cells[0].shape[1]), int(cells[0].shape[0])],
                "grid": {"size": int(res.grid.size), "ox": int(res.grid.ox), "oy": int(res.grid.oy),
                         "source": res.grid.source}, "resample": round(float(res.resample), 4),
                "palette": ["#%02x%02x%02x" % tuple(int(v) for v in c) for c in res.palette]}
        preview = _to_tensor([_preview(c, preview_scale) for c in cells])
        return (pixels, torch.from_numpy(alpha), preview, json.dumps(info))


class SpriteWaffleBackground:
    """Cut the sprite out: green key (#00FF00, despilled edges) or the plain border colour."""

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"image": ("IMAGE",), "method": (["green", "border"], {"default": "green"}),
                             "border_tolerance": ("INT", {"default": 24, "min": 0, "max": 255})}}

    RETURN_TYPES = ("IMAGE", "MASK")
    RETURN_NAMES = ("image", "mask")
    FUNCTION = "run"
    CATEGORY = "SpriteWaffle"

    def run(self, image, method, border_tolerance):
        import torch
        rgba = _rgba(_to_u8(image), method, None, border_tolerance)
        img = _to_tensor([f[..., :3] for f in rgba])
        return (img, torch.from_numpy(np.stack([1.0 - f[..., 3].astype(np.float32) / 255 for f in rgba])))


class SpriteWaffleSaveSprite:
    """Save frames as PNG WITH transparency (ComfyUI's Save Image drops the mask), one file per frame plus a
    horizontal strip when there are several."""

    @classmethod
    def INPUT_TYPES(cls):
        return {"required": {"pixels": ("IMAGE",), "mask": ("MASK",),
                             "filename_prefix": ("STRING", {"default": "spritewaffle/sprite"}),
                             "strip": ("BOOLEAN", {"default": True})}}

    RETURN_TYPES = ()
    OUTPUT_NODE = True
    FUNCTION = "save"
    CATEGORY = "SpriteWaffle"

    def save(self, pixels, mask, filename_prefix, strip):
        from PIL import Image
        import folder_paths
        out_dir, name, counter, sub, _ = folder_paths.get_save_image_path(filename_prefix, folder_paths.get_output_directory(),
                                                                         pixels.shape[2], pixels.shape[1])
        frames = [np.dstack([f, np.rint((1 - m) * 255).astype(np.uint8)])
                  for f, m in zip(_to_u8(pixels), mask.detach().cpu().numpy())]
        results = []
        for i, f in enumerate(frames):
            fn = f"{name}_{counter:05}_{i:03}.png"
            Image.fromarray(f, "RGBA").save(os.path.join(out_dir, fn))
            results.append({"filename": fn, "subfolder": sub, "type": "output"})
        if strip and len(frames) > 1:
            fn = f"{name}_{counter:05}_strip.png"
            Image.fromarray(np.concatenate(frames, axis=1), "RGBA").save(os.path.join(out_dir, fn))
            results.append({"filename": fn, "subfolder": sub, "type": "output"})
        return {"ui": {"images": results}}


NODE_CLASS_MAPPINGS = {"SpriteWafflePixelize": SpriteWafflePixelize, "SpriteWaffleBackground": SpriteWaffleBackground,
                       "SpriteWaffleSaveSprite": SpriteWaffleSaveSprite}
NODE_DISPLAY_NAME_MAPPINGS = {"SpriteWafflePixelize": "SpriteWaffle Pixelize (AI to real pixel art)",
                              "SpriteWaffleBackground": "SpriteWaffle Remove Background",
                              "SpriteWaffleSaveSprite": "SpriteWaffle Save Sprite (with alpha)"}
