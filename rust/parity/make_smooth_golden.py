"""Golden data for the Rust port of the painted styles' post-processing (`spritewaffle/pixel/smooth.py`).

Made-up pictures only, raw little-endian arrays next to a manifest (as make_dis_golden.py):
    area      cv2.resize(INTER_AREA) of float pictures (1 and 3 channels), whole and fractional scales
    cubic     cv2.resize(INTER_CUBIC) of float pictures (1 and 3 channels): Intel's IPP in cv2's wheel
    process   smooth.process on made-up green-screen frames

Run: .venv\\Scripts\\python rust\\parity\\make_smooth_golden.py
"""
from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path

import cv2
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from spritewaffle.pixel import smooth  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-frames/tests/golden/smooth"
rng = np.random.default_rng(11)
cases: list[dict] = []


def save(name: str, arr: np.ndarray) -> list:
    arr = np.ascontiguousarray(arr)
    dtype = {np.uint8: "u8", np.float32: "f32"}[arr.dtype.type]
    if arr.dtype == np.float32 and arr.nbytes > BIG and np.array_equal(arr, formula(*arr.shape[1::-1], arr.shape[2] if arr.ndim == 3 else 1)):
        return ["formula", dtype, list(arr.shape)]
    (OUT / f"{name}.bin").write_bytes(arr.astype(arr.dtype.newbyteorder("<")).tobytes())
    return [f"{name}.bin", dtype, list(arr.shape)]


def case(kind: str, name: str, params: dict, inputs: dict, outputs: dict):
    cases.append({"kind": kind, "name": name, "params": params,
                  "inputs": {k: save(f"{name}.{k}", v) for k, v in inputs.items()},
                  "outputs": {k: digest(v) if v.nbytes > BIG else save(f"{name}.out.{k}", v) for k, v in outputs.items()}})


BIG = 65536


def digest(arr: np.ndarray) -> list:
    """A big output as a checksum only (the bytes would bloat the repo): the sum of value_i * (2i + 1) mod 2^64 over
    its values as unsigned integers (float bits for f32). Any one changed value changes it."""
    arr = np.ascontiguousarray(arr)
    vals = arr.view(np.uint32) if arr.dtype == np.float32 else arr.astype(np.uint64)
    odd = np.arange(vals.size, dtype=np.uint64) * np.uint64(2) + np.uint64(1)
    total = int(np.sum(vals.reshape(-1).astype(np.uint64) * odd, dtype=np.uint64))
    return [f"sum64:{total}", {np.uint8: "u8", np.float32: "f32"}[arr.dtype.type], list(arr.shape)]


def src_picture(w: int, h: int, cn: int) -> np.ndarray:
    return formula(w, h, cn) if w * h * cn * 4 > BIG else picture(w, h, cn)


def green_frame(w: int, h: int, top: int, bottom: int, cx: int, colour: tuple, seed: int) -> np.ndarray:
    """A made-up figure (head, body, legs, a soft edge) on #00FF00 with a little video noise."""
    r = np.random.default_rng(seed)
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    tall = bottom - top
    head = ((xx - cx) / (tall * 0.14)) ** 2 + ((yy - top - tall * 0.13) / (tall * 0.13)) ** 2
    body = np.maximum(np.abs(xx - cx) / (tall * 0.17), np.abs(yy - top - tall * 0.45) / (tall * 0.2))
    legs = np.maximum(np.abs(np.abs(xx - cx) - tall * 0.08) / (tall * 0.05), np.abs(yy - top - tall * 0.82) / (tall * 0.18))
    cover = np.clip(1.5 - np.minimum(np.minimum(head, body), legs) * 1.5, 0, 1)[..., None]
    shade = (0.75 + 0.25 * np.sin(xx / 3.0) * np.cos(yy / 4.0))[..., None]
    fig = np.array(colour, np.float32) * shade
    out = fig * cover + np.array([0, 255, 0], np.float32) * (1 - cover)
    out += r.normal(0, 2.0, out.shape).astype(np.float32)
    return np.clip(out, 0, 255).round().astype(np.uint8)


