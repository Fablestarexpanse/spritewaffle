"""Write the golden file for the OpenCV pieces the Rust sheet import uses (crates/sw-frames `cv`;
crates/sw-gen/tests/sheet_cv_parity.rs): `cv2.resize` with INTER_LANCZOS4 and INTER_AREA on 8-bit RGBA,
`cv2.GaussianBlur(mask, (3, 3), 0.6)` on 0/1 float masks (and the alpha bytes made from it, as the sheet import
does), and `cv2.connectedComponentsWithStats(mask, connectivity=8)`.

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_sheet_cv_golden.py
Inputs are random (fixed seed) and kept as PNG; outputs are kept as SHA-256 of their raw bytes (little-endian).
"""
from __future__ import annotations

import hashlib
import json
import shutil
from pathlib import Path

import cv2
import numpy as np
from PIL import Image

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/sheet_cv"


def sha(a: np.ndarray) -> str:
    return hashlib.sha256(np.ascontiguousarray(a).tobytes()).hexdigest()


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    OUT.mkdir(parents=True)
    r = np.random.default_rng(20261212)
    golden = {"resize": [], "blur": [], "components": []}
    sizes = [(1, 1, 3, 2), (1, 3, 5, 1), (2, 2, 9, 9), (7, 5, 7, 11), (5, 7, 12, 7), (40, 30, 45, 60), (13, 9, 100, 140),
             (300, 200, 307, 461), (120, 41, 371, 1088), (64, 64, 64, 64), (30, 20, 20, 30),
             (16, 27, 178, 56), (39, 27, 89, 168)]     # the last two: sizes where (x + 3) in float or double differs
    for i, (h, w, dh, dw) in enumerate(sizes):
        img = r.integers(0, 256, (h, w, 4), dtype=np.uint8)
        if i % 3 == 0:                                   # smooth parts too, as drawn figures have
            img[..., :3] = np.linspace(0, 255, w, dtype=np.uint8)[None, :, None]
        name = f"rgba_{i}.png"
        Image.fromarray(img, "RGBA").save(OUT / name)
        golden["resize"].append({"in": name, "size": [dw, dh], "how": "lanczos4",
                                 "out": sha(cv2.resize(img, (dw, dh), interpolation=cv2.INTER_LANCZOS4))})
        if dw <= w and dh <= h:
            golden["resize"].append({"in": name, "size": [dw, dh], "how": "area",
                                     "out": sha(cv2.resize(img, (dw, dh), interpolation=cv2.INTER_AREA))})
    for i, (h, w, dh, dw) in enumerate([(400, 240, 369, 221), (500, 300, 231, 139), (90, 31, 45, 15), (77, 50, 76, 49), (60, 40, 30, 20)]):
        img = r.integers(0, 256, (h, w, 4), dtype=np.uint8)
        name = f"area_{i}.png"
        Image.fromarray(img, "RGBA").save(OUT / name)
        golden["resize"].append({"in": name, "size": [dw, dh], "how": "area",
                                 "out": sha(cv2.resize(img, (dw, dh), interpolation=cv2.INTER_AREA))})
    shapes = [(1, 1), (1, 9), (9, 1), (2, 2), (3, 17), (5, 8), (6, 16), (11, 23), (40, 33), (64, 2049), (300, 451)]
    for i, (h, w) in enumerate(shapes):
        m = r.random((h, w)) < r.uniform(0.2, 0.8)
        if i % 2:
            m[h // 4: 3 * h // 4 + 1, w // 4: 3 * w // 4 + 1] = True      # solid insides, as a figure's mask
        name = f"mask_{i}.png"
        Image.fromarray((m * 255).astype(np.uint8), "L").save(OUT / name)
        b = cv2.GaussianBlur(m.astype(np.float32), (3, 3), 0.6)
        golden["blur"].append({"in": name, "out": sha(b.astype("<f4")), "alpha": sha((b * 255).astype(np.uint8))})
        k, lab, st, cen = cv2.connectedComponentsWithStats(m.astype(np.uint8), connectivity=8)
        golden["components"].append({"in": name, "labels": sha(lab.astype("<u4")), "stats": st[1:].tolist(),
                                     "centres": cen[1:].tolist()})
    (OUT / "cv.json").write_text(json.dumps(golden, indent=1), encoding="utf-8", newline="\n")
    print({k: len(v) for k, v in golden.items()})


if __name__ == "__main__":
    main()
