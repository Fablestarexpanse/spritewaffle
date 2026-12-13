"""Write the golden file for the Rust stack build (crates/sw-gen `stack`; tests/stack_parity.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_stack_golden.py
Made-up prop jobs: 3D models (GLB files written here: boxes, an arch, a hollow box, a strand; float, normalised
and missing vertex colours, 16- and 32-bit and missing indices, an interleaved buffer, a line primitive) and drawn
orthographic views. Recorded from Python's queue stage (`stack.stage.set_front` when the task has `front`, then
`stack.stage.build` with its height, layer_px and method): per case the result or the refusal (and whether the queue
would try again), the job's inputs and stages, and every file in `06_export/stack` described by what it decodes to.
The turntable GIF is described by the frames it is meant to show (Python's `carve.turntable` of the written slices,
4x, 90 ms each, looped): measured 2026-12-12, Pillow 11.0's GIF of RGBA frames changes some pixels' colours in some
frames (arch, frame 1: 64 px, blue 152 -> 0), so its file is not the reference; where it departs is printed.
"""
from __future__ import annotations

import json
import os
import shutil
import struct
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
HOME = tempfile.mkdtemp(prefix="sw-stack-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME            # never Ronan's profiles/
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import GameProfile  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402
from spritewaffle.stack import carve  # noqa: E402
from spritewaffle.stack import stage as stack_stage  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_action_golden import job_meta  # noqa: E402
from make_export_golden import preview, rgba_digest  # noqa: E402
from make_transfer_golden import normal  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/stack"
GREEN = (0, 255, 0)


# ---- GLB files ----

def box(x0, x1, y0, y1, z0, z1):
    """8 corners, 12 triangles."""
    p = np.array([[x, y, z] for x in (x0, x1) for y in (y0, y1) for z in (z0, z1)], np.float32)
    f = [(0, 1, 3), (0, 3, 2), (4, 6, 7), (4, 7, 5), (0, 4, 5), (0, 5, 1), (2, 3, 7), (2, 7, 6), (0, 2, 6), (0, 6, 4),
         (1, 5, 7), (1, 7, 3)]
    return p, np.array(f, np.int64)


def merge(parts):
    ps, fs, base = [], [], 0
    for p, f in parts:
        ps.append(p)
        fs.append(f + base)
        base += len(p)
    return np.concatenate(ps), np.concatenate(fs)


def shade(p, seed):
    """Linear vertex colours that vary over the model."""
    r = np.random.default_rng(seed)
    c = (p - p.min(0)) / np.maximum(np.ptp(p, 0), 1e-9)
    return np.clip(0.15 + 0.6 * c[:, [1, 2, 0]] + r.random(p.shape) * 0.2, 0, 1).astype(np.float32)


class Glb:
    def __init__(self):
        self.js = {"asset": {"version": "2.0"}, "buffers": [{}], "bufferViews": [], "accessors": [], "meshes": []}
        self.bin = bytearray()

    def view(self, raw: bytes, stride: int | None = None) -> int:
        while len(self.bin) % 4:
            self.bin.append(0)
        bv = {"buffer": 0, "byteOffset": len(self.bin), "byteLength": len(raw)}
        if stride:
            bv["byteStride"] = stride
        self.bin += raw
        self.js["bufferViews"].append(bv)
        return len(self.js["bufferViews"]) - 1

    def accessor(self, view: int, ctype: int, count: int, kind: str, offset: int = 0, normalized: bool = False) -> int:
        a = {"bufferView": view, "componentType": ctype, "count": count, "type": kind}
        if offset:
            a["byteOffset"] = offset
        if normalized:
            a["normalized"] = True
        self.js["accessors"].append(a)
        return len(self.js["accessors"]) - 1

    def array(self, arr: np.ndarray, ctype: int, kind: str, normalized: bool = False) -> int:
        return self.accessor(self.view(arr.tobytes()), ctype, len(arr), kind, normalized=normalized)

    def mesh(self, prims):
        self.js["meshes"].append({"primitives": prims})

    def save(self, path: Path, magic=b"glTF", version=2):
        js = json.dumps(self.js).encode()
        js += b" " * (-len(js) % 4)
        b = bytes(self.bin) + b"\0" * (-len(self.bin) % 4)
        self.js["buffers"][0]["byteLength"] = len(b)
        js = json.dumps(self.js).encode()
        js += b" " * (-len(js) % 4)
        body = struct.pack("<I4s", len(js), b"JSON") + js + struct.pack("<I4s", len(b), b"BIN\0") + b
        path.write_bytes(struct.pack("<4sII", magic, version, 12 + len(body)) + body)


def prim(g: Glb, p, f, colour=None, index_type=5123, normalized=False):
    out = {"attributes": {"POSITION": g.array(p.astype(np.float32), 5126, "VEC3")}}
    if colour is not None:
        if normalized:
            c4 = np.concatenate([colour, np.ones((len(colour), 1), np.float32)], 1)
            out["attributes"]["COLOR_0"] = g.array(np.round(c4 * 255).astype(np.uint8), 5121, "VEC4", normalized=True)
        else:
            out["attributes"]["COLOR_0"] = g.array(colour.astype(np.float32), 5126, "VEC3")
    if index_type is not None:
        dt = {5123: np.uint16, 5125: np.uint32}[index_type]
        out["indices"] = g.array(f.reshape(-1).astype(dt), index_type, "SCALAR")
    return out


def glb_box(path, **kw):
    g = Glb()
    p, f = box(-0.5, 0.5, 0, 1.2, -0.4, 0.4)
    g.mesh([prim(g, p, f, shade(p, 1), **kw)])
    g.save(path)


def glb_arch(path):
    g = Glb()
    p, f = merge([box(-1, -0.6, 0, 1.4, -0.3, 0.3), box(0.6, 1, 0, 1.4, -0.3, 0.3), box(-1, 1, 1.4, 1.8, -0.3, 0.3)])
    g.mesh([prim(g, p, f, shade(p, 2), index_type=5125, normalized=True)])
    g.save(path)


def glb_mixed(path):
    """A grey (no colour) base, an un-indexed top in an interleaved buffer, and a line primitive that is skipped."""
    g = Glb()
    p, f = box(-0.6, 0.6, 0, 0.3, -0.6, 0.6)
    base = prim(g, p, f, None)
    q, fq = box(-0.3, 0.3, 0.3, 1.0, -0.3, 0.3)
    tri = q[fq.reshape(-1)]
    col = shade(tri, 3)
    inter = np.concatenate([tri, col], 1).astype(np.float32)          # position + colour, 24-byte stride
    v = g.view(inter.tobytes(), stride=24)
    top = {"attributes": {"POSITION": g.accessor(v, 5126, len(tri), "VEC3"),
                          "COLOR_0": g.accessor(v, 5126, len(tri), "VEC3", offset=12)}}
    line = {"attributes": {"POSITION": g.array(np.array([[0, 0, 0], [3, 3, 3]], np.float32), 5126, "VEC3")}, "mode": 1}
    g.mesh([base, line])
    g.mesh([top])
    g.save(path)


def glb_255(path):
    """Colours stored 0..255 as floats: read as 0..1."""
    g = Glb()
    p, f = merge([box(-0.4, 0.4, 0, 0.8, -0.4, 0.4), box(-0.15, 0.15, 0.8, 1.3, -0.15, 0.15)])
    g.mesh([prim(g, p, f, shade(p, 4) * 255)])
    g.save(path)


def glb_hollow(path):
    """A closed box with a box-shaped hole inside: the hole is filled."""
    g = Glb()
    p, f = merge([box(-0.6, 0.6, 0, 1.2, -0.6, 0.6), box(-0.3, 0.3, 0.3, 0.9, -0.3, 0.3)])
    g.mesh([prim(g, p, f, shade(p, 5))])
    g.save(path)


def glb_strand(path):
    """A post with a thin sliver sticking out sideways (one-voxel strands to trim) and a thin pole standing beside it
    (one voxel wide but held from above and below: kept)."""
    g = Glb()
    p, f = box(-0.2, 0.2, 0, 1.5, -0.2, 0.2)
    s = np.array([[0.2, 0.75, 0.0], [1.1, 0.76, 0.0], [0.2, 0.77, 0.001]], np.float32)
    pole = np.array([[-0.8, 0.2, 0.0], [-0.8, 1.2, 0.0], [-0.801, 1.2, 0.001]], np.float32)
    p, f = merge([(p, f), (s, np.array([[0, 1, 2]])), (pole, np.array([[0, 1, 2]]))])
    g.mesh([prim(g, p, f, shade(p, 6))])
    g.save(path)


def glb_lines(path):
    g = Glb()
    g.mesh([{"attributes": {"POSITION": g.array(np.array([[0, 0, 0], [1, 1, 1]], np.float32), 5126, "VEC3")}, "mode": 1}])
    g.save(path)


# ---- drawn orthographic views ----

def view(size, rects, bg=GREEN):
    im = Image.new("RGB", size, bg)
    d = ImageDraw.Draw(im)
    for r, c in rects:
        d.rectangle(r, fill=c)
    return im


CRATE = {
    # the moss patch is greener than it is red or blue: despill "all" greys it, "edge" keeps it
    "front": view((96, 96), [((22, 14, 73, 85), (150, 100, 50)), ((22, 14, 73, 19), (90, 60, 30)), ((40, 40, 55, 60), (60, 35, 15)),
                             ((26, 66, 37, 79), (70, 140, 60))]),
    "back": view((96, 96), [((22, 14, 73, 85), (120, 80, 40)), ((30, 30, 45, 45), (200, 180, 60))]),
    "right": view((96, 96), [((32, 14, 63, 85), (140, 90, 45)), ((32, 70, 63, 85), (70, 40, 20))]),
    "top": view((96, 96), [((22, 30, 73, 61), (170, 120, 70)), ((40, 40, 55, 50), (230, 210, 90))]),
}


def ortho_views(root: Path, views: dict):
    (root / "02_ortho").mkdir(parents=True, exist_ok=True)
    for v, im in views.items():
        im.save(root / "02_ortho" / f"{v}.png")


# the side shorter than the front, so its depth is scaled (3.6 -> 4); 68 rows / 9 = 7.6 -> 8 px a pixel
CHEST = {
    "front": view((96, 96), [((18, 20, 77, 87), (120, 70, 40)), ((18, 20, 77, 31), (200, 170, 60))]),
    "back": view((96, 96), [((18, 20, 77, 87), (100, 60, 35))]),
    "right": view((96, 96), [((30, 47, 50, 87), (110, 65, 38))]),
    "top": view((96, 96), [((18, 33, 77, 62), (180, 150, 70))]),
}

PALETTE = ["#1a1c2c", "#5d275d", "#b13e53", "#ef7d57", "#ffcd75", "#a7f070", "#38b764", "#257179"]

CASES = [
    # from the 3D model
    {"name": "box", "args": {"height": 12}, "glb": glb_box},
    {"name": "defaults", "args": {}, "glb": glb_box},
    {"name": "box_32bit", "args": {"height": 10, "layer_px": 2}, "glb": lambda p: glb_box(p, index_type=5125)},
    {"name": "arch_walk", "args": {"height": 14, "front": {"x": 0.5, "z": 0.5}}, "glb": glb_arch},
    {"name": "arch_corner", "args": {"height": 14, "front": {"x": "0.25", "z": 1}}, "glb": glb_arch},
    {"name": "mixed", "args": {"height": 12}, "glb": glb_mixed},
    {"name": "colours_255", "args": {"height": 12}, "glb": glb_255},
    {"name": "hollow", "args": {"height": 12}, "glb": glb_hollow},
    # more than 50 000 samples: the count follows the surface
    {"name": "tall", "args": {"height": 40}, "glb": glb_hollow},
    {"name": "strand", "args": {"height": 16}, "glb": glb_strand},
    {"name": "fixed_palette", "args": {"height": 12}, "glb": glb_box, "profile": {"palette": PALETTE}},
    {"name": "job_palette", "args": {"height": 12}, "glb": glb_box, "job_palette": PALETTE[:5]},
    {"name": "small_palette", "args": {"height": 12}, "glb": glb_arch, "profile": {"palette": 4}},
    # an older walk-through is switched off: its files go
    {"name": "front_off", "args": {"height": 12, "front": None}, "glb": glb_arch, "inputs": {"stack_front": {"x": 0.5, "z": 0.5}},
     "old": True},
    {"name": "front_kept", "args": {"height": 12}, "glb": glb_arch, "inputs": {"stack_front": {"x": 0.4, "z": 0.6}}},
    # carved from the four views
    {"name": "carve", "args": {"height": 12, "method": "carve"}, "views": CRATE},
    {"name": "carve_walk", "args": {"height": 12, "method": "carve", "front": {"x": 0.5, "z": 0.5}, "layer_px": 2}, "views": CRATE},
    {"name": "carve_fixed", "args": {"height": 10, "method": "carve"}, "views": CRATE, "profile": {"palette": PALETTE, "despill": "edge"}},
    {"name": "carve_odd", "args": {"height": 9, "method": "carve"}, "views": CHEST},
    {"name": "carve_no_back", "args": {"height": 12, "method": "carve"}, "views": {k: v for k, v in CRATE.items() if k != "back"}},
    {"name": "carve_empty_front", "args": {"height": 12, "method": "carve"}, "views": {**CRATE, "front": view((96, 96), [])}},
    {"name": "carve_empty_top", "args": {"height": 12, "method": "carve"}, "views": {**CRATE, "top": view((96, 96), [])}},
    # refusals
    {"name": "no_model", "args": {"height": 12}},
    {"name": "not_glb", "args": {"height": 12}, "glb": lambda p: p.write_bytes(b"PK\x03\x04 not a model at all")},
    {"name": "only_lines", "args": {"height": 12}, "glb": glb_lines},
    {"name": "bad_method", "args": {"height": 12, "method": "voxel"}, "glb": glb_box},
    {"name": "painted", "args": {"height": 12}, "glb": glb_box, "inputs": {"style": "painted"}},
    {"name": "unknown_style", "args": {"height": 12}, "glb": glb_box, "inputs": {"style": "oil"}},
    {"name": "front_outside", "args": {"height": 12, "front": {"x": 1.5, "z": 0.5}}, "glb": glb_box},
    {"name": "front_text", "args": {"height": 12, "front": {"x": "left", "z": 0.5}}, "glb": glb_box},
    {"name": "palette_no_colours", "args": {"height": 12}, "glb": glb_box, "job_palette": None, "palette_file": {"source": "x"}},
]


def build(case: dict, folder: Path) -> None:
    root = folder / "made_up" / "j1"
    root.mkdir(parents=True)
    meta = job_meta({"asset_type": "prop", "description": "a made-up prop", **case.get("inputs", {})}, {})
    (root / "job.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
    if case.get("glb"):
        (root / "02_ortho").mkdir()
        case["glb"](root / "02_ortho" / "model.glb")
    if case.get("views"):
        ortho_views(root, case["views"])
    pal = case.get("palette_file") or ({"colours": case["job_palette"], "source": "made up"} if case.get("job_palette") else None)
    if pal:
        (root / "04_pixel").mkdir()
        (root / "04_pixel" / "palette.json").write_text(json.dumps(pal, indent=2), encoding="utf-8")
    if case.get("old"):
        st = root / "06_export" / "stack"
        st.mkdir(parents=True)
        for n in ("made_up_rotations_back.png", "made_up_rotations_front.png", "made_up_slices.png"):
            Image.new("RGBA", (4, 4), (200, 0, 0, 255)).save(st / n)


PILLOW_OFF = []


def turntable(d: Path, gif: Path) -> dict:
    """The frames the turntable is meant to show, as `preview` describes a GIF."""
    name = gif.name[:-len("_turntable.gif")]
    meta = json.loads((d / f"{name}_slices.json").read_text())
    strip = np.array(Image.open(d / f"{name}_slices.png").convert("RGBA"))
    W, D = meta["slice_size"]
    sl = np.stack([strip[:D, z * W:(z + 1) * W] for z in range(meta["slices"])])
    shown = []
    for f in carve.turntable(sl, 16, meta["layer_px"]):
        big = np.array(Image.fromarray(f, "RGBA").resize((f.shape[1] * 4, f.shape[0] * 4), Image.NEAREST))
        dg = rgba_digest(big)
        if shown and shown[-1][0] == dg:
            shown[-1][1] += 90
        else:
            shown.append([dg, 90])
    want = {"loop": 0, "frames": shown}
    pillow = preview(gif)
    if pillow != want:
        PILLOW_OFF.append(f"{gif.parent.parent.parent.parent.parent.name}: Pillow's GIF differs in "
                          f"{sum(a != b for a, b in zip(pillow['frames'], shown))} of {len(shown)} frames")
    return want


def files(d: Path) -> dict:
    out = {}
    for p in sorted(d.rglob("*")):
        if not p.is_file():
            continue
        rel = p.relative_to(d).as_posix()
        if p.suffix == ".json":
            out[rel] = p.read_text(encoding="utf-8")
        elif p.suffix == ".gif":
            out[rel] = turntable(d, p)
        else:
            with Image.open(p) as im:
                out[rel] = "pixels " + rgba_digest(np.array(im.convert("RGBA")))
    return out


def run(case: dict, tmp: Path) -> dict:
    folder = tmp / case["name"]
    shutil.copytree(OUT / "cases" / case["name"], folder)
    root = folder / "made_up" / "j1"
    a = case["args"]
    prof = GameProfile(name="made-up", **case.get("profile", {}))
    job = Job.open(root)
    try:
        if "front" in a:                                  # as the queue's stack task does
            f = a["front"] or {}
            stack_stage.set_front(job, f.get("x"), f.get("z"))
        out = stack_stage.build(job, prof, stack_height=a.get("height", 24), layer_px=a.get("layer_px", 1),
                                method=a.get("method", "3d"))
    except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
        out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
    meta = json.loads((root / "job.json").read_text(encoding="utf-8"))
    for s in meta["stages"].values():
        s["time"] = "TIME"
    d = root / "06_export" / "stack"
    result = {"out": out, "inputs": meta["inputs"], "stages": meta["stages"], "files": files(d) if d.exists() else None}
    return normal(result, root, folder)


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    golden = []
    for case in CASES:
        build(case, OUT / "cases" / case["name"])
        with tempfile.TemporaryDirectory() as tmp:
            result = run(case, Path(tmp))
        golden.append({"name": case["name"], "args": case["args"], "profile": case.get("profile", {}), "result": result})
        o = result["out"]
        print(case["name"], "->", o.get("error") if "error" in o else
              f"{o['slices']} slices {o['slice_size']}, {o['voxels']} voxels, {len(result['files'])} files"
              + (f", {o['strands_trimmed']} trimmed" if "strands_trimmed" in o else ""))
    print("\n".join(PILLOW_OFF))
    (OUT / "stack.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
