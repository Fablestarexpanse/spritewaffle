"""Write the golden files for the Rust anchor stage (crates/sw-gen).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_gen_golden.py
Made-up jobs and a made-up "generated" picture; no ComfyUI. Recorded from the real Python code:
  1. prompts: `builder.anchor` / `builder.item_anchor` for every asset type, projection and style.
  2. camera: `camera.prompt_sentence` and `camera.snapshot` for jobs with and without a project or asset camera.
  3. the whole stage: `generate.anchor` with a stand-in client that hands back a fixed picture. For each
     case: job.json before and after (clock values replaced), the takes index, and the anchor picture.
"""
import json
import shutil
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

from spritewaffle.core import camera, generate
from spritewaffle.core.job import Job
from spritewaffle.core.profile import GameProfile, resolve
from spritewaffle.prompts import builder, styles

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-gen" / "tests" / "golden"
PROFILES = {
    "side48": {"name": "side48"},
    "top104": {"name": "top104", "projection": "topdown_34", "cell_size": 128, "sprite_height_px": 104, "light_dir": "top_right"},
    "iso32": {"name": "iso32", "projection": "iso_2to1", "cell_size": 48, "sprite_height_px": 32, "light_dir": "front"},
}
CAMERAS = [
    {"name": "none", "profile": "side48", "project": None, "asset": None},
    {"name": "project_same", "profile": "top104", "project": {"camera_elevation_degrees": 45.0}, "asset": None},
    {"name": "project_raised", "profile": "side48", "project": {"camera_elevation_degrees": 37.5, "framing": 0.455, "style_notes": " soft rim light "}, "asset": None},
    {"name": "asset_level", "profile": "top104", "project": {"camera_elevation_degrees": 60}, "asset": {"camera_elevation_degrees": 0, "framing": 0.6, "character_scale": 96}},
    {"name": "asset_only", "profile": "iso32", "project": None, "asset": {"style_notes": "Thick outlines.", "light_yaw": 90, "background_mode": "black"}},
    {"name": "no_profile", "profile": None, "project": {"framing": 0.5}, "asset": None},
    {"name": "missing_profile", "profile": "gone", "project": {"framing": 0.305}, "asset": None},
]


def picture() -> np.ndarray:
    """What "ComfyUI" hands back: a made-up figure on an off-green background, as a model draws it."""
    a = np.zeros((96, 80, 3), np.uint8)
    a[:] = (14, 240, 22)
    a[20:80, 28:52] = (70, 90, 190)
    a[20:80, 28] = a[20:80, 51] = a[20, 28:52] = a[79, 28:52] = (20, 16, 24)
    a[8:20, 32:48] = (224, 172, 140)
    a[30:40, 34:46] = (60, 210, 70)                      # a greenish part: despill everywhere greys it
    a[84:88, 10:14] = (200, 30, 30)                      # a stray island
    return a


class StandIn:
    """In place of ComfyClient: writes the fixed picture where run_template would download to."""
    def __init__(self):
        self.calls = []

    def run_template(self, slot, values, out_dir, base=None, timeout=3600):
        self.calls.append({"slot": slot, "values": dict(values)})
        out = Path(out_dir)
        out.mkdir(parents=True, exist_ok=True)
        Image.fromarray(picture()).save(out / "ComfyUI_00001_.png")
        return {"slot": slot, "prompt_id": "p-1", "values": dict(values), "files": [str(out / "ComfyUI_00001_.png")]}


def masked(meta: dict) -> dict:
    for stage in meta["stages"].values():
        if "time" in stage:
            stage["time"] = "TIME"
    return meta


STAGE_CASES = [
    {"name": "first_anchor", "profile": "side48", "args": {"describe": "a made-up guard.", "asset_type": "character", "seed": 7},
     "inputs": {"asset_type": "character"}, "stages": {}, "old_anchor": False},
    {"name": "reroll_keeps_take", "profile": "top104", "args": {"describe": "a made-up guard", "seed": 9},
     "inputs": {"asset_type": "creature", "description": "old words", "style": "painted", "visual_description": "x", "action_specs": {"walk": {}},
                "project_reference_id": "r1", "project_reference_ids": ["a", "b"], "style_ref": "kept"},
     "stages": {"anchor": {"status": "approved", "time": "2026-01-01T00:00:00"}, "facings": {"status": "approved"}}, "old_anchor": True,
     "project": {"camera_elevation_degrees": 60, "style_notes": "Soft light"}},
    {"name": "item", "profile": "iso32", "args": {"describe": "a made-up iron helmet", "seed": 3},
     "inputs": {"asset_type": "item", "camera": {"framing": 0.5}}, "stages": {}, "old_anchor": False},
    {"name": "edited_prompt", "profile": "side48", "args": {"describe": "a made-up guard", "asset_type": "prop", "seed": 11},
     "inputs": {"asset_type": "character", "prompt_overrides": {"01_anchor/anchor.png": "My own prompt for this picture."}}, "stages": {}, "old_anchor": True,
     "project": {"style_notes": "Soft light"}},
]