def formula(w: int, h: int, cn: int) -> np.ndarray:
    """A big made-up picture both sides compute (the test rebuilds it): ((x*7919 + y*104729 + c*31) % 1000) * 0.255,
    zero in a checker of 13 x 11 blocks."""
    yy, xx, cc = np.mgrid[0:h, 0:w, 0:cn].astype(np.int64)
    out = ((xx * 7919 + yy * 104729 + cc * 31) % 1000).astype(np.float32) * np.float32(0.255)
    out[(xx // 13 + yy // 11) % 3 == 0] = 0
    return out[..., 0] if cn == 1 else out


def picture(w: int, h: int, cn: int) -> np.ndarray:
    """Premultiplied-looking float values: smooth areas, hard edges, zeros, and fractions."""
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    base = 120 + 100 * np.sin(xx / 5.0) * np.cos(yy / 7.0)
    out = np.stack([base * (0.5 + 0.25 * c) for c in range(cn)], -1).astype(np.float32)
    out[(xx // 6 + yy // 9) % 4 == 0] = 0
    out += rng.random(out.shape).astype(np.float32)
    return out[..., 0] if cn == 1 else out


def main():
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    sizes = [((40, 30), (20, 15)), ((41, 31), (20, 15)), ((60, 45), (20, 15)), ((64, 48), (16, 12)), ((43, 37), (14, 12)),
             ((100, 80), (37, 29)), ((57, 91), (23, 40)), ((150, 110), (48, 35)), ((33, 17), (32, 16)), ((9, 9), (4, 4)),
             ((200, 150), (37, 28)), ((23, 40), (23, 13)), ((44, 30), (22, 15))]
    for i, ((sw, sh), (dw, dh)) in enumerate(sizes):
        for cn in (1, 3):
            src = src_picture(sw, sh, cn)
            dst = cv2.resize(src, (dw, dh), interpolation=cv2.INTER_AREA)
            case("area", f"area{i}_{cn}", {}, {"src": src}, {"dst": dst})
    cubic = [((4, 4), (9, 11)), ((3, 7), (8, 15)), ((2, 2), (5, 5)), ((1, 5), (3, 12)), ((5, 1), (11, 2)),
             ((23, 40), (57, 40)), ((23, 40), (23, 97)), ((40, 30), (97, 71)), ((64, 48), (128, 96)),
             ((17, 13), (18, 14)), ((100, 80), (137, 110)), ((31, 9), (80, 23))]
    for i, ((sw, sh), (dw, dh)) in enumerate(cubic):
        for cn in (1, 3):
            src = src_picture(sw, sh, cn)
            dst = cv2.resize(src, (dw, dh), interpolation=cv2.INTER_CUBIC)
            case("cubic", f"cubic{i}_{cn}", {}, {"src": src}, {"dst": dst})
    for i, ((sw, sh), (dw, dh), cn) in enumerate([((300, 400), (700, 900), 1), ((300, 400), (700, 900), 3),
                                                  ((512, 512), (1024, 1100), 3), ((720, 405), (1103, 620), 3)]):
        src = formula(sw, sh, cn)
        dst = cv2.resize(src, (dw, dh), interpolation=cv2.INTER_CUBIC)
        case("cubic", f"cubic_big{i}_{cn}", {}, {"src": src}, {"dst": dst})

    # smooth.process: (name, frames, target height, despill, green gaps)
    clips = [
        ("shrink", [green_frame(120, 160, 20 + i, 140 - i % 2, 60 + i, (180, 60, 40), i) for i in range(3)], 40, "all", False),
        ("grow", [green_frame(64, 64, 18, 50 + i, 30 + i, (60, 80, 200), 10 + i) for i in range(4)], 80, "all", False),
        ("grow_edge_despill", [green_frame(48, 72, 10, 60, 22, (200, 170, 90), 20 + i) for i in range(2)], 70, "edge", True),
        ("same_scale", [green_frame(40, 50, 5, 45, 20, (150, 40, 150), 30)], 40, "all", False),
        ("tiny_grow", [green_frame(18, 22, 1, 21, 9, (220, 40, 40), 40)], 50, "all", False),
    ]
    rgba = green_frame(50, 60, 8, 52, 25, (90, 50, 30), 50)
    rgba = np.dstack([rgba, np.where((rgba[..., 1] > 200) & (rgba[..., 0] < 60), 0, 255).astype(np.uint8)])
    rgba[30:34, 10:40, 3] = 128
    clips.append(("rgba_input", [rgba, rgba[:, ::-1].copy()], 66, "all", False))
    # a solid 20 px figure scaled by exactly 0.5 (21 px wide: 10.5 rounds to even) and a 12 px speck. The key drops
    # small parts itself, so the frame brings its own alpha (not keyed): only the speck cleaning drops it
    exact = np.zeros((30, 21, 4), np.uint8)
    exact[5:25, 6:15] = (200, 60, 60, 255)
    exact[2:5, 17:21] = (30, 30, 200, 255)
    clips.append(("half_size_and_speck", [exact], 10, "all", False))
    for name, frames, target, despill, gaps in clips:
        art, k = smooth.process(frames, target, despill=despill, green_gaps=gaps)
        case("process", f"process_{name}", {"target_height": target, "despill": despill, "green_gaps": gaps, "scale": k},
             {f"frame{i}": f for i, f in enumerate(frames)}, {f"art{i}": a for i, a in enumerate(art)})
    try:
        smooth.process([np.full((20, 20, 3), (0, 255, 0), np.uint8)], 30)
        raise SystemExit("an all-green clip was accepted")
    except ValueError as e:
        cases.append({"kind": "process", "name": "process_no_sprite", "params": {"target_height": 30, "despill": "all",
                      "green_gaps": False, "error": str(e)},
                      "inputs": {"frame0": save("process_no_sprite.frame0", np.full((20, 20, 3), (0, 255, 0), np.uint8))},
                      "outputs": {}})
    (OUT / "cases.json").write_text(json.dumps({"opencv": cv2.__version__, "cases": cases}, indent=1),
                                    encoding="utf-8", newline="\n")
    print(f"{len(cases)} cases, {sum(p.stat().st_size for p in OUT.iterdir()) // 1024} KB in {OUT}")


if __name__ == "__main__":
    sys.exit(main())
