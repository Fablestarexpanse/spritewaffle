"""Golden for the Rust `export` stage: made-up jobs exported by Python's `stages.export`.

Each case is a job pixelized (and edited, mirrored, attached) by Python. Writes
rust/crates/sw-gen/tests/golden/export/: per case the job as it is before export (base folder `assets`, as
`jobs/` is gitignored), and export.json with Python's result or error and a description of every file in
06_export. PNG, GIF and zlib bytes are the encoder's own, so files are described by what they decode to:
- `<name>.json`: the text; receipts: their inputs, and the names of the outputs they record;
- PNGs: sha256 of the RGBA pixels; previews: each shown frame (merged when alike) with its duration, and the loop;
- `.aseprite`: sha256 of the file with each cel's pixels unzipped and the size fields left out.
The Rust test describes its own files the same way.

Run from the repo root: .venv/Scripts/python rust/parity/make_export_golden.py
"""
from __future__ import annotations

import hashlib
import io
import json
import shutil
import struct
import sys
import tempfile
import zlib
from pathlib import Path

import numpy as np
from PIL import Image, ImageSequence

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import job_json, write_clip  # noqa: E402
from spritewaffle.core import attach, stages, timeline  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import GameProfile  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/export"
PROFILE = GameProfile(name="std-24", cell_size=32, sprite_height_px=24)   # small cells keep the golden small


def rgba_digest(a: np.ndarray) -> str:
    a = np.array(a, np.uint8)
    a[a[..., 3] == 0] = 0                                        # unseen colour is not compared
    return hashlib.sha256(np.array(a.shape, np.int64).tobytes() + a.tobytes()).hexdigest()


def preview(path: Path) -> dict:
    shown = []
    with Image.open(path) as im:
        loop = im.info.get("loop")
        for frame in ImageSequence.Iterator(im):
            d = rgba_digest(np.array(frame.convert("RGBA")))
            ms = round(frame.info.get("duration", 0))
            if shown and shown[-1][0] == d:
                shown[-1][1] += ms
            else:
                shown.append([d, ms])
    return {"loop": loop, "frames": shown}


def aseprite_digest(path: Path) -> str:
    b = path.read_bytes()
    out = bytearray(b[4:128])
    nframes = struct.unpack_from("<H", b, 6)[0]
    o = 128
    for _ in range(nframes):
        fsize, = struct.unpack_from("<I", b, o)
        out += b[o + 4:o + 16]
        c, end = o + 16, o + fsize
        while c < end:
            csize, ctype = struct.unpack_from("<IH", b, c)
            data = b[c + 6:c + csize]
            if ctype == 0x2005:
                data = data[:20] + zlib.decompress(data[20:])
            out += struct.pack("<H", ctype) + data
            c += csize
        o = end
    return hashlib.sha256(bytes(out)).hexdigest()


def describe(root: Path) -> dict:
    out = {}
    for p in sorted(root.rglob("*"), key=lambda p: p.as_posix()):
        if p.is_dir():
            continue
        rel = p.relative_to(root).as_posix()
        if p.name.endswith(".receipt"):
            r = json.loads(p.read_text(encoding="utf-8"))
            out[rel] = {k: (sorted(v) if k == "outputs" else v) for k, v in r.items()}
        elif p.name.endswith(".lock"):
            out[rel] = "lock"
        elif p.suffix == ".json":
            out[rel] = p.read_text(encoding="utf-8")
        elif p.name.endswith(("_preview.png", "_preview.gif")):
            out[rel] = preview(p)
        elif p.suffix == ".png":
            with Image.open(p) as im:
                out[rel] = "pixels " + rgba_digest(np.array(im.convert("RGBA")))
        elif p.suffix == ".aseprite":
            out[rel] = "aseprite " + aseprite_digest(p)
        else:
            raise AssertionError(rel)
    return out


def png_bytes(a: np.ndarray) -> bytes:
    buf = io.BytesIO()
    Image.fromarray(a).save(buf, format="PNG")
    return buf.getvalue()


def cell(job: Job, facing: str, s: str, f: str) -> np.ndarray:
    return np.array(Image.open(job.root / f"04_pixel/{facing}/walk" / s / "frames" / f).convert("RGBA"))


def pixelized(base: Path, name: str, n=8, sets=None, loop=True, style=None, raw: bytes | None = b"the clip") -> Job:
    j = base / "hero" / name
    write_clip(j / "03_actions/E/walk", n, sets or {"4": [0, 2, 4, 6], "8": list(range(8))}, loop, raw)
    (j / "job.json").write_text(json.dumps(job_json("hero", name, {"style": style} if style else {}), indent=2))
    job = Job.open(j)
    stages.pixel(job, PROFILE, "E", "walk")
    return job


def effect_job(base: Path, fps=10):
    d = base / "hero" / "fx" / "06_export" / "effect" / "fireball"
    d.mkdir(parents=True)
    (d / "fireball.json").write_text(json.dumps({"name": "fireball", "fps": fps}))
    (base / "hero" / "fx" / "job.json").write_text(json.dumps(job_json("hero", "fx", {"asset_type": "effect"}), indent=2))


def edit(job: Job, facing: str, s: str):
    sd = job.root / f"04_pixel/{facing}/walk/{s}"
    return lambda name, op, value=None: timeline.update(job.root, sd, name, op, value)


# ---- cases: each builds a job under base and gives its args ----

def plain(base):
    pixelized(base, "plain", n=16, sets={"4": [0, 4, 8, 12], "16": list(range(16))})   # 16f plays at 16 fps: 62.5 ms rounds to 62
    return "plain", {}


