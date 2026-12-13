"""Write the golden file for the Rust action stage (crates/sw-gen, `action`; tests/action_parity.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_action_golden.py
Made-up jobs, made-up clips (H.264, made with ffmpeg) and a stand-in ComfyUI that hands back, call by call, a pose
picture or a clip. Recorded from the real `generate.action`: per case the report or the refusal (and whether the
queue would try again), what was sent to ComfyUI, the job's stages and provenance, and every file the stage left
(pictures by their pixels, clips and takes by their bytes, JSON as data). Job paths are written <JOB>/<BASES>, and
`\\` as `/`, on both sides.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
HOME = tempfile.mkdtemp(prefix="sw-action-home-")
os.environ["SPRITEWAFFLE_HOME"] = HOME            # never Ronan's profiles/
from spritewaffle.core import generate  # noqa: E402
from spritewaffle.core.job import Job  # noqa: E402
from spritewaffle.core.profile import resolve  # noqa: E402
from spritewaffle.core.queue import NO_RETRY  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
from make_pixelize_golden import figure  # noqa: E402
from make_extract_golden import label_boxes, masked_digest  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "crates/sw-gen/tests/golden/action"
OFF_GREEN = (14, 240, 22)


def label(img: Image.Image) -> str:
    img = img.convert("RGBA")
    return hashlib.sha256(f"{img.width}x{img.height}".encode() + img.tobytes()).hexdigest()[:16]


def sha(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()[:16]


def on(colour, im: Image.Image) -> Image.Image:
    """The figure on an off-green background, as a model hands it back."""
    out = Image.new("RGB", im.size, colour)
    mask = Image.fromarray(((__import__("numpy").asarray(im) != (0, 255, 0)).any(-1) * 255).astype("uint8"))
    out.paste(im, mask=mask)
    return out


def clip(path: Path, frames: list[Image.Image]) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        for i, im in enumerate(frames):
            im.save(Path(tmp) / f"{i:03d}.png")
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-framerate", "24", "-i", str(Path(tmp) / "%03d.png"),
                        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", str(path)], check=True)


def make_gives(folder: Path) -> None:
    """What the stand-in ComfyUI hands back: two poses, a walking clip, a striking clip, a frozen clip, a still."""
    folder.mkdir(parents=True)
    on(OFF_GREEN, figure(1)).save(folder / "pose.png")
    on((20, 230, 40), figure(2, cape=(40, 90, 170))).save(folder / "pose_cape.png")
    clip(folder / "walk.mp4", [on(OFF_GREEN, figure(t)) for t in range(22)])
    clip(folder / "strike.mp4", [on(OFF_GREEN, figure(t % 3, sword=4 + 2 * (t % 5))) for t in range(22)])
    clip(folder / "frozen.mp4", [on(OFF_GREEN, figure(0)) for _ in range(22)])
    on(OFF_GREEN, figure(3)).save(folder / "still.png")


class StandIn:
    def __init__(self, gives_dir: Path, gives: list[str]):
        self.gives_dir, self.gives, self.calls = gives_dir, list(gives), []

    def run_template(self, slot, values, out_dir, base=None, timeout=3600):
        self.calls.append({"slot": slot, "values": {k: str(v) if isinstance(v, Path) else [str(x) for x in v] if isinstance(v, list) else v
                                                    for k, v in values.items()}})
        if len(self.calls) > len(self.gives):
            raise RuntimeError("the stand-in has nothing more to give")
        name = self.gives[len(self.calls) - 1]
        out = Path(out_dir)
        out.mkdir(parents=True, exist_ok=True)
        shutil.copy(self.gives_dir / name, out / name)
        return {"slot": slot, "prompt_id": f"p-{len(self.calls)}", "values": dict(values), "files": [str(out / name)]}


FACINGS = {"S": 0, "E": 1, "N": 2}
WALK_SPEC = {"cyclic": True, "transition": "one foot up", "motion": "walks in place", "sound": "Taps.", "writer": "qwen3vl_4b"}
CASES = [
    # a loop: transition pose first and last
    {"name": "walk_e", "facing": "E", "action": "walk", "args": {"seed": 7}, "gives": ["pose.png", "walk.mp4"]},
    # no transition pose for idle; 1.5 s
    {"name": "idle_s", "facing": "S", "action": "idle", "args": {"seed": 3, "seconds": 1.5}, "gives": ["walk.mp4"]},
    # a one-shot ends on the facing; no seed given
    {"name": "attack_e", "facing": "E", "action": "attack", "args": {}, "gives": ["pose.png", "strike.mp4"]},
    # rule 7: a frozen FL2VA clip is kept aside and drawn again as I2V; the raw clip it replaces is kept as a take
    {"name": "frozen_walk", "facing": "N", "action": "walk", "args": {"seed": 9}, "gives": ["pose.png", "frozen.mp4", "walk.mp4"],
     "old_raw": "strike.mp4"},
    # the person's own new action that changes the character: I2V, their text (with a dash) wins
    {"name": "throw_free", "facing": "E", "action": "throw", "args": {"seed": 4}, "gives": ["pose_cape.png", "strike.mp4"],
     "inputs": {"action_overrides": {"throw": {"motion": "throws the shield — far", "transition": "arm back", "sound": "A whoosh.",
                                               "end": "free", "cyclic": None, "ignored": ""}}}},
    # I2V asked for, a painted job
    {"name": "i2v_painted", "facing": "S", "action": "run", "args": {"seed": 5, "mode": "i2v", "seconds": 2}, "gives": ["pose.png", "walk.mp4"],
     "inputs": {"style": "painted"}},
    # an animal's own preset
    {"name": "animal_pounce", "facing": "E", "action": "pounce", "args": {"seed": 6}, "gives": ["pose.png", "strike.mp4"],
     "inputs": {"asset_type": "animal"}},
    # a cloak fitted over a vest fitted over a base body: the clip is told what the cloak hides
    {"name": "outfit_layers", "facing": "E", "action": "walk", "args": {"seed": 8}, "gives": ["pose_cape.png", "walk.mp4"],
     "inputs": {"item_description": "The long blue cloak featuring a hood, lined in red", "base_job": "<BASES>/vest"}},
    # ... but not when the person wrote the action's text
    {"name": "outfit_edited", "facing": "E", "action": "run", "args": {"seed": 8}, "gives": ["pose_cape.png", "walk.mp4"],
     "inputs": {"item_description": "The long blue cloak", "base_job": "<BASES>/vest",
                "action_overrides": {"run": {"motion": "runs with the cloak flying"}}}},
    # the AI writer's spec, cached on the job
    {"name": "cached_ai", "facing": "S", "action": "walk", "args": {"seed": 2}, "gives": ["pose.png", "walk.mp4"],
     "inputs": {"prompt_writer": "ai", "action_specs": {"walk": WALK_SPEC}}},
    # refusals
    {"name": "facings_in_review", "facing": "E", "action": "walk", "args": {}, "gives": [], "stages": {"facings": {"status": "review"}}},
    {"name": "facings_not_run", "facing": "E", "action": "walk", "args": {}, "gives": [], "stages": {}},
    {"name": "unknown_action", "facing": "E", "action": "dance", "args": {}, "gives": []},
    {"name": "edited_without_transition", "facing": "E", "action": "dance", "args": {}, "gives": [],
     "inputs": {"action_overrides": {"dance": {"motion": "spins"}}}},
    {"name": "facing_missing", "facing": "W", "action": "walk", "args": {}, "gives": []},
    {"name": "unknown_style", "facing": "E", "action": "walk", "args": {}, "gives": [], "inputs": {"style": "oil"}},
    {"name": "no_video", "facing": "E", "action": "walk", "args": {"seed": 1}, "gives": ["pose.png", "still.png"]},
    {"name": "cached_without_cyclic", "facing": "E", "action": "walk", "args": {"seed": 1}, "gives": ["pose.png"],
     "inputs": {"prompt_writer": "ai", "action_specs": {"walk": {k: v for k, v in WALK_SPEC.items() if k != "cyclic"}}}},
]
BASES = {"vest": {"item_description": "a brown leather armor vest withstanding rain with brass buckles", "base_job": "<BASES>/body"},
         "body": {"asset_type": "base_body"}}


def job_meta(inputs: dict, stages: dict) -> dict:
    return {"character": "made_up", "job_id": "j1", "inputs": {"asset_type": "character", "description": "a walker", **inputs},
            "stages": stages, "provenance": []}


def build(case: dict, folder: Path) -> None:
    """The job before the stage, as files the Rust side copies."""
    root = folder / "made_up" / "j1"
    (root / "02_facings").mkdir(parents=True)
    for f, t in FACINGS.items():
        figure(t).save(root / "02_facings" / f"{f}.png")
    stages = case.get("stages", {"facings": {"status": "approved", "time": "2026-01-01T00:00:00"}})
    (root / "job.json").write_text(json.dumps(job_meta(case.get("inputs", {}), stages), indent=2), encoding="utf-8")
    if case.get("old_raw"):
        d = root / "03_actions" / case["facing"] / case["action"]
        d.mkdir(parents=True)
        shutil.copy(OUT / "gives" / case["old_raw"], d / "raw.mp4")


def files(d: Path) -> dict:
    out = {}
    for p in sorted(d.rglob("*")):
        # a failed render's download folder: Python leaves it, Rust clears it (as its still runner does)
        if not p.is_file() or any(x.startswith(".") and x.endswith("_tmp") for x in p.relative_to(d).parts):
            continue
        rel = p.relative_to(d).as_posix()
        if p.parent.name == "takes":
            out["takes/" + ("index.json" if p.name == "index.json" else f"take:{sha(p)}")] = \
                [{k: ("STAMP" if k in ("take", "kept") else v) for k, v in t.items()} for t in json.loads(p.read_text())] if p.name == "index.json" else "clip"
        elif p.name == "contact_sheet.png":      # its frame numbers are drawn in Pillow's font: blacked out
            out[rel] = "sheet " + masked_digest(p, label_boxes(len(list((d / "extracted").glob("*.png")))))
        elif p.suffix == ".png":
            out[rel] = label(Image.open(p))
        elif p.suffix == ".json":
            out[rel] = json.loads(p.read_text(encoding="utf-8"))
        else:
            out[rel] = sha(p)
    return out


def normal(v, root: Path, bases: Path):
    raw = json.dumps(v)
    for base, name in ((root, "<JOB>"), (bases, "<BASES>")):
        for k in (str(base).replace("\\", "\\\\"), str(base), base.as_posix()):     # as in a repr, plain, with /
            raw = raw.replace(json.dumps(k)[1:-1], name)
    return json.loads(raw.replace("\\\\", "/"))


def run(case: dict, tmp: Path) -> dict:
    folder = tmp / case["name"]
    shutil.copytree(OUT / "cases" / case["name"], folder)
    bases = tmp / "bases"
    root = folder / "made_up" / "j1"
    for meta in [root / "job.json", *bases.rglob("job.json")]:
        meta.write_text(meta.read_text(encoding="utf-8").replace("<BASES>", bases.as_posix()), encoding="utf-8")
    client = StandIn(OUT / "gives", case["gives"])
    a = case["args"]
    try:
        out = generate.action(Job.open(root), resolve(None), case["facing"], case["action"], client,
                              seconds=a.get("seconds", 2.0), mode=a.get("mode", "fl2va"), seed=a.get("seed"))
    except Exception as e:  # noqa: BLE001 - every refusal is part of the golden
        out = {"error": str(e), "retry": not isinstance(e, NO_RETRY)}
    meta = json.loads((root / "job.json").read_text(encoding="utf-8"))
    for s in meta["stages"].values():
        if s.get("time") != "2026-01-01T00:00:00":
            s["time"] = "TIME"
    calls = client.calls
    if "seed" not in a:
        for c in calls:
            c["values"]["seed"] = "SEED"
        for p in meta["provenance"]:
            if "seed" in p.get("values", {}):
                p["values"]["seed"] = "SEED"
    d = root / "03_actions" / case["facing"] / case["action"]
    result = {"out": out, "calls": calls, "stages": meta["stages"], "provenance": meta["provenance"],
              "inputs": meta["inputs"], "files": files(d) if d.exists() else None}
    return normal(result, root, bases)


def main() -> None:
    shutil.rmtree(OUT, ignore_errors=True)
    make_gives(OUT / "gives")
    for name, inputs in BASES.items():
        b = OUT / "bases" / name
        b.mkdir(parents=True)
        (b / "job.json").write_text(json.dumps(job_meta(inputs, {}), indent=2), encoding="utf-8")
    golden = []
    for case in CASES:
        build(case, OUT / "cases" / case["name"])
        with tempfile.TemporaryDirectory() as tmp:
            shutil.copytree(OUT / "bases", Path(tmp) / "bases")
            result = run(case, Path(tmp))
        golden.append({**case, "result": result})
        print(case["name"], "->", result["out"].get("error") or f"{result['out'].get('mode_used')} {len(result['files'] or {})} files")
    (OUT / "action.json").write_text(json.dumps(golden, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()
