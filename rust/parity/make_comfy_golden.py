"""Write the golden file for the Rust template code (crates/sw-comfy/src/templates.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_comfy_golden.py
Uses the real templates in templates/ (they are in the repo) and made-up values. Recorded from
spritewaffle/comfy/templates.py: what `inject` returns, what it refuses, what `validate` says about broken
maps, the H3 frame grid and each template's node classes.
"""
import copy
import json
from pathlib import Path

from spritewaffle.comfy import templates

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-comfy" / "tests" / "golden" / "templates.json"
INJECTS = [
    ["anchor_still", {"prompt": "a made-up guard", "seed": 7}],
    ["anchor_still", {"prompt": "café \"quoted\"", "seed": 2147483647, "steps": 4}],
    ["anchor_still", {"prompt": "kept", "seed": None}],
    ["facing_multiref", {"prompt": "p", "ref_images": ["a.png"], "seed": 1}],
    ["facing_multiref", {"prompt": "p", "ref_images": ["a.png", "b.png"], "seed": 1}],
    ["facing_multiref", {"prompt": "p", "ref_images": ["a.png", "b.png", "c.png"], "seed": 1}],
    ["facing_multiref", {"prompt": "p", "ref_images": [], "seed": 1}],
    ["facing_multiref", {"prompt": "p", "ref_images": ["a", "b", "c", "d", "e", "f", "g"], "seed": 1}],
    ["h3_action_fl2va", {"prompt": "p", "first_frame": "f.png", "last_frame": "l.png", "frames": 48, "seed": 3}],
    ["h3_action_i2v", {"prompt": "p", "first_frame": "f.png", "frames": 30, "seed": 3}],
    ["h3_tara_transfer", {"prompt": "p", "first_frame": "f.png", "ref_video": "m.mp4", "frames": 60, "seed": 3}],
    ["transition_pose", {"prompt": "p", "ref_images": ["a.png"], "seed": 5}],
    ["anchor_still", {"prompt": "p", "width": 512}],
    ["depth_map", {"first_frame": "f.png"}],
]


def tried(call):
    try:
        return {"ok": call()}
    except (KeyError, ValueError) as e:
        return {"error": e.args[0] if isinstance(e, KeyError) else str(e)}


if __name__ == "__main__":
    slots = sorted(p.name[:-9] for p in templates.paths.templates().glob("*.map.json") if (p.parent / (p.name[:-9] + ".json")).exists())
    out = {"snap": {str(n): templates.snap_h3_frames(n) for n in list(range(0, 80)) + [120, 121, 240]}, "slots": {}, "injects": [], "broken": []}
    for slot in slots:
        wf, mp = templates.load(slot)
        out["slots"][slot] = {"class_types": sorted(templates.class_types(wf)), "output_node": str(mp["output_node"])}
    for slot, values in INJECTS:
        wf, mp = templates.load(slot)
        out["injects"].append({"slot": slot, "values": values, **tried(lambda: templates.inject(wf, mp, values))})
    wf, mp = templates.load("anchor_still")
    for name, change in (("slot", lambda m: m.update(slot="nope")), ("param", lambda m: m["params"].update(colour={"node": "43", "input": "value"})),
                         ("node", lambda m: m["params"].update(seed={"node": "999", "input": "seed"})),
                         ("input", lambda m: m["params"].update(seed={"node": "34", "input": "nope"})),
                         ("output", lambda m: m.update(output_node="999")), ("no_output", lambda m: m.update(output_node=None))):
        broken = copy.deepcopy(mp)
        change(broken)
        out["broken"].append({"name": name, "map": broken, "errors": templates.validate(wf, broken)})
    OUT.write_text(json.dumps(out, indent=1), encoding="utf-8", newline="\n")
    print("wrote", OUT, len(out["injects"]), "injects;", sum("error" in i for i in out["injects"]), "refused")
