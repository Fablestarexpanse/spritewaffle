"""Write the golden file for the Rust pixelizer (crates/sw-pixel: grid, palette, cleanup, pipeline).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_pixel_golden.py
Made-up clips only, drawn here with a fixed seed: a walking figure on green (no grid: the fallback size),
real pixel art blown up 6x off its phase (a detected grid), a fixed palette, a family palette, dark green
mush in the gaps, soft alpha, an empty clip and a manual pixel size. For each: Python's keyed frames
(hash), edge profiles, grid, saliency weights, k-means and merged palette, and the final indices.
"""
import hashlib
import json
import shutil
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageDraw

from spritewaffle.pixel import chroma, grid as gridmod, palette as palmod
from spritewaffle.pixel.color import srgb_to_oklab
from spritewaffle.pixel.pipeline import PixelParams, _ensure_rgba, pixelize

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-pixel" / "tests" / "golden" / "pixel"
rng = np.random.default_rng(11)


def figure(w, h, t, mush=False):
    img = Image.new("RGB", (w, h), (0, 255, 0))
    dr = ImageDraw.Draw(img)
    cx, top, out = w // 2, h // 6, (20, 16, 24)
    sw = int(10 * np.sin(t))
    dr.ellipse([cx - 14, top - 26, cx + 14, top], fill=(224, 172, 140), outline=out, width=2)
    dr.ellipse([cx - 6, top - 16, cx - 2, top - 12], fill=(30, 60, 200))              # an eye: rare, must survive
    dr.rectangle([cx - 16, top, cx + 16, top + 46], fill=(150, 40, 50), outline=out, width=2)
    dr.rectangle([cx - 16, top + 20, cx + 16, top + 24], fill=(200, 170, 40))          # a belt
    dr.polygon([(cx - 16, top + 4), (cx - 26 - sw, top + 40), (cx - 18 - sw, top + 42)], fill=(224, 172, 140), outline=out)
    dr.polygon([(cx + 16, top + 4), (cx + 26 + sw, top + 40), (cx + 18 + sw, top + 42)], fill=(224, 172, 140), outline=out)
    dr.rectangle([cx - 14 + sw, top + 46, cx - 3 + sw, top + 92], fill=(60, 60, 70), outline=out, width=2)
    dr.rectangle([cx + 3 - sw, top + 46, cx + 14 - sw, top + 92], fill=(60, 60, 70), outline=out, width=2)
    if mush:                                                       # what a video model leaves between the legs
        dr.rectangle([cx - 2, top + 50, cx + 2, top + 88], fill=(10, 90, 12))
        dr.rectangle([cx - 1, top + 60, cx + 1, top + 64], fill=(5, 8, 5))
    a = np.array(img)
    return cv2.GaussianBlur(a, (0, 0), 0.6)                         # video softness: edges are never clean


def pixel_art(n, s=6, phase=(2, 3)):
    """A 40x40 sprite of flat blocks on a body, blown up s times, shifted by `phase`, a little blurred."""
    base = np.zeros((40, 40, 3), np.uint8)
    base[:] = (0, 255, 0)
    colours = rng.integers(0, 200, (7, 3))
    frames = []
    for i in range(n):
        b = base.copy()
        b[4:36, 8:32] = (90, 60, 40)                               # a body: edges on every row and column
        for k in range(30):
            y, x = 6 + (k * 7) % 26, 10 + (k * 5 + i) % 18
            b[y:y + 3, x:x + 2] = colours[k % 7]
        big = cv2.resize(b, None, fx=s, fy=s, interpolation=cv2.INTER_NEAREST)
        canvas = np.zeros((40 * s + 8, 40 * s + 8, 3), np.uint8)
        canvas[:] = (0, 255, 0)
        canvas[phase[1]:phase[1] + 40 * s, phase[0]:phase[0] + 40 * s] = big
        frames.append(cv2.GaussianBlur(canvas, (0, 0), 0.7))
    return frames


def soft(n):
    out = []
    for i in range(n):
        f = figure(160, 170, i / 2)
        keyed = chroma.key(f)
        a = cv2.GaussianBlur(keyed[..., 3], (0, 0), 1.5)              # soft alpha: cut at 128
        out.append(np.dstack([keyed[..., :3], a]))
    return out


def noisy(n):
    """Keyed frames (so the key's own cleanup is skipped) with specks of 9 and 16 px on the clear area
    (the 9 px ones go), and whole 3x3 cells a shade off the tunic (orphans at the 3 px grid)."""
    out = []
    for i in range(n):
        k = chroma.key(figure(200, 210, i / 2), despill="all")
        for j, (y, x) in enumerate([(21, 21), (30, 171), (180, 24), (189, 162)]):
            sz = 3 + j % 2
            k[y + i:y + i + sz, x:x + sz] = (120, 30, 160, 255)
        for y, x in [(41, 93), (65, 105), (71, 87)]:
            y, x = y - y % 3, x - x % 3
            k[y:y + 3, x:x + 3] = (172, 58, 66, 255)
        out.append(k)
    return out