def stage_cases(tmp: Path) -> list:
    out = []
    (OUT / "anchors").mkdir(parents=True, exist_ok=True)
    Image.fromarray(picture()).save(OUT / "generated.png")
    for case in STAGE_CASES:
        base = tmp / case["name"]
        root = base / "made_up" / "j1"
        (root / "01_anchor").mkdir(parents=True)
        if case.get("project"):
            (base / "project.json").write_text(json.dumps({"camera": case["project"]}), encoding="utf-8")
        start = {"character": "made_up", "job_id": "j1", "inputs": {**case["inputs"], "profile": case["profile"]}, "stages": case["stages"],
                 "provenance": [{"output": "01_anchor\\anchor.png", "seed": 1, "slot": "anchor_still"}] if case["old_anchor"] else []}
        (root / "job.json").write_text(json.dumps(start, indent=2), encoding="utf-8")
        if case["old_anchor"]:
            (root / "01_anchor" / "anchor.png").write_bytes(b"old anchor")
        job, client = Job.open(root), StandIn()
        a = case["args"]
        dest = generate.anchor(job, resolve(case["profile"]), client, description=a.get("describe"), seed=a.get("seed"), asset_type=a.get("asset_type"))
        shutil.copyfile(dest, OUT / "anchors" / f"{case['name']}.png")
        index = dest.parent / "takes" / "index.json"
        takes = json.loads(index.read_text()) if index.exists() else []
        for t in takes:
            assert (dest.parent / "takes" / t["take"]).read_bytes() == b"old anchor"
            t["take"] = t["kept"] = "STAMP"
        meta = masked(job.read_meta())
        assert not (dest.parent / ".anchor_tmp").exists()
        out.append({**case, "start": start, "sent": client.calls, "after": meta, "takes": takes,
                    "left_in_01_anchor": sorted(p.name for p in dest.parent.iterdir())})
    return out


def refusals(tmp: Path) -> dict:
    out = {}
    root = tmp / "refuse" / "made_up" / "j1"
    root.mkdir(parents=True)
    for name, inputs, args in (("no_description", {}, {}), ("unknown_type", {}, {"describe": "x", "asset_type": "robot"}),
                               ("unknown_style", {"style": "oil"}, {"describe": "x"})):
        (root / "job.json").write_text(json.dumps({"inputs": inputs, "stages": {}, "provenance": []}), encoding="utf-8")
        try:
            generate.anchor(Job.open(root), GameProfile(name="default"), StandIn(), description=args.get("describe"), asset_type=args.get("asset_type"))
        except ValueError as e:
            out[name] = str(e)
    return out


if __name__ == "__main__":
    import os
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        profiles = tmp / "home" / "profiles"
        profiles.mkdir(parents=True)
        for name, fields in PROFILES.items():
            (profiles / f"{name}.json").write_text(json.dumps(fields), encoding="utf-8")
        os.environ["SPRITEWAFFLE_HOME"] = str(tmp / "home")          # profiles are looked up there

        prompts = []
        for style in styles.STYLES:
            styles.use(style)
            for prof in PROFILES:
                p = resolve(prof)
                for asset in builder.ASSET_TYPES:
                    prompts.append({"style": style, "profile": prof, "asset_type": asset, "description": " A made-up thing. ",
                                    "prompt": builder.item_anchor(" A made-up thing. ", p) if asset == "item" else builder.anchor(" A made-up thing. ", p, asset_type=asset)})
        styles.use("pixel")

        cameras = []
        for c in CAMERAS:
            base = tmp / "cam" / c["name"]
            root = base / "made_up" / "j1"
            root.mkdir(parents=True)
            if c["project"] is not None:
                (base / "project.json").write_text(json.dumps({"camera": c["project"]}), encoding="utf-8")
            inputs = {**({"profile": c["profile"]} if c["profile"] else {}), **({"camera": c["asset"]} if c["asset"] else {})}
            (root / "job.json").write_text(json.dumps({"inputs": inputs, "stages": {}, "provenance": []}), encoding="utf-8")
            job = Job.open(root)
            cameras.append({**c, "sentence": camera.prompt_sentence(job), "snapshot": camera.snapshot(job)})

        out = {"profiles": PROFILES, "prompts": prompts, "cameras": cameras, "stages": stage_cases(tmp), "refusals": refusals(tmp)}
    (OUT / "gen.json").write_text(json.dumps(out, indent=1), encoding="utf-8", newline="\n")
    print("wrote", OUT / "gen.json", len(prompts), "prompts,", len(cameras), "cameras,", len(out["stages"]), "stage runs; refusals:", out["refusals"])
