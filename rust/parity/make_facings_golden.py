"""Write the golden files for the Rust facings stage (crates/sw-gen, `facings`).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_facings_golden.py
Made-up jobs and made-up "generated" pictures; no ComfyUI. Recorded from the real Python code:
  1. prompts: `builder.facing` for every facing, both cameras, every style, with and without a note.
  2. measures: `generate.drift`, `generate.turned_from`, `layout.asymmetry` on pairs of made-up pictures.
  3. the whole stage: `generate.facings` with a stand-in client that hands back one fixed picture per call.
     For each case: the job folder before, what was sent, the pictures the stand-in gave, and afterwards
     job.json (clock values replaced), the report, the facing pictures and the takes index.
"""
import json
import os
import shutil
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

from spritewaffle.core import generate
from spritewaffle.core.job import Job
from spritewaffle.core.profile import resolve
from spritewaffle.frames import layout
from spritewaffle.pixel import chroma
from spritewaffle.prompts import builder, styles

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-gen" / "tests" / "golden"
PROFILES = {
    "side48": {"name": "side48"},
    "top4": {"name": "top4", "projection": "topdown_34", "cell_size": 128, "sprite_height_px": 104, "directions": 4, "mirror_allowed": False},
    "iso32": {"name": "iso32", "projection": "iso_2to1", "cell_size": 48, "sprite_height_px": 32},
}
GREEN = (14, 240, 22)
SKIN, DARK = (224, 172, 140), (20, 16, 24)


def figure(body=(70, 90, 190), width=24, height=60, head=SKIN, mark=None, bag=False, noise=None) -> np.ndarray:
    """A made-up figure on an off-green background, as a model draws it. `mark` = "left"/"right": a nose,
    so a turned view differs from the front; `bag`: something on one side only."""
    a = np.zeros((128, 96, 3), np.uint8)
    a[:] = GREEN
    x0, y1 = 48 - width // 2, 110
    y0 = y1 - height
    a[y0:y1, x0:x0 + width] = body
    if noise is not None:                                # a textured body: every pixel its own colour, fixed by the seed
        rng = np.random.default_rng(noise)
        a[y0:y1, x0:x0 + width] = np.clip(np.array(body) + rng.integers(-60, 61, (height, width, 3)), 0, 255)
    a[y0:y1, x0] = a[y0:y1, x0 + width - 1] = a[y0, x0:x0 + width] = a[y1 - 1, x0:x0 + width] = DARK
    a[y0 - 14:y0, 40:56] = head
    a[y0 - 14, 40:56] = DARK
    if mark == "right":
        a[y0 - 9:y0 - 5, 56:60] = head
    if mark == "left":
        a[y0 - 9:y0 - 5, 36:40] = head
    if bag:
        a[y0 + 20:y0 + 40, x0 + width:x0 + width + 10] = (150, 100, 40)
    return a


def big(seed: int, w: int, h: int) -> np.ndarray:
    """A textured blob larger than 64x96 with a ragged edge and holes, so scaling it down averages opaque
    and clear pixels together (the averaging and the alpha handling of the resize both matter)."""
    rng = np.random.default_rng(seed)
    a = np.zeros((200, 150, 3), np.uint8)
    a[:] = GREEN
    body = rng.integers(0, 256, (h, w, 3))
    body[..., 1] = np.minimum(body[..., 1], np.maximum(body[..., 0], body[..., 2]))      # never greener than the key
    keep = rng.random((h, w)) > 0.15
    keep[5:-5, 5:-5] |= rng.random((h - 10, w - 10)) > 0.02
    y0, x0 = (200 - h) // 2, (150 - w) // 2
    a[y0:y0 + h, x0:x0 + w][keep] = body[keep]
    return a


BLUE, RED = (70, 90, 190), (200, 40, 40)
HAIR = (90, 60, 30)
PICS = {
    "front": figure(),
    "front_bag": figure(bag=True),
    "east": figure(width=16, mark="right"),
    "west": figure(width=16, mark="left"),
    "back": figure(head=HAIR),
    "red_west": figure(body=RED, width=16, mark="left"),           # colours drifted
    "se": figure(width=20, mark="right"),
    "ne": figure(width=20, head=HAIR, mark="right"),
    "nw": figure(width=20, head=HAIR, mark="left"),
    "tall_sw": figure(width=20, height=80, mark="left"),           # height drifted
    "east2": figure(width=14, mark="right", body=(60, 100, 180)),
    "red_ne": figure(body=RED, width=20, head=HAIR, mark="right"),
    "red_nw": figure(body=RED, width=20, head=HAIR, mark="left"),
    # for the measures: textured bodies of odd sizes (the scaling to 64x96 matters) and a green one (the edge despill matters)
    "noisy_a": figure(width=23, height=57, noise=1),
    "noisy_b": figure(width=31, height=71, noise=2, mark="left"),
    "noisy_c": figure(width=9, height=33, noise=3, body=(160, 120, 60)),
    "greenish": figure(body=(60, 200, 70), width=22, noise=4),
    "big_a": big(5, 101, 157),
    "big_b": big(6, 83, 131),
}


