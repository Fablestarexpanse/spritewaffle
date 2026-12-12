"""Golden data for the Rust port of OpenCV's DIS optical flow (sw-frames `dis`).

Made-up pictures only. Each case calls the OpenCV function the Python flow stage uses (or one DIS uses inside)
and saves inputs and outputs as raw little-endian arrays next to a manifest:
    resize_area   cv2.resize(INTER_AREA) of one grey channel to an explicit size
    gradient      cv2.spatialGradient (3x3 Sobel, int16)
    linear        cv2.resize(INTER_LINEAR) of float pictures (1 or 2 channels), the flow's upsampling
    remap         cv2.remap(INTER_LINEAR, BORDER_REPLICATE) of a float picture
    refine        cv2.VariationalRefinement.calcUV with DIS's settings
    nearest       cv2.distanceTransformWithLabels(DIST_L2, 5, DIST_LABEL_PIXEL), flowtransfer's nearest pixel
    dis           cv2.DISOpticalFlow (PRESET_MEDIUM), one object for a run of frames as flowtransfer uses it
                  (not 40 x 12 or 64 x 15: OpenCV reads outside its pictures there and crashes)
    warp          spritewaffle.frames.flowtransfer.warp: a made-up sprite moved by a made-up green-screen clip

Run: .venv\\Scripts\\python rust\\parity\\make_dis_golden.py
"""
from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path

import cv2
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from spritewaffle.frames import flowtransfer  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-frames/tests/golden/dis"
rng = np.random.default_rng(7)
cases: list[dict] = []


def save(name: str, arr: np.ndarray) -> list:
    arr = np.ascontiguousarray(arr)
    dtype = {np.uint8: "u8", np.int16: "i16", np.int32: "i32", np.float32: "f32"}[arr.dtype.type]
    (OUT / f"{name}.bin").write_bytes(arr.astype(arr.dtype.newbyteorder("<")).tobytes())
    return [f"{name}.bin", dtype, list(arr.shape)]


def case(kind: str, name: str, params: dict, inputs: dict, outputs: dict):
    cases.append({"kind": kind, "name": name, "params": params,
                  "inputs": {k: save(f"{name}.{k}", v) for k, v in inputs.items()},
                  "outputs": {k: save(f"{name}.out.{k}", v) for k, v in outputs.items()}})


