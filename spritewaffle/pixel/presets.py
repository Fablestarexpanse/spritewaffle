"""Named palette presets for the job / project palette picker.

Classic palettes are the published colour lists of hardware and well-known community palettes (typed in
here, credited per entry). The SpriteWaffle palettes are our own: hue-shifted ramps built in OKLCH, where a
colour's darker steps lean cool and its lighter steps lean warm, the usual pixel-art practice.
"""
from __future__ import annotations

import numpy as np

CLASSIC = {
    "pico8": ("PICO-8 (16)", "Lexaloffle PICO-8 fantasy console",
              "000000 1d2b53 7e2553 008751 ab5236 5f574f c2c3c7 fff1e8 ff004d ffa300 ffec27 00e436 29adff 83769c ff77a8 ffccaa"),
    "gameboy": ("Game Boy (4)", "Nintendo Game Boy DMG greens",
                "0f380f 306230 8bac0f 9bbc0f"),
    "db16": ("DawnBringer 16", "DawnBringer, Pixeljoint",
             "140c1c 442434 30346d 4e4a4e 854c30 346524 d04648 757161 597dce d27d2c 8595a1 6daa2c d2aa99 6dc2ca dad45e deeed6"),
    "sweetie16": ("Sweetie 16", "GrafxKid",
                  "1a1c2c 5d275d b13e53 ef7d57 ffcd75 a7f070 38b764 257179 29366f 3b5dc9 41a6f6 73eff7 f4f4f4 94b0c2 566c86 333c57"),
    "endesga32": ("ENDESGA 32", "ENDESGA",
                  "be4a2f d77643 ead4aa e4a672 b86f50 733e39 3e2731 a22633 e43b44 f77622 feae34 fee761 63c74d 3e8948 265c42 "
                  "193c3e 124e89 0099db 2ce8f5 ffffff c0cbdc 8b9bb4 5a6988 3a4466 262b44 181425 ff0044 68386c b55088 f6757a "
                  "e8b796 c28569"),
    "c64": ("Commodore 64 (16)", "Commodore 64, Pepto's measured colours",
            "000000 ffffff 68372b 70a4b2 6f3d86 588d43 352879 b8c76f 6f4f25 433900 9a6759 444444 6c6c6c 9ad284 6c5eb5 959595"),
    "zx": ("ZX Spectrum (15)", "Sinclair ZX Spectrum, normal and bright",
           "000000 0000d7 d70000 d700d7 00d700 00d7d7 d7d700 d7d7d7 0000ff ff0000 ff00ff 00ff00 00ffff ffff00 ffffff"),
    "cga": ("CGA (4)", "IBM CGA mode 4, palette 1 high",
            "000000 55ffff ff55ff ffffff"),
}


def _oklch_to_hex(L: float, C: float, h: float) -> str:
    from .color import oklab_to_srgb
    lab = np.array([[[L, C * np.cos(np.radians(h)), C * np.sin(np.radians(h))]]])
    rgb = np.clip(np.rint(oklab_to_srgb(lab)), 0, 255).astype(int)[0, 0]
    return "#%02x%02x%02x" % tuple(rgb)


def ramp(hue: float, steps: int = 4, shift: float = 28.0, lo: float = 0.28, hi: float = 0.88,
         chroma: float = 0.11) -> list[str]:
    """One colour ramp, dark to light: lightness evenly spread, hue turned toward blue in the shadows and
    toward yellow in the lights, chroma highest in the middle."""
    out = []
    for i in range(steps):
        t = i / max(1, steps - 1)
        L = lo + (hi - lo) * t
        h = hue + shift * (t - 0.5) * (1 if 90 < (hue % 360) < 270 else -1)
        C = chroma * (0.55 + 0.45 * np.sin(np.pi * t))
        out.append(_oklch_to_hex(L, C, h))
    return out


def _own(spec: list[tuple[float, int, float]], greys: int) -> str:
    cols = []
    for hue, steps, chroma in spec:
        cols += ramp(hue, steps, chroma=chroma)
    cols += ramp(260, greys, shift=10, lo=0.18, hi=0.96, chroma=0.012)
    return " ".join(c.lstrip("#") for c in dict.fromkeys(cols))


OWN = {
    "waffle_fantasy": ("SpriteWaffle Fantasy (24)", "SpriteWaffle: hue-shifted OKLCH ramps (skin, leather, foliage, sky, "
                       "blood, gold) and greys", [(50, 4, 0.10), (60, 3, 0.07), (140, 4, 0.12), (245, 4, 0.11),
                                                  (25, 3, 0.15), (85, 3, 0.13)], 3),
    "waffle_dungeon": ("SpriteWaffle Dungeon (16)", "SpriteWaffle: dark stone, torchlight and moss ramps",
                       [(270, 4, 0.05), (55, 4, 0.14), (130, 3, 0.09), (300, 2, 0.10)], 3),
}


def names() -> list[dict]:
    out = [{"id": k, "label": v[0], "source": v[1], "colours": len(v[2].split())} for k, v in CLASSIC.items()]
    for k, (label, source, spec, greys) in OWN.items():
        out.append({"id": k, "label": label, "source": source, "colours": len(get(k))})
    return out


def get(name: str) -> list[str]:
    if name in CLASSIC:
        return ["#" + c for c in CLASSIC[name][2].split()]
    if name in OWN:
        _, _, spec, greys = OWN[name]
        return ["#" + c for c in _own(spec, greys).split()]
    raise ValueError(f"no palette preset {name!r}; known: {', '.join(list(CLASSIC) + list(OWN))}")


def label(name: str) -> str:
    return (CLASSIC.get(name) or OWN.get(name))[0]