class StandIn:
    """In place of ComfyClient: hands back the next picture of `gives` and keeps what it was sent."""
    def __init__(self, root: Path, gives: list[str]):
        self.root, self.gives, self.calls = root, list(gives), []

    def run_template(self, slot, values, out_dir, base=None, timeout=3600):
        rel = lambda p: Path(p).relative_to(self.root).as_posix()
        self.calls.append({"slot": slot, "values": {**values, "ref_images": [rel(p) for p in values["ref_images"]]}})
        for p in values["ref_images"]:
            assert Path(p).is_file(), p
        out = Path(out_dir)
        out.mkdir(parents=True, exist_ok=True)
        Image.fromarray(PICS[self.gives[len(self.calls) - 1]]).save(out / "ComfyUI_00001_.png")
        return {"slot": slot, "prompt_id": f"p-{len(self.calls)}", "values": dict(values), "files": [str(out / "ComfyUI_00001_.png")]}


def flat(name: str) -> np.ndarray:
    """A picture as a finished still: keyed and put back on pure green, as every saved still is."""
    a = chroma.key(PICS[name], despill="all")
    return np.where(a[..., 3:] > 0, a[..., :3], np.array([0, 255, 0], np.uint8)).astype(np.uint8)


STAGE_CASES = [
    # every facing; W comes out red and is mirrored from E, SW too tall and mirrored from SE; NE and NW are both red, so neither is mirrored
    {"name": "all8", "profile": "side48", "args": {"seed": 7}, "inputs": {"asset_type": "character"},
     "anchor": "front", "existing": {}, "gives": ["east", "back", "red_west", "se", "red_ne", "red_nw", "tall_sw"]},
    # one facing again: the old one is kept, the notes and the project's camera reach the prompt
    {"name": "reroll_e", "profile": "side48", "args": {"only": ["E"], "seed": 5},
     "inputs": {"asset_type": "creature", "style": "painted", "facing_notes": {"*": "The shield stays on the left arm.", "E": " A sword hangs at the hip "}},
     "anchor": "front", "existing": {"E": "east", "N": "back", "W": "west"}, "gives": ["east2"], "project": {"style_notes": "Soft light"},
     "provenance": [{"output": "02_facings\\E.png", "slot": "facing_multiref", "values": {"seed": 1}}]},
    # four directions under a raised camera, no mirroring allowed: the red W stays and is warned about; the anchor is lopsided
    {"name": "four_topdown", "profile": "top4", "args": {"seed": 3}, "inputs": {"asset_type": "character"},
     "anchor": "front_bag", "existing": {}, "gives": ["east", "back", "red_west"]},
    # diagonals from several pictures, a prompt a person edited, and the 8-directions-from-above warning
    {"name": "multi", "profile": "iso32", "args": {"only": ["NE", "SE"], "seed": 11, "diagonals": "multi"},
     "inputs": {"asset_type": "prop", "prompt_overrides": {"02_facings/SE.png": "My own words for this view."}},
     "anchor": "front", "existing": {"E": "east", "N": "back", "W": "west"}, "gives": ["se", "ne"]},
]
REFUSALS = [
    {"name": "anchor_not_approved", "args": {}, "stages": {"anchor": {"status": "review"}}, "existing": {}},
    {"name": "anchor_not_run", "args": {}, "stages": {}, "existing": {}},
    {"name": "diagonal_without_its_cardinal", "args": {"only": ["NE"]}, "stages": {"anchor": {"status": "approved"}}, "existing": {"E": "east"}},
]


