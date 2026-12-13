"""Golden for the Rust timeline editor and frame repair: scripted edits on made-up jobs through Python's
`core/timeline.py` and `core/frame_repair.py`.

Writes rust/crates/sw-gen/tests/golden/timeline/:
  jobs/<case>/hero/<id>/   the job before the steps (made by Python's real pixel stage on a made-up clip)
  pngs/<name>.png          pictures the steps insert or put in (every PNG kind PIL reads, and broken ones)
  timeline.json            the cases: their steps and, per step, what Python gave and left

Saved pictures are named by the sha256 of their PNG bytes, and the Rust app's PNG bytes are not PIL's, so
both sides translate before comparing: a picture digest becomes "png:" + a hash of its size and RGBA
pixels, a frame's artwork fingerprint "art:<source>:<picture>", a random tag ID "tag:<n>" in the order
tags appear, the job folder "<JOB>". A draft's receipt is compared as its sort_keys JSON text with the
candidate digest left out; the candidate itself by its pixels.

Run from the repo root: .venv/Scripts/python rust/parity/make_timeline_golden.py
"""
from __future__ import annotations

import dataclasses
import functools
import hashlib
import subprocess
import json
import os
import shutil
import struct
import sys
import tempfile
import zlib
from base64 import b64decode
from pathlib import Path

HOME = tempfile.mkdtemp(prefix="sw-timeline-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME           # never Ronan's profiles/

import numpy as np  # noqa: E402
from PIL import Image, ImageDraw  # noqa: E402

PARITY = Path(__file__).resolve().parent
sys.path.insert(0, str(PARITY.parents[1]))
sys.path.insert(0, str(PARITY))
from make_pixelize_golden import figure, job_json, write_clip  # noqa: E402
from spritewaffle.core import frame_repair, generate, stages, timeline  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import resolve  # noqa: E402

OUT = PARITY.parent / "crates/sw-gen/tests/golden/timeline"
BASE_FPS = 12
STALE_FP = "0" * 64


# ---- the jobs ----

def masters(j: Path, sets: dict) -> None:
    """The retained masters the select stage keeps: selected_<n>f/<out>_src<source>.png."""
    d = j / "03_actions/E/walk"
    for n, picks in sets.items():
        (d / f"selected_{n}f").mkdir(parents=True)
        for o, s in enumerate(picks):
            shutil.copy(d / "extracted" / f"{s:05d}.png", d / f"selected_{n}f" / f"{o:03d}_src{s:05d}.png")


def build(root: Path) -> None:
    prof = resolve(None)
    j = root / "pix" / "hero" / "pix"
    sets = {"8": list(range(8)), "4": [0, 2, 4, 6]}
    write_clip(j / "03_actions/E/walk", 8, sets, True, None, sword=6)
    masters(j, sets)
    # green spill inside the tunic of one master only: "edge" keeps it, "all" takes the green out
    spill = j / "03_actions/E/walk/selected_8f/007_src00007.png"
    im = Image.open(spill).convert("RGB"); ImageDraw.Draw(im).rectangle([44, 44, 56, 54], fill=(90, 170, 80)); im.save(spill)
    (j / "job.json").write_text(json.dumps(job_json("hero", "pix", {}), indent=2))
    stages.pixel(Job.open(j), prof, "E", "walk")
    stages.qa(Job.open(j), prof, "E", "walk")

    j = root / "paint" / "hero" / "paint"
    sets = {"6": list(range(6))}
    write_clip(j / "03_actions/E/walk", 6, sets, True, None, cape=(40, 140, 60))
    masters(j, sets)
    (j / "02_facings").mkdir(parents=True)
    figure(2).save(j / "02_facings/E.png")
    (j / "job.json").write_text(json.dumps(job_json("hero", "paint", {"style": "painted"}), indent=2))
    stages.pixel(Job.open(j), prof, "E", "walk")


# ---- the pictures ----

def chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)


