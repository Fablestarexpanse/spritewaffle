"""Write the golden files for the Rust frames crate (crates/sw-frames).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_frames_golden.py
Made-up pictures and clips only, drawn here with a fixed random seed. For each, Python's own numbers:
  cv/       area resizes, greys and Laplacian variances (cv2), at the scales the clip signals use
  clips/    a few short clips (a figure stepping on green, with a blurry, a doubled, an empty and an
            oversized frame among them) and what frames/analysis.py and frames/picker.py make of them
The Rust tests read the same files and must give the same numbers.
"""
import json
import shutil
from pathlib import Path

import cv2
import numpy as np
from PIL import Image, ImageDraw

from spritewaffle.core import stages
from spritewaffle.core.job import Job
from spritewaffle.frames import analysis, picker

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-frames" / "tests" / "golden"
rng = np.random.default_rng(7)


def save(arr, path):
    Image.fromarray(arr).save(path)


def cv_cases():
    d = OUT / "cv"
    d.mkdir(parents=True)
    cases = []
    # (name, w, h, channels, max_side): the clip signals shrink to 256 (silhouettes) and 128 (grey difference)
    for name, w, h, cn, side in [("odd_rgb", 800, 800, 3, 256), ("odd_rgb_small", 800, 800, 3, 128), ("wide_rgb", 300, 170, 3, 256),
                                 ("crop_rgb", 233, 411, 3, 128), ("half_rgb", 512, 512, 3, 256), ("half_rgba", 512, 256, 4, 256),
                                 ("third_rgb", 768, 768, 3, 256), ("quarter_rgb", 512, 384, 3, 128), ("rgba_odd", 401, 299, 4, 256),
                                 ("half_odd", 512, 301, 3, 256)]:   # 301 / 2 = 150.5: the size is rounded half to even
        img = shapes(w, h, cn)
        save(img, d / f"{name}.png")
        k = min(1.0, side / max(img.shape[:2]))
        small = cv2.resize(img, None, fx=k, fy=k, interpolation=cv2.INTER_AREA)
        save(small, d / f"{name}.small.png")
        g = cv2.cvtColor(img[..., :3], cv2.COLOR_RGB2GRAY)
        save(g, d / f"{name}.grey.png")
        var = float(cv2.Laplacian(g, cv2.CV_64F).var())
        cases.append({"name": name, "side": side, "k": k, "laplacian_var": var})
    return cases