def set_up(tmp: Path, case: dict, keep: Path | None) -> Path:
    base = tmp / case["name"]
    root = base / "made_up" / "j1"
    (root / "01_anchor").mkdir(parents=True)
    if case.get("project"):
        (base / "project.json").write_text(json.dumps({"camera": case["project"]}), encoding="utf-8")
    meta = {"character": "made_up", "job_id": "j1", "inputs": {**case.get("inputs", {}), "profile": case.get("profile")},
            "stages": case.get("stages", {"anchor": {"status": "approved", "time": "2026-01-01T00:00:00"}}), "provenance": case.get("provenance", [])}
    (root / "job.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
    Image.fromarray(flat(case.get("anchor", "front"))).save(root / "01_anchor" / "anchor.png")
    for f, pic in case["existing"].items():
        (root / "02_facings").mkdir(exist_ok=True)
        Image.fromarray(flat(pic)).save(root / "02_facings" / f"{f}.png")
    if keep is not None:
        shutil.copytree(root, keep / "start")
        if (base / "project.json").exists():
            shutil.copyfile(base / "project.json", keep / "project.json")
    return root


def masked(meta: dict, root: Path) -> dict:
    for stage in meta["stages"].values():
        if stage.get("time", "").startswith("2026-01-01") is False and "time" in stage:
            stage["time"] = "TIME"
    for p in meta["provenance"]:
        refs = (p.get("values") or {}).get("ref_images")
        if refs:
            p["values"]["ref_images"] = [Path(r).relative_to(root).as_posix() for r in refs]
    return meta


def stage_cases(tmp: Path) -> list:
    out = []
    for case in STAGE_CASES:
        keep = OUT / "facings" / case["name"]
        shutil.rmtree(keep, ignore_errors=True)
        keep.mkdir(parents=True)
        root = set_up(tmp, case, keep)
        client = StandIn(root, case["gives"])
        a = case["args"]
        report = generate.facings(Job.open(root), resolve(case["profile"]), client, only=a.get("only"), seed=a.get("seed"),
                                  diagonals=a.get("diagonals", "nearest"))
        assert len(client.calls) == len(case["gives"]), case["name"]
        folder = root / "02_facings"
        (keep / "after").mkdir()
        for p in folder.glob("*.png"):
            if p.name != "facings_sheet.png":
                shutil.copyfile(p, keep / "after" / p.name)
        for i, name in enumerate(case["gives"], start=1):
            Image.fromarray(PICS[name]).save(keep / f"gen_{i}.png")
        index = folder / "takes" / "index.json"
        takes = json.loads(index.read_text()) if index.exists() else []
        for t in takes:
            t["take"] = t["kept"] = "STAMP"
            if (t.get("values") or {}).get("ref_images"):          # no folder of this machine in the golden file
                t["values"]["ref_images"] = [Path(r).relative_to(root).as_posix() for r in t["values"]["ref_images"]]
        assert not list(folder.glob(".*_tmp"))
        assert json.loads((folder / "facings_report.json").read_text()) == json.loads(json.dumps(report))
        out.append({**case, "sent": client.calls, "report": report, "after": masked(Job.open(root).read_meta(), root), "takes": takes,
                    "left_in_02_facings": sorted(p.name for p in folder.iterdir() if p.name != "facings_sheet.png")})
    return out


def refusals(tmp: Path) -> list:
    out = []
    for case in REFUSALS:
        keep = OUT / "facings" / case["name"]
        shutil.rmtree(keep, ignore_errors=True)
        keep.mkdir(parents=True)
        root = set_up(tmp, case, keep)
        try:
            generate.facings(Job.open(root), resolve(None), StandIn(root, []), only=case["args"].get("only"))
            raise AssertionError(case["name"])
        except RuntimeError as e:
            out.append({**case, "error": str(e), "meta_unchanged": Job.open(root).read_meta() == json.loads((keep / "start" / "job.json").read_text())})
    return out


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        profiles = tmp / "home" / "profiles"
        profiles.mkdir(parents=True)
        for name, fields in PROFILES.items():
            (profiles / f"{name}.json").write_text(json.dumps(fields), encoding="utf-8")
        os.environ["SPRITEWAFFLE_HOME"] = str(tmp / "home")

        prompts = []
        for style in styles.STYLES:
            styles.use(style)
            for raised in (False, True):
                for target in builder.CARDINALS[1:] + builder.DIAGONALS:
                    for mode in ("nearest", "multi"):
                        if target in builder.DIAGONALS and mode == "nearest":
                            first, refs = builder.DIAGONAL_NEAREST[target], []
                        else:
                            first, refs = "S", list(builder.DIAGONAL_REFS.get(target, ()))
                        for note in ("", " The quiver is visible on the back. "):
                            prompts.append({"style": style, "raised": raised, "target": target, "first": first, "refs": refs, "note": note,
                                            "prompt": builder.facing(target, refs, first, note, raised=raised)})
        styles.use("pixel")

        (OUT / "facings" / "pics").mkdir(parents=True, exist_ok=True)
        keyed = {}
        for name, pic in PICS.items():
            Image.fromarray(pic).save(OUT / "facings" / "pics" / f"{name}.png")
            keyed[name] = chroma.key(pic)
        names = list(PICS)
        measures = {"asymmetry": {n: layout.asymmetry(keyed[n]) for n in names},
                    "pairs": [{"a": a, "b": b, "drift": generate.drift(keyed[a], keyed[b]), "turned": round(generate.turned_from(keyed[a], keyed[b]), 1),
                               "turned_exact": generate.turned_from(keyed[a], keyed[b])}
                              for a in names for b in names]}
        empty = np.zeros((8, 8, 4), np.uint8)
        measures["empty"] = {"drift_from_empty": generate.drift(empty, keyed["front"]), "drift_to_empty": generate.drift(keyed["front"], empty),
                             "turned": generate.turned_from(empty, keyed["front"]), "asymmetry": layout.asymmetry(empty)}

        out = {"profiles": PROFILES, "prompts": prompts, "measures": measures, "stages": stage_cases(tmp), "refusals": refusals(tmp)}
    (OUT / "facings.json").write_text(json.dumps(out, indent=1), encoding="utf-8", newline="\n")
    print("wrote", OUT / "facings.json", len(prompts), "prompts,", len(measures["pairs"]), "pairs,", len(out["stages"]), "stage runs")
    for s in out["stages"]:
        print(s["name"], [c["values"]["ref_images"] for c in s["sent"]], json.dumps(s["report"])[:700])
    for r in out["refusals"]:
        print(r["name"], "|", r["error"], "|", r["meta_unchanged"])
