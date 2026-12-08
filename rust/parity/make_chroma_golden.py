"""Write the golden pictures for the Rust chroma key (crates/sw-pixel/src/chroma.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_chroma_golden.py
Made-up pictures only, drawn here with a fixed random seed. Each has what the key has rules for: an
off-green compressed background, a sprite with a dark outline, enclosed gaps of exact green, speckled
green gaps, black fills ringed by green, black fills touching the outline inside a green loop, small
islands, dark specks, a green part of the sprite's own. For each picture three files are written:
  <name>.png       the input
  <name>.key.png   chroma.key(...)                 RGBA, despill on the edge band
  <name>.flat.png  generate.flatten_background(...) RGB, despill everywhere, on pure green
"""
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

from spritewaffle.core.generate import flatten_background
from spritewaffle.pixel import chroma

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-pixel" / "tests" / "golden" / "chroma"


def figure(w, h, rng, bg=(0, 255, 0), noise=0, scale=1.0):
    """A made-up figure: body, head, two arms away from the body, two legs, on a green background."""
    img = Image.new("RGB", (w, h), bg)
    d = ImageDraw.Draw(img)
    s = lambda v: int(v * scale)
    cx, top = w // 2, h // 5
    out = (20, 16, 24)
    d.ellipse([cx - s(14), top - s(26), cx + s(14), top], fill=(224, 172, 140), outline=out, width=2)       # head
    d.rectangle([cx - s(18), top, cx + s(18), top + s(46)], fill=(70, 90, 190), outline=out, width=2)        # body
    d.rectangle([cx - s(34), top + s(4), cx - s(24), top + s(44)], fill=(224, 172, 140), outline=out, width=2)   # arms
    d.rectangle([cx + s(24), top + s(4), cx + s(34), top + s(44)], fill=(224, 172, 140), outline=out, width=2)
    d.rectangle([cx - s(34), top + s(40), cx + s(34), top + s(46)], fill=(120, 80, 40), outline=out, width=2)    # belt joins arms: closes two gaps
    d.rectangle([cx - s(16), top + s(46), cx - s(4), top + s(86)], fill=(60, 60, 70), outline=out, width=2)      # legs
    d.rectangle([cx + s(4), top + s(46), cx + s(16), top + s(86)], fill=(60, 60, 70), outline=out, width=2)
    d.rectangle([cx - s(18), top + s(84), cx + s(18), top + s(90)], fill=(90, 50, 30), outline=out, width=2)     # feet joined: closes the leg gap
    d.rectangle([cx - s(8), top + s(10), cx + s(8), top + s(22)], fill=(40, 200, 60), outline=out)               # a green badge of its own
    a = np.array(img).astype(int)
    if noise:
        a = a + rng.integers(-noise, noise + 1, a.shape)
    return np.clip(a, 0, 255).astype(np.uint8), (cx, top, s)