def kmeans_cases():
    """Weighted k-means on random clouds, among them ones where a fourth start finds a better fit."""
    r = np.random.default_rng(5)
    out = []
    for t in range(50):
        n, k = int(r.integers(30, 120)), int(r.integers(3, 9))
        x = r.random((n, 3)) * [1, 0.4, 0.4] - [0, 0.2, 0.2]
        w = r.random(n) * 3 + 0.1
        if t in (3, 16, 17, 24, 0, 1):
            out.append({"x": x.tolist(), "w": w.tolist(), "k": k, "out": palmod.kmeans(x, w, k).tolist(),
                        "fourth_start_matters": not np.array_equal(palmod.kmeans(x, w, k), palmod.kmeans(x, w, k, n_init=3))})
    return out


CASES = [
    ("walk", lambda: [figure(200, 210, i / 2) for i in range(10)], dict(palette=12, target_height=40, loop=True)),
    ("pixelart", lambda: pixel_art(6), dict(palette=8)),
    ("fixed", lambda: [figure(180, 190, i / 3) for i in range(6)],
     dict(palette=["#140f18", "#e0ac8c", "#962832", "#c8aa28", "#3c3c46", "#1e3cc8", "#ffffff", "#7a5a40"],
          target_height=36, outline="dark_1px")),
    ("family", lambda: [figure(180, 190, i / 3) for i in range(6)],
     dict(palette=12, base_palette=["#140f18", "#e0ac8c", "#3c3c46", "#1e3cc8"], target_height=36, outline="selout")),
    ("gaps", lambda: [figure(200, 210, i / 2, mush=True) for i in range(6)], dict(palette=10, target_height=40, despill="edge", green_gaps=True)),
    ("soft", lambda: soft(5), dict(palette=10, target_height=34)),
    ("empty", lambda: [np.full((60, 60, 3), (0, 255, 0), np.uint8) for _ in range(3)], dict(palette=8, target_height=20)),
    ("manual", lambda: [figure(150, 160, i / 2) for i in range(4)], dict(palette=6, pixel_size=4, outline="none")),
    ("noisy", lambda: noisy(3), dict(palette=16, pixel_size=3)),
]


def h(a) -> str:
    return hashlib.sha256(np.ascontiguousarray(a).tobytes()).hexdigest()


def main():
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    cases = []
    for name, make, kw in CASES:
        frames = make()
        d = OUT / name
        d.mkdir()
        for i, f in enumerate(frames):
            Image.fromarray(f).save(d / f"{i:03d}.png")
        frames = [np.array(Image.open(p)) for p in sorted(d.glob("*.png"))]
        p = PixelParams(**kw)
        rgba = [_ensure_rgba(f, p.speck_px, p.despill, p.green_gaps) for f in frames]
        ex, ey = gridmod._edge_profile(rgba, 1), gridmod._edge_profile(rgba, 0)
        det = gridmod.detect(rgba)
        res = pixelize(frames, p)
        g = res.grid
        small_h, small_w = res.indices.shape[1:]
        case = {"name": name, "params": kw, "keyed": [h(f) for f in rgba],
                "ex": [float(v) for v in ex], "ey": [float(v) for v in ey],
                "detected": {"size": det.size, "ox": det.ox, "oy": det.oy, "score": float(det.score), "confident": bool(det.confident)},
                "grid": {"size": g.size, "ox": g.ox, "oy": g.oy, "score": float(g.score), "source": g.source},
                "resample": float(res.resample), "w": int(small_w), "h": int(small_h),
                "palette": [[int(c) for c in rgb] for rgb in res.palette],
                "indices": [[int(v) for v in f.ravel()] for f in res.indices]}
        # the palette fit's steps, on the same cells the pipeline fitted
        if not isinstance(p.palette, list) and not p.base_palette and not p.pixel_size:
            if abs(res.resample - 1.0) > 0.01:
                hh, ww = rgba[0].shape[:2]
                size = (max(1, round(ww * res.resample)), max(1, round(hh * res.resample)))
                rgba = [cv2.resize(f, size, interpolation=cv2.INTER_NEAREST) for f in rgba]
            small = np.stack([gridmod.downscale(f, g.size, g.ox, g.oy, p.alpha_threshold) for f in rgba])
            case["small"] = h(small)
            alpha = small[..., 3] > 0
            if alpha.any():
                lab = srgb_to_oklab(small[..., :3].astype(float))
                w = palmod.saliency_weights(lab, alpha)[alpha]
                case["saliency"] = [float(v) for v in w]
                x = lab[alpha]
                q = np.round(x, 3)
                uq, inv = np.unique(q, axis=0, return_inverse=True)
                inv = inv.ravel()
                ws = np.bincount(inv, weights=w)
                xs = np.zeros_like(uq)
                for c in range(3):
                    xs[:, c] = np.bincount(inv, weights=x[:, c] * w) / ws
                km = palmod.kmeans(xs, ws, int(p.palette), seed=p.seed)
                case["kmeans"] = [[float(v) for v in c] for c in km]
                case["merged"] = [[float(v) for v in c] for c in palmod.merge_close(km, xs, ws, 0.04)]
        cases.append(case)
        print(name, "grid", case["grid"], "colours", len(res.palette), "resample", round(res.resample, 4))
    (OUT / "kmeans.json").write_text(json.dumps(kmeans_cases()), encoding="utf-8")
    (OUT / "pixel.json").write_text(json.dumps(cases), encoding="utf-8")
    print(OUT, sum(1 for _ in OUT.rglob("*.png")), "pictures", round(sum(f.stat().st_size for f in OUT.rglob("*")) / 1024), "KB")


if __name__ == "__main__":
    main()