def driver(w: int, h: int, t: float, alpha: bool = False) -> np.ndarray:
    """A green-screen frame: a grey figure (body, head, a swinging arm) that bobs and leans with t."""
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    cx, base = w * 0.5 + 2 * np.sin(t), h * 0.92
    body = (np.abs(xx - cx) < w * 0.12) & (yy > h * 0.35 + np.sin(t)) & (yy < base)
    head = (xx - cx) ** 2 + (yy - h * 0.25 - np.sin(t)) ** 2 < (w * 0.1) ** 2
    ang = 0.6 * np.sin(t)
    ax, ay = cx + w * 0.12, h * 0.4
    along = (xx - ax) * np.sin(ang) + (yy - ay) * np.cos(ang)
    across = (xx - ax) * np.cos(ang) - (yy - ay) * np.sin(ang)
    arm = (along > 0) & (along < h * 0.35) & (np.abs(across) < w * 0.04)
    fig = body | head | arm
    shade = np.clip(90 + 80 * yy / h + 30 * ((xx // 3 + yy // 3) % 2) - 25 * arm, 0, 255).astype(np.uint8)
    rgb = np.zeros((h, w, 3), np.uint8)
    rgb[...] = (0, 255, 0)
    rgb[fig] = np.stack([shade, shade, shade], -1)[fig]
    if alpha:
        return np.dstack([rgb, np.where(fig, 255, 0).astype(np.uint8)])
    return rgb


def sprite(w: int, h: int) -> np.ndarray:
    """RGBA art: a figure from a few colours, with a club held out past the body and a hole."""
    pal = np.array([(40, 30, 60), (200, 160, 120), (120, 40, 40), (90, 140, 60), (230, 220, 90)], np.uint8)
    yy, xx = np.mgrid[0:h, 0:w]
    out = np.zeros((h, w, 4), np.uint8)
    on = ((np.abs(xx - w / 2) < w * 0.22) & (yy > h * 0.3)) | ((xx - w / 2) ** 2 + (yy - h * 0.2) ** 2 < (w * 0.17) ** 2)
    club = (xx > w * 0.7) & (xx < w * 0.85) & (yy > h * 0.15) & (yy < h * 0.55)
    on |= club
    on[int(h * 0.6), int(w * 0.5)] = False
    idx = rng.integers(0, len(pal), (h, w))
    idx[club] = 4
    out[on, :3] = pal[idx[on]]
    out[on, 3] = 255
    return out


def scene(w: int, h: int, t: float, noise: int = 0) -> np.ndarray:
    """A grey picture: a lit blob and a bar that move with t, on a soft gradient."""
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    g = 40 + 60 * xx / w + 30 * yy / h
    cx, cy = w * (0.35 + 0.08 * t), h * (0.5 + 0.05 * np.sin(t))
    g += 120 * np.exp(-(((xx - cx) / (w * 0.12)) ** 2 + ((yy - cy) / (h * 0.15)) ** 2))
    bar = (np.abs(xx - w * (0.7 - 0.05 * t)) < w * 0.04) & (yy > h * 0.2) & (yy < h * 0.8)
    g[bar] = 230 - 10 * t
    g += 25 * ((xx // 4 + yy // 4) % 2)          # texture so patches have something to lock onto
    if noise:
        g += rng.normal(0, noise, g.shape)
    return np.clip(np.rint(g), 0, 255).astype(np.uint8)


def main():
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)

    # resize_area: whole-number and fractional scales, the sizes DIS asks for (w / 2**k)
    for i, (sw, sh, dw, dh) in enumerate([(40, 30, 20, 15), (37, 29, 18, 14), (64, 48, 32, 24), (33, 31, 16, 15),
                                          (101, 77, 25, 19), (18, 14, 9, 7), (19, 15, 9, 7), (96, 54, 48, 27)]):
        src = rng.integers(0, 256, (sh, sw), np.uint8)
        case("resize_area", f"area{i}", {"w": dw, "h": dh}, {"src": src},
             {"dst": cv2.resize(src, (dw, dh), interpolation=cv2.INTER_AREA)})

    for i, (w, h) in enumerate([(23, 17), (8, 8), (40, 31)]):
        src = rng.integers(0, 256, (h, w), np.uint8)
        dx, dy = cv2.spatialGradient(src)
        case("gradient", f"grad{i}", {}, {"src": src}, {"dx": dx, "dy": dy})

    for i, (sw, sh, dw, dh, cn) in enumerate([(11, 7, 23, 15, 1), (12, 9, 25, 19, 2), (20, 15, 40, 30, 1),
                                              (24, 13, 48, 27, 2), (9, 6, 9, 6, 1), (5, 4, 13, 11, 2)]):
        src = rng.normal(0, 3, (sh, sw, cn) if cn > 1 else (sh, sw)).astype(np.float32)
        case("linear", f"linear{i}", {"w": dw, "h": dh}, {"src": src},
             {"dst": cv2.resize(src, (dw, dh), interpolation=cv2.INTER_LINEAR)})

    for i, (w, h) in enumerate([(19, 13), (32, 24)]):
        src = rng.normal(100, 50, (h, w)).astype(np.float32)
        mx = (np.mgrid[0:h, 0:w][1] + rng.normal(0, 3, (h, w))).astype(np.float32)
        my = (np.mgrid[0:h, 0:w][0] + rng.normal(0, 3, (h, w))).astype(np.float32)
        case("remap", f"remap{i}", {}, {"src": src, "mx": mx, "my": my},
             {"dst": cv2.remap(src, mx, my, cv2.INTER_LINEAR, borderMode=cv2.BORDER_REPLICATE)})

    for i, (w, h, eps) in enumerate([(40, 32, 0.01), (33, 27, 0.01), (24, 20, 0.001)]):
        i0, i1 = scene(w, h, 0), scene(w, h, 1, noise=4)
        u = rng.normal(0, 1, (h, w)).astype(np.float32)
        v = rng.normal(0, 1, (h, w)).astype(np.float32)
        vr = cv2.VariationalRefinement_create()
        vr.setAlpha(20.0), vr.setDelta(5.0), vr.setGamma(10.0), vr.setEpsilon(eps)
        vr.setSorIterations(5), vr.setFixedPointIterations(5)
        ou, ov = u.copy(), v.copy()
        ou, ov = vr.calcUV(i0, i1, ou, ov)
        case("refine", f"refine{i}", {"epsilon": eps}, {"i0": i0, "i1": i1, "u": u, "v": v}, {"u": ou, "v": ov})

    for i, (w, h, density) in enumerate([(23, 17, 0.1), (40, 30, 0.02), (31, 29, 0.5), (12, 9, 0.004), (60, 41, 0.3)]):
        on = rng.random((h, w)) < density
        if i == 4:                                   # a blob with holes, like a sprite's silhouette
            yy, xx = np.mgrid[0:h, 0:w]
            on = (((xx - 30) / 14.0) ** 2 + ((yy - 20) / 9.0) ** 2 < 1) & (rng.random((h, w)) > 0.1)
        if not on.any():
            on[h // 2, w // 3] = True
        _, labels = cv2.distanceTransformWithLabels((~on).astype(np.uint8), cv2.DIST_L2, 5,
                                                    labelType=cv2.DIST_LABEL_PIXEL)
        case("nearest", f"nearest{i}", {}, {"on": on.astype(np.uint8)}, {"labels": labels.astype(np.int32)})

    # dis: a run of frames against frame 0, one object (its scales are chosen on the first call and kept)
    for i, (w, h, n, refine, noise) in enumerate([(96, 72, 3, 0, 0), (96, 72, 3, 5, 0), (61, 47, 2, 5, 3),
                                                  (160, 90, 2, 5, 2), (32, 12, 2, 5, 0), (17, 13, 2, 5, 0),
                                                  (100, 16, 2, 5, 0), (13, 40, 2, 5, 0)]):
        dis = cv2.DISOpticalFlow_create(cv2.DISOPTICAL_FLOW_PRESET_MEDIUM)
        dis.setVariationalRefinementIterations(refine)
        frames = np.stack([scene(w, h, t * 1.5, noise) for t in range(n)])
        flows = np.stack([dis.calc(f, frames[0], None) for f in frames[1:]])
        case("dis", f"dis{i}", {"refine": refine}, {"frames": frames}, {"flows": flows})

    # warp: the stage's own call, `warp(target, clip, masks=masks_of(clip))`
    for i, (w, h, n, tw, th, canvas, alpha) in enumerate([(64, 48, 4, 20, 24, None, False),
                                                           (64, 48, 3, 20, 24, (32, 30), False),
                                                           (50, 60, 3, 24, 40, None, True),
                                                           (80, 64, 5, 14, 16, (20, 20), False),
                                                           # one pixel here moves if y is worked in float64, not float32
                                                           (57, 62, 3, 15, 32, None, False)]):
        clip = [driver(w, h, t * 0.7, alpha) for t in range(n)]
        target = sprite(tw, th)
        frames = flowtransfer.warp(target, clip, masks=flowtransfer.masks_of(clip), canvas=canvas)
        case("warp", f"warp{i}", {"canvas": canvas}, {"clip": np.stack(clip), "target": target},
             {"frames": np.stack(frames)})

    (OUT / "cases.json").write_text(json.dumps({"opencv": cv2.__version__, "cases": cases}, indent=1),
                                    encoding="utf-8", newline="\n")
    size = sum(p.stat().st_size for p in OUT.iterdir())
    print(f"{len(cases)} cases, {size // 1024} KB in {OUT}")


if __name__ == "__main__":
    sys.exit(main())