def pictures():
    rng = np.random.default_rng(20261208)
    # clean: exact green, gaps of exact green
    a, _ = figure(160, 200, rng)
    yield "clean", a
    # compressed: off-green background with noise, as a video frame
    a, _ = figure(160, 200, rng, bg=(18, 236, 30), noise=10)
    yield "compressed", a
    # speckled: the enclosed gaps are green full of dark speckle
    a, (cx, top, s) = figure(200, 240, rng, scale=1.3)
    for x0, x1, y0, y1 in ((cx - s(23), cx - s(19), top + s(6), top + s(39)), (cx + s(19), cx + s(23), top + s(6), top + s(39)),
                           (cx - s(3), cx + s(3), top + s(48), top + s(83))):
        gap = a[y0:y1, x0:x1]
        speck = rng.random(gap.shape[:2]) < 0.3
        gap[:] = np.where(speck[..., None], rng.integers(0, 40, gap.shape), np.clip(np.array([30, 200, 40]) + rng.integers(-25, 26, gap.shape), 0, 255))
    yield "speckled", a
    # black_fill: one gap filled black inside a thin green line, one black fill merged into the outline
    a, (cx, top, s) = figure(200, 240, rng, scale=1.3)
    a[top + s(8):top + s(38), cx - s(22):cx - s(20)] = (0, 0, 0)
    a[top + s(48):top + s(84), cx - s(2):cx + s(3)] = (4, 6, 4)
    a[top + s(48):top + s(84), cx - s(3)] = (10, 240, 14)
    a[top + s(8):top + s(38), cx + s(19):cx + s(24)] = (2, 2, 2)
    a[top + s(8):top + s(38), cx + s(19)] = (0, 250, 0)
    a[top + s(8):top + s(38), cx + s(23)] = (0, 250, 0)
    a[top + s(8), cx + s(19):cx + s(24)] = (0, 250, 0)
    a[top + s(37), cx + s(19):cx + s(24)] = (0, 250, 0)
    yield "black_fill", a
    # islands: stray blobs and dark specks around and inside the gaps, on a noisy background
    a, (cx, top, s) = figure(240, 260, rng, bg=(8, 246, 12), noise=6, scale=1.3)
    for _ in range(60):
        x, y, r = int(rng.integers(4, 236)), int(rng.integers(4, 256)), int(rng.integers(1, 4))
        a[y - r:y + r, x - r:x + r] = rng.integers(0, 256, 3) if rng.random() < 0.5 else rng.integers(0, 40, 3)
    yield "islands", a
    # not_green: a border that is not near green keeps the background colour at exact #00FF00
    a, _ = figure(120, 150, rng, bg=(200, 40, 40), scale=0.8)
    a[30:60, 10:30] = (0, 255, 0)
    yield "not_green", a
    # random: blobs of every kind, to exercise the component code
    a = np.zeros((180, 260, 3), np.uint8)
    a[:] = (0, 255, 0)
    for _ in range(140):
        x, y = int(rng.integers(0, 250)), int(rng.integers(0, 170))
        ww, hh = int(rng.integers(1, 26)), int(rng.integers(1, 26))
        kind = rng.random()
        colour = (rng.integers(0, 256, 3) if kind < 0.4 else rng.integers(0, 48, 3) if kind < 0.6 else
                  np.clip(np.array([20, 220, 30]) + rng.integers(-40, 41, 3), 0, 255) if kind < 0.85 else (0, 255, 0))
        a[y:y + hh, x:x + ww] = colour
    yield "random", a
    # loop: an enclosed gap filled black that joins the body outline through a 2 px break in its thin green
    # line (so the black is one region with the whole outline; only the closed loop finds it)
    a, (cx, top, s) = figure(420, 520, rng, scale=3.0)
    a[top + s(4):top + s(4) + 3, cx + s(18):cx + s(24)] = (20, 16, 24)          # a shoulder closes the gap at the top
    x0, x1, y0, y1 = cx + s(18) + 1, cx + s(24) - 1, top + s(8), top + s(36)
    a[y0:y1, x0:x1] = (3, 3, 3)
    a[y0, x0:x1] = a[y1 - 1, x0:x1] = (0, 250, 0)
    a[y0:y1, x0] = a[y0:y1, x1 - 1] = (0, 250, 0)
    a[y0 + 30:y0 + 32, x0] = (3, 3, 3)
    yield "loop", a
    # notch: an enclosed speckled-green gap with a dark bar 3 px thick reaching into it from the outline;
    # the closing around the gap takes the bar, the speck rule alone would need more passes than it has
    a, (cx, top, s) = figure(420, 520, rng, scale=3.0)
    a[top + s(4):top + s(4) + 3, cx + s(18):cx + s(24)] = (20, 16, 24)
    x0, x1, y0, y1 = cx + s(18) + 1, cx + s(24) - 1, top + s(4) + 3, top + s(40) - 1
    gap = a[y0:y1, x0:x1]
    gap[:] = np.clip(np.array([34, 216, 36]) + rng.integers(-6, 7, gap.shape), 0, 255)
    a[y0 + 40:y0 + 43, x0:x0 + 13] = (5, 5, 5)
    yield "notch", a
    yield "one_pixel", np.array([[[0, 255, 0]]], np.uint8)
    yield "all_sprite", np.full((20, 30, 3), 90, np.uint8)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob("*.png"):
        old.unlink()
    for name, rgb in pictures():
        Image.fromarray(rgb).save(OUT / f"{name}.png")
        keyed = chroma.key(rgb)
        Image.fromarray(keyed, "RGBA").save(OUT / f"{name}.key.png")
        flatten_background(Image.fromarray(rgb), OUT / f"{name}.flat.png")
        plain = chroma.key(rgb, clean_holes=False)
        print(f"{name:12} {rgb.shape[1]}x{rgb.shape[0]}  keyed {int((keyed[..., 3] == 0).sum()):6}  of which by the gap cleanup {int(((keyed[..., 3] == 0) & (plain[..., 3] > 0)).sum()):5}")