def shapes(w, h, cn):
    """Random shapes in random colours over a gradient: edges at every fraction of a pixel, and a PNG that stays small."""
    im = Image.new("RGBA" if cn == 4 else "RGB", (w, h))
    px = np.zeros((h, w, cn), np.uint8)
    px[..., 0] = np.linspace(0, 255, w)[None, :]
    px[..., 1] = np.linspace(255, 0, h)[:, None]
    px[..., 2] = 90
    if cn == 4:
        px[..., 3] = 255
    im = Image.fromarray(px)
    dr = ImageDraw.Draw(im)
    for _ in range(60):
        x0, y0 = int(rng.integers(0, w)), int(rng.integers(0, h))
        x1, y1 = x0 + int(rng.integers(1, w // 3)), y0 + int(rng.integers(1, h // 3))
        colour = tuple(int(v) for v in rng.integers(0, 256, cn))
        (dr.ellipse if rng.random() < 0.5 else dr.rectangle)([x0, y0, x1, y1], fill=colour)
    return np.array(im)


def figure(w, h, t, scale=1.0, shift=0):
    """A made-up figure on green whose legs and arms swing with phase t."""
    img = Image.new("RGB", (w, h), (0, 255, 0))
    dr = ImageDraw.Draw(img)
    s = lambda v: int(v * scale)
    cx, top = w // 2 + shift, h // 5
    out = (20, 16, 24)
    sw = int(10 * np.sin(t))
    dr.ellipse([cx - s(12), top - s(22), cx + s(12), top], fill=(224, 172, 140), outline=out, width=2)
    dr.rectangle([cx - s(14), top, cx + s(14), top + s(40)], fill=(70, 90, 190), outline=out, width=2)
    dr.polygon([(cx - s(14), top + s(4)), (cx - s(22) - sw, top + s(36)), (cx - s(16) - sw, top + s(38))], fill=(224, 172, 140), outline=out)
    dr.polygon([(cx + s(14), top + s(4)), (cx + s(22) + sw, top + s(36)), (cx + s(16) + sw, top + s(38))], fill=(224, 172, 140), outline=out)
    dr.rectangle([cx - s(12) + sw, top + s(40), cx - s(2) + sw, top + s(78)], fill=(60, 60, 70), outline=out, width=2)
    dr.rectangle([cx + s(2) - sw, top + s(40), cx + s(12) - sw, top + s(78)], fill=(60, 60, 70), outline=out, width=2)
    return np.array(img)


def clips():
    out = []
    specs = {
        # a stepping figure, a whole cycle plus a little: the loop end should be found near frame 24
        "walk": dict(w=200, h=200, n=30, period=24, odd={}),
        # bigger than 256, so the silhouettes are made smaller first; frames that must be dropped
        "mixed": dict(w=320, h=300, n=28, period=20, odd={5: "blur", 9: "double", 14: "empty", 20: "huge"}),
        # very little motion: frozen
        "still": dict(w=180, h=180, n=12, period=1000, odd={}),
        # the same 6 poses over and over: the loop end ties at 24, 30 and 36, and the first is taken
        "cycle": dict(w=160, h=160, n=40, period=6, odd={}),
        # softer and softer frames: some just under the blur line (0.35 of the median sharpness), some just over
        "soft": dict(w=200, h=200, n=24, period=24, odd={i: f"blur:{0.5 + 0.03 * (i // 2)}" for i in range(1, 24, 2)}),
    }
    for name, sp in specs.items():
        d = OUT / "clips" / name
        d.mkdir(parents=True)
        frames = []
        for i in range(sp["n"]):
            t = 2 * np.pi * i / sp["period"]
            kind = sp["odd"].get(i)
            if kind == "double":
                f = frames[-1].copy()
            elif kind == "empty":
                f = np.full((sp["h"], sp["w"], 3), (0, 255, 0), np.uint8)
            elif kind == "huge":
                f = figure(sp["w"], sp["h"], t, scale=1.8)
            else:
                f = figure(sp["w"], sp["h"], t)
            if kind == "blur":
                f = cv2.GaussianBlur(f, (0, 0), 4)
            elif kind and kind.startswith("blur:"):
                f = cv2.GaussianBlur(f, (0, 0), float(kind[5:]))
            frames.append(f)
            save(f, d / f"{i:05d}.png")
        frames = [np.array(Image.open(p).convert("RGB")) for p in sorted(d.glob("*.png"))]
        clip = picker.analyse(frames)
        masks = analysis.silhouettes(frames)
        frozen, diff = analysis.is_frozen(frames)

        def picked(loop, manual=None):
            r = picker.select(clip, counts=(12, 24), loop=loop, manual=manual)
            return {"start": r["start"], "end": r["end"], "loop_seam": r.get("loop_seam"),
                    "keys": [[k, why] for k, why in r["keys"]],
                    "sets": [[n, sel.indices, sel.reasons] for n, sel in r["sets"].items()],
                    "dropped": {str(k): v for k, v in r["dropped"].items()}, "warnings": r["warnings"]}

        out.append({
            "name": name, "n": len(frames),
            "mask_size": [int(masks.shape[2]), int(masks.shape[1])],
            "areas": [int(a) for a in masks.sum((1, 2))],
            "energy": [float(v) for v in analysis.motion_energy(masks)],
            "frame_diff": [float(v) for v in analysis.frame_diff(frames)],
            "sharpness": [float(v) for v in analysis.sharpness(frames)],
            "frozen": [bool(frozen), float(diff)],
            "bad": {str(k): v for k, v in clip.bad.items()},
            "loop": picked(True), "once": picked(False), "manual": picked(False, "3, 1,7-9, 999"),
        })
    return out


# The select stage on a made-up job. Each case: the action folder to make (frames from clips/<clip>), what
# else is in it, the task's arguments; then Python's report, its stage entry, and the files it wrote.
STAGE_CASES = [
    {"action": "walk", "clip": "mixed", "args": {}},                                   # cyclic by name
    {"action": "attack", "clip": "mixed", "args": {}},                                 # plays once
    {"action": "attack", "clip": "walk", "args": {"indices": "2,4-6, 40"}},            # by hand, 40 is past the end
    {"action": "attack", "clip": "walk", "args": {"loop": True}},                      # the task says loop
    {"action": "hop", "clip": "walk", "args": {}, "action_report": {"spec": {"cyclic": True}}},   # its own report says loop
    {"action": "dash", "clip": "walk", "args": {}, "raw": b"clip bytes", "source": "same"},     # decoded from raw.mp4, unchanged
    {"action": "dash", "clip": "walk", "args": {}, "raw": b"clip bytes", "source": "changed"},  # raw.mp4 changed since
]


def stage_cases():
    import tempfile
    out = []
    for case in STAGE_CASES:
        with tempfile.TemporaryDirectory() as tmp:
            job = Job.create("hero", "v1", base=Path(tmp), description="a hero")
            d = job.root / "03_actions" / "E" / case["action"]
            shutil.copytree(OUT / "clips" / case["clip"], d / "extracted")
            if "action_report" in case:
                (d / "action_report.json").write_text(json.dumps(case["action_report"]))
            if "raw" in case:
                (d / "raw.mp4").write_bytes(case["raw"])
                from spritewaffle.export import receipt
                digest = receipt.digest(d / "raw.mp4")
                if case["source"] == "changed":
                    (d / "raw.mp4").write_bytes(case["raw"] + b"!")
                (d / "extracted" / "extraction_report.json").write_text(json.dumps({"clip_source": {"name": "raw.mp4", "sha256": digest}}))
            try:
                report = stages.select(job, "E", case["action"], indices=case["args"].get("indices"), loop=case["args"].get("loop"))
            except Exception as e:
                out.append({**{k: v for k, v in case.items() if k != "raw"}, "raw": case.get("raw", b"").decode(), "error": str(e)})
                continue
            entry = dict(Job.open(job.root).read_meta()["stages"][f"select:E/{case['action']}"])
            entry.pop("time")
            files = sorted(str(p.relative_to(d)).replace("\\", "/") for p in d.rglob("selected_*/*.png"))
            out.append({**{k: v for k, v in case.items() if k != "raw"}, "raw": case.get("raw", b"").decode(),
                        "report": json.loads((d / "selection_report.json").read_text()), "returned": report == json.loads((d / "selection_report.json").read_text()),
                        "stage": entry, "files": files})
    return out


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    golden = {"cv": cv_cases(), "clips": clips(), "stage": stage_cases(),
              "parse": [[s, picker.parse_indices(s)] for s in ["1,6,11,17", "24-28", " 3, 1 ,2-4,,", ""]]}
    (OUT / "frames.json").write_text(json.dumps(golden, indent=1), encoding="utf-8")
    print(OUT, sum(1 for _ in OUT.rglob("*.png")), "pictures")