def raw_png(w: int, h: int, depth: int, colour: int, rows: list[bytes], extra: list[tuple[bytes, bytes]] = ()) -> bytes:
    body = b"".join(b"\0" + r for r in rows)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, depth, colour, 0, 0, 0))
            + b"".join(chunk(k, v) for k, v in extra) + chunk(b"IDAT", zlib.compress(body)) + chunk(b"IEND", b""))


def pictures(cell: tuple[int, int]) -> dict[str, bytes]:
    w, h = cell
    out = {}

    def save(img: Image.Image, **kw) -> bytes:
        import io
        buf = io.BytesIO()
        img.save(buf, format="PNG", **kw)
        return buf.getvalue()

    rgba = Image.new("RGBA", cell, (0, 0, 0, 0))
    d = ImageDraw.Draw(rgba)
    d.rectangle([4, 6, w - 8, h - 4], fill=(200, 60, 40, 255))
    d.ellipse([8, 2, 20, 14], fill=(30, 200, 90, 128))
    out["rgba"] = save(rgba)
    pal = Image.new("P", cell, 0)
    pal.putpalette([0, 0, 0, 250, 200, 30, 20, 40, 220] + [0] * 759)
    ImageDraw.Draw(pal).rectangle([3, 3, w // 2, h - 3], fill=1)
    ImageDraw.Draw(pal).line([(0, h - 1), (w - 1, 0)], fill=2, width=2)
    out["pal_trns"] = save(pal, transparency=0)
    gray = Image.new("L", cell, 0)
    ImageDraw.Draw(gray).rectangle([2, 2, w - 3, h // 2], fill=180)
    out["gray_trns"] = save(gray, transparency=0)
    la = Image.new("LA", cell, (0, 0))
    ImageDraw.Draw(la).ellipse([1, 1, w - 2, h - 2], fill=(90, 200))
    out["la"] = save(la)
    rgb = Image.new("RGB", cell, (0, 255, 0))
    ImageDraw.Draw(rgb).rectangle([5, 5, w - 6, h - 6], fill=(120, 30, 160))
    out["rgb_trns"] = save(rgb, transparency=(0, 255, 0))
    # 16-bit RGBA: PIL keeps each sample's high byte
    rows = [b"".join(struct.pack(">HHHH", (x * 997 + y * 31) % 65536, (y * 2053) % 65536, 40000, 65535 if (x + y) % 3 else 0)
                     for x in range(w)) for y in range(h)]
    out["rgba16"] = raw_png(w, h, 16, 6, rows)
    # 2-bit grey, scaled to 0..255 on reading
    rows = []
    for y in range(h):
        bits = [(x + y) % 4 for x in range(w)] + [0] * (-w % 4)
        rows.append(bytes((bits[i] << 6) | (bits[i + 1] << 4) | (bits[i + 2] << 2) | bits[i + 3] for i in range(0, len(bits), 4)))
    out["gray2"] = raw_png(w, h, 2, 0, rows)
    out["wrong_size"] = save(Image.new("RGBA", (w + 1, h), (255, 0, 0, 255)))
    first, second = Image.new("RGBA", cell, (255, 0, 0, 255)), Image.new("RGBA", cell, (0, 0, 255, 255))
    out["apng2"] = save(first, save_all=True, append_images=[second])
    out["truncated"] = out["rgba"][:len(out["rgba"]) * 6 // 10]
    out["garbage"] = b"this is not a PNG at all"
    out["empty"] = b""
    return out


# ---- the steps ----

def upd(target, operation, value=None, png=None):
    s = {"op": "update", "target": target, "operation": operation, "value": value}
    if png is not None:
        s["png"] = png
    return s


def tag(target, value, operation="save_tag"):
    return {"op": "update", "target": target, "operation": operation, "value": value}


def tagv(name, first="001.png", last="003.png", loop=False):
    return {"name": name, "start_frame": first, "end_frame": last, "loop": loop}


def paint(frame, pixels, stale=False):
    return {"op": "paint", "frame": frame, "pixels": pixels, "stale": stale}


def reprocess(frame, despill=None, apply=False, stale=False):
    s = {"op": "apply_reprocess" if apply else "reprocess", "frame": frame, "stale": stale}
    if despill is not None:
        s["despill"] = despill
    return s


def reposition(frame, apply=False, stale=False, **kw):
    return {"op": "apply_reposition" if apply else "reposition", "frame": frame, "stale": stale, "args": kw}


def patch(path, keys, value):
    return {"op": "patch", "path": path, "keys": keys, "value": value}


D = {"op": "describe"}
REPORT = "04_pixel/E/walk/pixel_report.json"
PLACES = "04_pixel/E/walk/8f/placements.json"


def damaged(path, keys, value, frame="000.png"):
    """Spoil one record, compare a reprocess, put the record back."""
    return [{"op": "backup", "path": path}, patch(path, keys, value), reprocess(frame), {"op": "restore", "path": path}]


PIX_STEPS = [
    D, {"op": "pixels", "frame": "000.png"},
    upd("000.png", "duration", 120), upd("000.png", "duration", 0), upd("000.png", "duration", 70000),
    upd("000.png", "duration", 1.5), upd("000.png", "duration", True), upd("000.png", "duration", 65535), upd("000.png", "duration", 65536),
    upd("001.png", "duration", 90),
    upd("001.png", "pose", ["impact", "contact", "contact"]), upd("001.png", "pose", ["contact", "impact"]),
    upd("001.png", "pose", ["bogus"]), upd("001.png", "pose", "contact"),
    upd("001.png", "duplicate"), D,
    upd("copy-1", "move", 0), upd("copy-1", "move", 0), upd("copy-1", "move", 99), upd("copy-1", "move", True),
    upd("copy-1", "move", 1.0), upd("copy-1", "move", -1), upd("copy-1", "duplicate"),
    upd("002.png", "insert_blank"),
    upd("003.png", "insert", png="pal_trns"), upd("003.png", "insert", png="rgba16"), upd("003.png", "insert", png="gray2"),
    upd("003.png", "insert", png="rgb_trns"),
    upd("003.png", "insert", png="wrong_size"), upd("003.png", "insert", png="apng2"), upd("003.png", "insert", png="garbage"),
    upd("003.png", "insert", png="truncated"), upd("003.png", "insert", png="empty"), upd("003.png", "insert"),
    D,
    upd("004.png", "remove"), upd("004.png", "remove"),
    upd(None, "undo"), upd(None, "undo"), upd(None, "redo"), D,
    upd("005.png", "replace", png="rgba"), upd("005.png", "replace", png="la"), upd("005.png", "replace", png="gray_trns"),
    upd("005.png", "replace", png="wrong_size"), upd("005.png", "replace", png="rgba"),
    upd("005.png", "activate", 1), upd("005.png", "activate", 9), upd("005.png", "activate", True),
    upd("005.png", "restore"), D, upd("005.png", "activate", 2), D,
    paint("006.png", [[0, 0, 255, 0, 0, 255], [1, 0, 0, 255, 0, 128]]), paint("006.png", [[2, 0, 1, 2, 3, 4]], stale=True),
    paint("006.png", [[2, 0, 1, 2, 3, 4], [2, 0, 9, 9, 9, 9]]), paint("006.png", [[999, 0, 1, 2, 3, 4]]),
    paint("006.png", [[1, 2, 3]]), paint("006.png", [[0, 0, 255, 0, 0, 255]]), paint("006.png", []),
    paint("006.png", [[3, 3, 256, 0, 0, 0]]), paint("006.png", [[3, 3, True, 0, 0, 0]]),
    paint("005.png", [[4, 4, 10, 20, 30, 255]]), {"op": "pixels", "frame": "006.png"}, {"op": "pixels", "frame": "005.png"},
    upd(None, "playback", {"mode": "loop"}), upd(None, "playback", {"mode": "once", "start_frame": "001.png", "end_frame": "006.png"}),
    upd(None, "playback", {"mode": "once", "start_frame": "006.png", "end_frame": "001.png"}), upd(None, "playback", {"mode": "bogus"}),
    upd(None, "playback", {"mode": "loop", "start_frame": "001.png"}), upd(None, "playback", {"mode": "loop", "start_frame": "001.png", "end_frame": "nope"}),
    upd(None, "playback", "loop"), D, upd(None, "playback", {"mode": "source"}),
    tag(None, tagv("  Strike ")), tag(None, tagv("STRIKE")), tag(None, tagv("a[b]")), tag(None, tagv("Straße", loop=True)),
    tag(None, tagv("STRASSE")), tag(None, tagv("éclat")), tag(None, tagv("zero​width")), tag(None, tagv("\x1cRun\x1f")),
    tag(None, tagv("")), tag(None, tagv("   ")), tag(None, {"name": 5, "start_frame": "001.png", "end_frame": "003.png", "loop": False}),
    tag(None, {"name": "x", "start_frame": "001.png", "end_frame": "003.png", "loop": "yes"}), tag(None, tagv("x", "006.png", "001.png")),
    tag(None, tagv("x", "001.png", "gone.png")), tag(None, "Strike"),
    tag({"tag": 1}, tagv("Strike again", "000.png", "006.png", True)), tag({"tag": 1}, tagv("straße")), tag("nope", tagv("y")),
    tag({"tag": 2}, None, "remove_tag"), tag("nope", None, "remove_tag"), tag(None, None, "remove_tag"), D,
    reprocess("000.png"), reprocess("000.png", "all"), reprocess("000.png", "edge"), reprocess("000.png", "bogus"),
    reprocess("000.png", 5), reprocess("insert-1"), reprocess("copy-1"), reprocess("005.png"), reprocess("nope.png"),
    reprocess("007.png", "edge"), reprocess("007.png", "all"), reprocess("007.png", "profile"),
    reprocess("005.png", apply=True), reprocess("006.png", apply=True, stale=True), reprocess("000.png", apply=True),
    reprocess("000.png", apply=True), D,
    reposition("002.png", dx=1, dy=-1), reposition("002.png", dx=1.5), reposition("002.png", dx=True),
    reposition("002.png", axes="diagonal"), reposition("002.png", reference="002.png"), reposition("002.png", reference=""),
    reposition("002.png", reference="003.png"), reposition("002.png", reference="003.png", axes="both"),
    reposition("002.png", reference="003.png", dx=1), reposition("002.png", dx=999), reposition("002.png", dy=-999),
    reposition("002.png", reference="insert-1"), reposition("insert-1", dx=1), reposition("insert-2", dx=1, dy=1),
    reposition("002.png", reference="005.png", axes="both"),
    reposition("002.png", apply=True, dx=1), reposition("002.png", apply=True, dx=0), reposition("002.png", apply=True, stale=True, dx=2),
    reposition("002.png", apply=True, reference="003.png", axes="both"), D,
    reposition("004.png", apply=True, dx=2), reposition("001.png", reference="004.png", axes="both"),
    reposition("001.png", reference="004.png", axes="vertical"), reposition("001.png", apply=True, reference="004.png", axes="both"), D,
    upd("002.png", "bogus"), upd("7.png", "duration", 5), upd(5, "duration", 5), upd("copy-0", "duration", 5), upd(None, "duration", 5),
    {"op": "delete_insertion", "id": "insert-2"}, D, upd("insert-2", "duration", 5), upd("insert-2", "pose", ["key"]),
    upd("insert-2", "remove"), D,
    *damaged(REPORT, ["method"], "mirror"),
    *damaged(REPORT, ["sets"], {}),
    *damaged(REPORT, ["sets", "8", "sources", 0], -1),
    *damaged(REPORT, ["cell"], 99),
    *damaged(REPORT, ["grid", "size"], 0),
    *damaged(REPORT, ["grid", "ox"], -3),
    *damaged(REPORT, ["grid", "resample"], 0.5),
    *damaged(REPORT, ["grid"], None),
    *damaged(REPORT, ["palette"], []),
    *damaged(REPORT, [], [1, 2]),
    *damaged(PLACES, [], {}),
    *damaged(PLACES, [0, "scale"], 0.5),
    *damaged(PLACES, [0, "scale"], 1.5),
    *damaged(PLACES, [0, "crop"], [-60, 0, 50, 40]),
    *damaged(PLACES, [0, "crop", 2], 0),
    *damaged(PLACES, [0, "crop", 0], 1.0),
    *damaged(PLACES, [0, "paste"], [-5, 3]),
    {"op": "backup", "path": "03_actions/E/walk/selected_8f/000_src00000.png"},
    {"op": "delete", "path": "03_actions/E/walk/selected_8f/000_src00000.png"}, reprocess("000.png"),
    {"op": "restore", "path": "03_actions/E/walk/selected_8f/000_src00000.png"},
    upd(None, "redo"), upd("000.png", "remove"), upd(None, "undo"), upd(None, "undo"), upd(None, "undo"), D,
    # the processed frames change under their replacements (a re-pixelize): versions made for the old ones
    {"op": "backup", "path": "04_pixel/E/walk/8f/frames/005.png"}, {"op": "backup", "path": "04_pixel/E/walk/8f/frames/002.png"},
    {"op": "copy", "from": "04_pixel/E/walk/8f/frames/003.png", "path": "04_pixel/E/walk/8f/frames/005.png"},
    {"op": "copy", "from": "04_pixel/E/walk/8f/frames/003.png", "path": "04_pixel/E/walk/8f/frames/002.png"}, D,
    upd("005.png", "activate", 1), D, {"op": "restore", "path": "04_pixel/E/walk/8f/frames/005.png"},
    {"op": "restore", "path": "04_pixel/E/walk/8f/frames/002.png"}, D,
]

PAINT_STEPS = [
    D, reprocess("000.png"), reprocess("001.png", "all"), reprocess("002.png", "edge"),
    upd("001.png", "replace", png="paint_rgba"), reprocess("001.png"), reprocess("001.png", apply=True), D,
    reposition("003.png", reference="000.png", axes="both"),
    *damaged(REPORT, ["scale"], None, "002.png"),
    *damaged(REPORT, ["scale"], 0.9, "002.png"),
    *damaged(REPORT, ["style"], "pixel", "002.png"),
    *damaged(REPORT, ["green_gaps"], True, "002.png"),
    upd("003.png", "remove"), upd("000.png", "remove"), upd("001.png", "remove"), upd("002.png", "remove"),
    upd("004.png", "remove"), upd("005.png", "remove"), D,
]

def fill(frame, clip="walk100"):
    return {"op": "fill", "frame": frame, "clip": clip, "seed": 7}


MASTER1 = "03_actions/E/walk/selected_8f/001_src00001.png"
REPORT8 = "04_pixel/E/walk/pixel_report.json"
# fill between on fresh copies: the clip ComfyUI would make is a fake one (rust/parity clips below)
FILL_STEPS = [
    fill("000.png"), D, fill("007.png", "walk120"), fill("002.png", "green"), fill("002.png", "none"), fill("nope.png"),
    fill("000.png"), upd("003.png", "duplicate"), fill("003.png"),
    {"op": "backup", "path": REPORT8}, patch(REPORT8, ["method"], "flow"), fill("004.png"), {"op": "restore", "path": REPORT8},
    {"op": "backup", "path": MASTER1}, {"op": "delete", "path": MASTER1}, fill("001.png"), {"op": "restore", "path": MASTER1},
    {"op": "backup", "path": REPORT8}, patch(REPORT8, ["sets", "8", "sources"], []), fill("004.png"), {"op": "restore", "path": REPORT8},
    fill("004.png", "walk100"), upd(None, "undo"), D,
    # a profile that despills only edges, and a clip with green spill inside the tunic. It comes out as under "all":
    # bridge's flatten_background already despills everywhere (checked 2026-12-12, 0 px differ)
    {"op": "profile", "name": "edgy", "data": None}, {"op": "backup", "path": "job.json"},
    patch("job.json", ["inputs", "profile"], "edgy"), fill("005.png", "walkspill"), fill("006.png", "walkspill"),
    {"op": "restore", "path": "job.json"},
]
FILL_PAINT_STEPS = [fill("002.png", "walkpaint"), fill("005.png", "walkpaint"), D]

CASES = [("pix", "8f", PIX_STEPS), ("paint", "6f", PAINT_STEPS), ("pix", "8f", FILL_STEPS), ("paint", "6f", FILL_PAINT_STEPS)]


# ---- running them ----

def label(img: Image.Image) -> str:
    img = img.convert("RGBA")
    return hashlib.sha256(f"{img.width}x{img.height}".encode() + img.tobytes()).hexdigest()[:16]


class Runner:
    def __init__(self, root: Path, directory: Path):
        self.root, self.directory, self.tags, self.last = root, directory, {}, None
        self.seen: dict[str, str] = {}
        self.edits = root / "edits" / "animations" / directory.relative_to(root / "04_pixel")
        self.drafted = None

    def state(self) -> dict | None:
        p = self.edits / "timeline.json"
        return json.loads(p.read_text(encoding="utf-8")) if p.exists() else None

    def table(self) -> dict[str, str]:
        # pictures by their pixels, remembered once seen (a deleted file keeps its name); the source frames too,
        # since a replacement PIL writes can be byte for byte a source frame
        for f in sorted((self.edits / "replacements").glob("*.png")):
            with Image.open(f) as im:
                self.seen[f.stem] = "png:" + label(im)
        for f in sorted((self.directory / "frames").glob("*.png")):
            with Image.open(f) as im:
                self.seen[hashlib.sha256(f.read_bytes()).hexdigest()] = "png:" + label(im)
        t = dict(self.seen)
        for frame in timeline.frames(self.root, self.directory):
            try:
                _, _, src, fp = timeline.frame_artwork(self.root, self.directory, frame.id)
            except Exception:  # noqa: BLE001 - a frame that cannot be read has no fingerprint to name
                continue
            t[fp] = f"art:{src[:12]}:" + (t.get(frame.image.stem, frame.image.stem) if frame.replaced else src[:12])
        for item in (self.state() or {}).get("tags", []):
            self.tags.setdefault(item["id"], f"tag:{len(self.tags) + 1}")
        t.update(self.tags)
        t[str(self.root)] = "<JOB>"
        t[self.root.as_posix()] = "<JOB>"
        return t

    @staticmethod
    def tr(v, t):
        if isinstance(v, str):
            for k in sorted(t, key=len, reverse=True):
                v = v.replace(k, t[k])
            return v
        if isinstance(v, list):
            return [Runner.tr(x, t) for x in v]
        if isinstance(v, dict):
            return {k: Runner.tr(x, t) for k, x in v.items()}
        return v

    def target(self, v):
        if isinstance(v, dict) and "tag" in v:
            return next((k for k, n in self.tags.items() if n == f"tag:{v['tag']}"), None)
        return v

    def summary(self, draft, t) -> dict:
        args = self.drafted
        receipt = {"inputs": {p.relative_to(self.root).as_posix(): d for p, d in args["inputs"].items()},
                   "details": args["details"], "provenance": args["provenance"], "candidate": "CANDIDATE"}
        view = draft.view(False)
        view.pop("fingerprint")
        return {"view": self.tr(view, t), "receipt": self.tr(json.dumps(receipt, sort_keys=True), t),
                "candidate": label(Image.fromarray(args["result"])), "changed": draft.changed_pixels}

    def fill(self, s: dict) -> dict:
        """fill_between with a stand-in ComfyUI that hands back a prepared clip; the result or the refusal (and
        whether the queue would try again), the provenance it logged, and the in-between picture it kept."""
        clip = s["clip"]

        class Fake:
            def run_template(self, slot, values, out):
                out.mkdir(parents=True, exist_ok=True)
                name = "still.png" if clip == "none" else f"{clip}.mp4"
                shutil.copy(OUT / "clips" / name, out / name)
                return {"slot": slot, "prompt_id": "fake-1", "values": dict(values), "files": [str(out / name)]}

        job = Job(self.root)
        before = len(job.read_meta().get("provenance", []))
        try:
            out = frame_repair.fill_between(job, "E", "walk", self.directory.name, s["frame"], seed=s["seed"],
                                            bridge=functools.partial(generate.bridge, client=Fake()))
        except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
            out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
        out["provenance"] = job.read_meta().get("provenance", [])[before:]
        bridges = self.root / "03_actions/E/walk/bridges"
        out["bridges"] = {f.name: label(Image.open(f)) if f.suffix == ".png" else "clip"
                          for f in sorted(bridges.glob("*")) if f.is_file()} if bridges.exists() else {}
        raw = json.dumps(out)
        for k in (str(self.root).replace("\\", "\\\\"), str(self.root)):     # as in a repr, then plain
            raw = raw.replace(json.dumps(k)[1:-1], "<JOB>")
        return json.loads(raw.replace("\\\\", "/"))

    def run(self, s: dict, pngs: dict[str, bytes]) -> dict:
        op, root, d = s["op"], self.root, self.directory
        t = self.table()
        out = None
        try:
            if op == "update":
                value = s.get("value")
                if "png" in s:
                    value = pngs[s["png"]]
                out = {"selected": timeline.update(root, d, self.target(s["target"]), s["operation"], value)}
            elif op == "paint":
                fp = STALE_FP if s["stale"] else timeline.frame_artwork(root, d, s["frame"])[3]
                out = {"selected": timeline.update(root, d, s["frame"], "paint", {"fingerprint": fp, "pixels": s["pixels"]})}
            elif op in ("reprocess", "apply_reprocess"):
                draft = frame_repair.prepare(root, d, s["frame"], s.get("despill", "profile"))
                if op == "reprocess":
                    out = self.summary(draft, t)
                else:
                    body = {"fingerprint": STALE_FP if s["stale"] else draft.fingerprint}
                    if "despill" in s:
                        body["despill"] = s["despill"]
                    out = {"selected": timeline.update(root, d, s["frame"], "reprocess", body)}
            elif op in ("reposition", "apply_reposition"):
                a = s["args"]
                draft = frame_repair.prepare_reposition(root, d, s["frame"], dx=a.get("dx", 0), dy=a.get("dy", 0),
                                                        reference=a.get("reference"), axes=a.get("axes", "vertical"))
                if op == "reposition":
                    out = self.summary(draft, t)
                else:
                    body = {"fingerprint": STALE_FP if s["stale"] else draft.fingerprint, **a}
                    out = {"selected": timeline.update(root, d, s["frame"], "reposition", body)}
            elif op == "describe":
                out = {"view": timeline.describe(root, d, BASE_FPS)}
            elif op == "pixels":
                v = timeline.describe_pixels(root, d, s["frame"])
                img = Image.frombytes("RGBA", (v["width"], v["height"]), b64decode(v["rgba"]))
                src = Image.frombytes("RGBA", (v["width"], v["height"]), b64decode(v["source_rgba"])) if "source_rgba" in v else None
                out = {"width": v["width"], "height": v["height"], "palette": v["palette"], "fingerprint": v["fingerprint"],
                       "image": label(img), "source": label(src) if src else None}
            elif op == "patch":
                p = root / s["path"]
                data = json.loads(p.read_text(encoding="utf-8"))
                if not s["keys"]:
                    data = s["value"]
                else:
                    at = data
                    for k in s["keys"][:-1]:
                        at = at[k]
                    at[s["keys"][-1]] = s["value"]
                p.write_text(json.dumps(data, indent=2), encoding="utf-8", newline="\n")
                out = {}
            elif op == "backup":
                shutil.copy(root / s["path"], str(root / s["path"]) + ".bak")
                out = {}
            elif op == "restore":
                shutil.move(str(root / s["path"]) + ".bak", root / s["path"])
                out = {}
            elif op == "delete":
                (root / s["path"]).unlink()
                out = {}
            elif op == "profile":
                (Path(HOME) / "profiles").mkdir(parents=True, exist_ok=True)
                (Path(HOME) / "profiles" / f"{s['name']}.json").write_text(json.dumps(s["data"], indent=2), encoding="utf-8")
                out = {}
            elif op == "fill":
                out = self.fill(s)
            elif op == "copy":
                shutil.copy(root / s["from"], root / s["path"])
                out = {}
            elif op == "delete_insertion":
                digest = self.state()["insertions"][s["id"]]
                (self.edits / "replacements" / f"{digest}.png").unlink()
                out = {}
            else:
                raise AssertionError(op)
        except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
            out = {"error": str(e)}
        t.update(self.table())
        record = {"out": self.tr(out, t)}
        state = self.state()
        text = json.dumps(self.tr(state, t), indent=2) if state is not None else None
        record["state"] = text if text != self.last else None
        self.last = text
        pictures = set()
        for f in (self.edits / "replacements").glob("*.png"):
            pictures.add(t[f.stem])
        record["pictures"] = sorted(pictures)
        return record


def make_clips(folder: Path) -> None:
    """The clips the stand-in ComfyUI hands back, made with ffmpeg (H.264, as H3's): the walker at the masters' size,
    a bigger one (the in-between is resized to the master), all green (nothing left after the key), the painted
    walker; and a still where a video should be."""
    folder.mkdir(parents=True)
    looks = {"walk100": (100, {"sword": 6}), "walk120": (120, {"sword": 6}), "green": (100, None), "walkpaint": (100, {"cape": (40, 140, 60)}),
             "walkspill": (100, {"sword": 6, "spill": True})}
    for name, (size, look) in looks.items():
        with tempfile.TemporaryDirectory() as tmp:
            for t in range(24):
                spill = look is not None and look.pop("spill", False)
                im = figure(t, **look) if look is not None else Image.new("RGB", (100, 100), (0, 255, 0))
                if spill:
                    look["spill"] = True
                    ImageDraw.Draw(im).rectangle([44, 44, 56, 54], fill=(90, 170, 80))
                (im if im.size == (size, size) else im.resize((size, size), Image.NEAREST)).save(Path(tmp) / f"{t:03d}.png")
            subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-framerate", "24", "-i", str(Path(tmp) / "%03d.png"),
                            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", str(folder / f"{name}.mp4")], check=True)
    figure(3).save(folder / "still.png")


def main() -> None:
    if OUT.exists():
        shutil.rmtree(OUT)
    (OUT / "pngs").mkdir(parents=True)
    build(OUT / "cases")
    cell = Image.open(next((OUT / "jobs/pix/hero/pix/04_pixel/E/walk/8f/frames").glob("*.png"))).size
    pngs = pictures(cell)
    big = Image.open(next((OUT / "jobs/paint/hero/paint/04_pixel/E/walk/6f/frames").glob("*.png"))).size
    pngs["paint_rgba"] = pictures(big)["rgba"]
    for name, data in pngs.items():
        (OUT / "pngs" / f"{name}.png").write_bytes(data)
    make_clips(OUT / "clips")
    edgy = {**dataclasses.asdict(resolve(None)), "name": "edgy", "despill": "edge"}
    for step in FILL_STEPS:
        if step["op"] == "profile":
            step["data"] = edgy
    golden = []
    real_draft = frame_repair._draft
    for name, set_name, steps in CASES:
        with tempfile.TemporaryDirectory() as tmp:
            jobs = Path(tmp) / "jobs"
            shutil.copytree(OUT / "cases" / name, jobs)
            root = jobs / "hero" / name
            runner = Runner(root, timeline.directory(root, "E", "walk", set_name))

            def capture(root_, current, result, **kw):
                runner.drafted = {"result": result, **kw}
                return real_draft(root_, current, result, **kw)

            frame_repair._draft = capture
            results = [runner.run(s, pngs) for s in steps]
            frame_repair._draft = real_draft
        golden.append({"name": name, "set": set_name, "steps": steps, "results": results})
        errors = sum("error" in r["out"] for r in results)
        print(f"{name}: {len(steps)} steps, {errors} refused, {len(results[-1]['pictures'])} pictures")
    (OUT / "timeline.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
