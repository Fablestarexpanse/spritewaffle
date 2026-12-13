"""Write the golden file for the Rust sheet import (crates/sw-gen `sheet_import`; tests/sheet_parity.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_sheet_golden.py
Made-up sheets (flat figures on a parchment-like background) and a stand-in ComfyUI whose SAM 3 hands back a made-up
mask (RGB, with edge pixels near the threshold so the grey weights count). Recorded from Python's queue stage (`need`,
then `sheet_import.import_sheet`): per case the result or the refusal (and whether the queue would try again), what
was sent to ComfyUI, the job's inputs, stages and provenance, and every file in the job. `<GIVES>` in a case's
arguments is the folder of sheets; `<JOB>` the job's folder; paths are written with `/`.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
HOME = tempfile.mkdtemp(prefix="sw-sheet-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME            # never Ronan's profiles/
from spritewaffle.core import sheet_import  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_action_golden import StandIn, job_meta, label  # noqa: E402
from make_transfer_golden import normal  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/sheet"
RING = [(200, 60, 60), (60, 220, 60), (140, 120, 130), (128, 128, 128), (127, 127, 128), (250, 110, 20)]


def draw(size: tuple[int, int], figs: list[tuple[int, int, int, int]], specks=(), lines=()) -> tuple[Image.Image, Image.Image]:
    """A sheet (W, H) with a figure in each box (x, y, w, h): a body ellipse and a head, shaded by row; and its mask."""
    W, H = size
    yy, xx = np.mgrid[0:H, 0:W]
    sheet = np.dstack([225 + 20 * np.sin(xx / 37), 205 + 15 * np.cos(yy / 23), 160 + 10 * np.sin((xx + yy) / 51)]).astype(np.uint8)
    on = np.zeros((H, W), bool)
    for i, (x, y, w, h) in enumerate(figs):
        head = (xx - (x + w / 2)) ** 2 / (w / 3.2) ** 2 + (yy - (y + h * 0.14)) ** 2 / (h * 0.14) ** 2 <= 1
        body = (xx - (x + w / 2)) ** 2 / (w / 2) ** 2 + (yy - (y + h * 0.62)) ** 2 / (h * 0.38) ** 2 <= 1
        fig = head | body
        on |= fig
        shade = np.clip(40 + 30 * i + (yy - y) * 120 // max(h, 1), 0, 255).astype(np.uint8)
        sheet[fig] = np.dstack([shade, 255 - shade, np.full_like(shade, 90 + 20 * i)])[fig]
    for x, y, h in lines:
        on[y:y + h, x] = True
        sheet[y:y + h, x] = (30, 30, 200)
    for x, y in specks:
        on[y, x] = True
    mask = np.where(on[..., None], 255, 0).astype(np.uint8).repeat(3, 2)
    edge = on & ~np.pad(on, 1)[2:, 1:-1] | on & ~np.pad(on, 1)[:-2, 1:-1]
    ys, xs = np.nonzero(edge)
    for k, (y, x) in enumerate(zip(ys, xs)):
        mask[y, x] = RING[k % len(RING)]
    return Image.fromarray(sheet), Image.fromarray(mask)


SHEETS = {
    "four": ((900, 460), [(30, 40, 120, 380), (250, 60, 140, 360), (470, 80, 110, 330), (680, 50, 150, 370)], (), ()),
    "tall": ((1500, 1320), [(40, 30, 420, 1250), (520, 80, 380, 1180), (980, 60, 440, 1200)], (), ()),
    "near_one": ((700, 960), [(40, 30, 380, 900), (520, 400, 20, 20)], (), ()),
    "eight": ((960, 200), [(10 + 118 * i, 20 + (i % 3) * 8, 40 + 3 * i, 150 - 4 * i) for i in range(8)], (), ()),
    "three": ((640, 300), [(20, 20, 150, 260), (240, 30, 160, 240), (450, 25, 140, 250)], (), ()),
    "tie": ((620, 320), [(40, 20, 160, 280), (380, 20, 160, 280)], [(5, 5), (600, 300), (300, 150), (301, 151)], ()),
    "line": ((400, 320), [(30, 20, 180, 280)], (), [(300, 40, 230)]),
    "wide": ((500, 160), [(20, 20, 40, 100), (120, 50, 260, 30)], (), ()),
}


def make_gives(folder: Path) -> None:
    folder.mkdir(parents=True)
    for name, (size, figs, specks, lines) in SHEETS.items():
        sheet, mask = draw(size, figs, specks, lines)
        sheet.save(folder / f"{name}.png")
        mask.save(folder / f"{name}_mask.png")


def g(name: str) -> str:
    return f"<GIVES>/{name}.png"


FOUR = {"image": g("four"), "views": ["S", "SE", "E", "N"]}
CASES = [
    {"name": "four", "args": FOUR, "gives": ["four_mask.png"]},
    # figures taller than the canvas allows: scaled down (area)
    {"name": "tall", "args": {"image": g("tall"), "views": ["N", "S", "E"]}, "gives": ["tall_mask.png"]},
    # just above 1: the small view keeps its size (a copy)
    {"name": "near_one", "args": {"image": g("near_one"), "views": ["S", "E"]}, "gives": ["near_one_mask.png"]},
    {"name": "eight", "args": {"image": g("eight"), "views": ["SW", "W", "NW", "N", "NE", "E", "SE", "S"]}, "gives": ["eight_mask.png"]},
    {"name": "no_mirror", "args": {**FOUR, "mirror": False}, "gives": ["four_mask.png"]},
    {"name": "mirror_zero", "args": {**FOUR, "mirror": 0}, "gives": ["four_mask.png"]},
    # the views as one string: one facing a letter
    {"name": "string_views", "args": {"image": g("three"), "views": "SEN"}, "gives": ["three_mask.png"]},
    # two figures of the same size: left to right; specks are not figures
    {"name": "tie", "args": {"image": g("tie"), "views": ["E", "S"], "subject": "hare character"}, "gives": ["tie_mask.png"]},
    {"name": "line", "args": {"image": g("line"), "views": ["S", "N"], "subject": 7}, "gives": ["line_mask.png"]},
    # over an older anchor and facings: they are kept as takes; the project reference goes
    {"name": "again", "args": FOUR, "gives": ["four_mask.png"], "old": True,
     "inputs": {"project_reference_id": "ref1", "sheet": "old.png", "style": "painted"}},
    # refusals
    {"name": "missing_views", "args": {"image": g("four"), "views": []}, "gives": []},
    {"name": "nothing", "args": {}, "gives": []},
    {"name": "bad_view", "args": {"image": g("four"), "views": ["S", "X", 3]}, "gives": []},
    {"name": "twice", "args": {"image": g("four"), "views": ["S", "E", "S"]}, "gives": []},
    {"name": "twice_string", "args": {"image": g("four"), "views": "SES"}, "gives": []},
    {"name": "no_front", "args": {"image": g("four"), "views": ["E", "N"]}, "gives": []},
    {"name": "no_file", "args": {"image": "<GIVES>//./nope.png", "views": ["S"]}, "gives": []},
    {"name": "image_number", "args": {"image": 5, "views": ["S"]}, "gives": []},
    {"name": "too_few", "args": {"image": g("four"), "views": ["S", "SE", "E", "N", "NE"]}, "gives": ["four_mask.png"]},
    {"name": "too_wide", "args": {"image": g("wide"), "views": ["S", "E"]}, "gives": ["wide_mask.png"]},
    {"name": "comfy_gives_nothing", "args": FOUR, "gives": []},
]


def files(d: Path) -> dict:
    out = {}
    for p in sorted(d.rglob("*")):
        if not p.is_file() or p.name == "job.json":
            continue
        rel = re.sub(r"_\d{8}_\d{6}(_\d+)?\.", "_STAMP.", p.relative_to(d).as_posix())
        if p.suffix == ".png":
            out[rel] = label(Image.open(p))
        elif p.name == "index.json":
            out[rel] = [{k: ("STAMP" if k in ("take", "kept") else v) for k, v in t.items()} for t in json.loads(p.read_text())]
        elif p.suffix == ".json":
            out[rel] = json.loads(p.read_text(encoding="utf-8"))
        else:
            out[rel] = hashlib.sha256(p.read_bytes()).hexdigest()[:16]
    return out


def build(case: dict, folder: Path) -> None:
    root = folder / "made_up" / "j1"
    root.mkdir(parents=True)
    meta = job_meta(case.get("inputs", {}), {})
    if case.get("old"):
        (root / "01_anchor").mkdir()
        (root / "02_facings").mkdir()
        Image.new("RGB", (64, 64), (0, 255, 0)).save(root / "01_anchor" / "anchor.png")
        for f, c in (("S", (200, 0, 0)), ("E", (0, 0, 200))):
            Image.new("RGB", (64, 64), c).save(root / "02_facings" / f"{f}.png")
        meta["provenance"] = [{"output": "01_anchor/anchor.png", "template": "anchor_still", "values": {"seed": 1}}]
        meta["stages"] = {"anchor": {"status": "approved", "time": "2026-01-01T00:00:00"}}
    (root / "job.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")


def gnormal(v, gives: Path, root: Path, base: Path):
    raw = json.dumps(v)
    for k in (str(gives).replace("\\", "\\\\"), str(gives), gives.as_posix()):
        raw = raw.replace(json.dumps(k)[1:-1], "<GIVES>")
    return normal(json.loads(raw), root, base)


def run(case: dict, tmp: Path) -> dict:
    folder = tmp / case["name"]
    shutil.copytree(OUT / "cases" / case["name"], folder)
    root = folder / "made_up" / "j1"
    gives = OUT / "gives"
    client = StandIn(gives, case["gives"])
    a = {k: v.replace("<GIVES>", gives.as_posix()) if isinstance(v, str) and k == "image" else v for k, v in case["args"].items()}
    try:
        missing = [k for k in ("image", "views") if not a.get(k)]     # the queue's `need`
        if missing:
            raise ValueError(f"missing args {missing}")
        out = sheet_import.import_sheet(Job.open(root), a["image"], a["views"], subject=a.get("subject", "character"),
                                        client=client, mirror=a.get("mirror", True))
    except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
        out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
    meta = json.loads((root / "job.json").read_text(encoding="utf-8"))
    for s in meta["stages"].values():
        if s.get("time") != "2026-01-01T00:00:00":
            s["time"] = "TIME"
    result = {"out": out, "calls": client.calls, "inputs": meta["inputs"], "stages": meta["stages"],
              "provenance": meta["provenance"], "files": files(root)}
    return gnormal(result, gives, root, folder)


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    make_gives(OUT / "gives")
    golden = []
    for case in CASES:
        build(case, OUT / "cases" / case["name"])
        with tempfile.TemporaryDirectory() as tmp:
            result = run(case, Path(tmp))
        golden.append({**case, "result": result})
        o = result["out"]
        print(case["name"], "->", o.get("error") if "error" in o else f"{o}; {len(result['files'])} files")
    (OUT / "sheet.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