def edited(base):
    job = pixelized(base, "edited")
    up = edit(job, "E", "8f")
    up("002.png", "duplicate")
    up("006.png", "move", 1)
    up("005.png", "remove")
    up("001.png", "duration", 150)
    c = cell(job, "E", "8f", "003.png"); c[c[..., 3] > 0] = c[c[..., 3] > 0][::-1]
    up("003.png", "replace", png_bytes(c))
    up("000.png", "insert", png_bytes(cell(job, "E", "8f", "007.png")))
    up("002.png", "pose", ["contact"])
    up(None, "playback", {"mode": "loop", "start_frame": "001.png", "end_frame": "007.png"})
    up(None, "save_tag", {"name": "it's a step", "start_frame": "000.png", "end_frame": "004.png", "loop": True})
    up(None, "save_tag", {"name": "still", "start_frame": "003.png", "end_frame": "003.png", "loop": False})
    edit(job, "E", "4f")("002.png", "duration", 125)
    return "edited", {}


def once(base):
    job = pixelized(base, "once", loop=False)
    edit(job, "E", "4f")(None, "playback", {"mode": "once"})
    return "once", {"format": "png"}


def attached(base):
    effect_job(base)
    job = pixelized(base, "attached")
    attach.set_attachment(job, "E", "walk", "hero/fx", frame=2, x=10, y=12, kind="projectile", speed=2.3456)   # rounds to 3 places
    edit(job, "E", "8f")("002.png", "remove")                    # the 8f set loses the effect's frame
    return "attached", {}


def mirrored(base):
    effect_job(base, fps=8)
    job = pixelized(base, "mirrored")
    stages.mirror_action(job, PROFILE, "W", "walk")
    attach.set_attachment(job, "W", "walk", "hero/fx", frame=1, x=3, y=4, layer="behind", kind="projectile", speed=0.0)
    return "mirrored", {"facing": "W"}


def painted(base):
    pixelized(base, "painted", style="painted")
    return "painted", {}


def again(base):
    job = pixelized(base, "again")
    stages.export(job, PROFILE, "E", "walk")
    up = edit(job, "E", "8f")
    up("006.png", "remove")
    up("007.png", "remove")
    return "again", {}


def aseprite_only(base):
    pixelized(base, "aseonly", raw=None)
    return "aseonly", {"format": "aseprite"}


def stale(base):
    job = pixelized(base, "stale")
    frame = job.root / "03_actions/E/walk/extracted/00002.png"
    a = np.array(Image.open(frame)); a[0, 0] = 255 - a[0, 0]
    Image.fromarray(a).save(frame)
    return "stale", {}


def stale_clip(base):
    job = pixelized(base, "staleclip")
    (job.root / "03_actions/E/walk/raw.mp4").write_bytes(b"another clip")
    return "staleclip", {}


def stale_mirror(base):
    job = pixelized(base, "stalemirror")
    stages.mirror_action(job, PROFILE, "W", "walk")
    frame = job.root / "03_actions/E/walk/extracted/00001.png"
    a = np.array(Image.open(frame)); a[0, 0] = 255 - a[0, 0]
    Image.fromarray(a).save(frame)
    return "stalemirror", {"facing": "W"}


def disagree(base):
    job = pixelized(base, "disagree")
    p = job.root / "04_pixel/E/walk/4f/indices.npy"
    ind = np.load(p)
    ys, xs = np.nonzero(ind[1] >= 0)
    ind[1, ys[0], xs[0]] = (ind[1, ys[0], xs[0]] + 1) % 4
    np.save(p, ind)
    return "disagree", {}


def bad_format(base):
    pixelized(base, "badformat", sets={"4": [0, 2, 4, 6]})
    return "badformat", {"format": "gif"}


CASES = [plain, edited, once, attached, mirrored, painted, again, aseprite_only, stale, stale_clip, stale_mirror, disagree, bad_format]


def run(name: str, tree: Path, job_name: str, args: dict) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp) / "assets"
        shutil.copytree(tree, base)
        job = Job.open(base / "hero" / job_name)
        a = {"facing": "E", "action": "walk", **args}
        result = {"job": f"hero/{job_name}", "args": a}
        try:
            written = stages.export(job, PROFILE, a["facing"], a["action"], a.get("format", "both"))
        except Exception as e:
            result["error"] = str(e)
        else:
            result["written"] = {k: sorted(v) for k, v in written.items()}
            entry = dict(job.read_meta()["stages"][f"export:{a['facing']}/{a['action']}"])
            entry.pop("time")
            result["stage"] = entry
        out = job.root / "06_export"
        result["files"] = describe(out) if out.exists() else {}
        return result


if __name__ == "__main__":
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    cases = []
    for make in CASES:
        tree = OUT / make.__name__
        job_name, args = make(tree / "assets")
        if make is not plain:                                    # int8 indices: smaller, and another dtype to read
            for p in (tree / "assets").rglob("indices.npy"):
                np.save(p, np.load(p).astype(np.int8))
        c = {"name": make.__name__, **run(make.__name__, tree / "assets", job_name, args)}
        cases.append(c)
        print(c["name"], c.get("error") or f"{len(c['files'])} files")
    (OUT / "export.json").write_text(json.dumps(cases, indent=1), encoding="utf-8")
    print(OUT, round(sum(p.stat().st_size for p in OUT.rglob('*') if p.is_file()) / 1024), "KB")
