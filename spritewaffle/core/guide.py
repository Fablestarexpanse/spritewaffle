"""The one next step for a character, in plain words (borrowed idea: SpriteCast asks only for what is
missing and moves on; ours keeps every human approval and just says what comes next).

next_step(job, tasks) looks at the job's stages and its queued / running tasks and returns the step, a
sentence for a first-time user, and the action that does it. "approve_and_run" means: the human approves
what they see, and that same click queues the next stage; nothing is ever approved without the click.
A job made with Quick character keeps inputs.guide = {"actions": [...]} (the moves picked at the start).
"""
from __future__ import annotations

from pathlib import Path

from .job import Job

DEFAULT_ACTIONS = ["idle", "walk"]
ORDER = ("anchor", "facings", "animations", "export")


def _busy(tasks: list[dict], job: Job) -> list[dict]:
    root = str(job.root.resolve())
    out = []
    for t in tasks:
        try:
            same = str(Path(t["job"]).resolve()) == root
        except (OSError, KeyError):
            continue
        if same and t.get("status") in ("queued", "running"):
            out.append(t)
    return out


def next_step(job: Job, tasks: list[dict] | None = None) -> dict:
    meta = job.read_meta()
    inputs, stages = meta["inputs"], meta["stages"]
    t = inputs.get("asset_type", "character")
    if t not in ("character", "creature", "animal", "base_body"):
        return {"done": True, "text": ""}
    st = lambda s: (stages.get(s) or {}).get("status")
    busy = _busy(tasks or [], job)
    actions = (inputs.get("guide") or {}).get("actions") or DEFAULT_ACTIONS
    has_anchor = (job.root / "01_anchor" / "anchor.png").exists()

    def step(n, tab, title, text, action):
        return {"step": n, "of": 4, "tab": tab, "title": title, "text": text, "action": action, "done": False}

    if any(b["stage"] == "anchor" for b in busy):
        return step(1, "anchor", "Drawing the starting picture", "The GPU is drawing it; it appears here in about a minute.",
                    {"kind": "wait"})
    if not has_anchor:
        if not inputs.get("description"):
            return step(1, "anchor", "Describe the character",
                        "Write what it looks like (or import a picture), then press Generate anchor.", {"kind": "open"})
        return step(1, "anchor", "Draw the starting picture", "Everything else is drawn from this one picture.",
                    {"kind": "run", "stage": "anchor", "args": {"describe": inputs["description"]}, "label": "Draw it"})
    if st("anchor") != "approved":
        return step(1, "anchor", "Check the starting picture",
                    "If it looks right, approve it and the 8 directions are drawn from it. If not, re-roll it.",
                    {"kind": "approve_and_run", "approve": "anchor", "stage": "facings", "args": {},
                     "label": "Approve and draw 8 directions"})
    if any(b["stage"] in ("facings", "sheet") for b in busy):
        return step(2, "facings", "Drawing the 8 directions", "About a minute or two on the GPU.", {"kind": "wait"})
    if st("facings") != "approved":
        if not (job.root / "02_facings" / "N.png").exists():
            return step(2, "facings", "Draw the 8 directions", "The character seen from every side, from the starting picture.",
                        {"kind": "run", "stage": "facings", "args": {}, "label": "Draw 8 directions"})
        return step(2, "facings", "Check the 8 directions",
                    "Each view should be the same character turned the right way. Re-roll any that are wrong, then approve.",
                    {"kind": "approve_and_run", "approve": "facings", "stage": "animate",
                     "args": {"facings": ["S", "SE", "E", "NE", "N", "NW", "W", "SW"], "actions": actions, "mirror": True},
                     "label": f"Approve and animate ({', '.join(actions)})"})
    anim = [b for b in busy if b["stage"] in ("action", "transfer", "flow", "select", "pixelize", "mirror", "qa", "export")]
    if anim:
        return step(3, "animations", "Animating", f"{len(anim)} steps left in the queue; clips appear as they finish.",
                    {"kind": "wait"})
    clips = list((job.root / "04_pixel").glob("*/*/pixel_report.json"))
    if not clips:
        return step(3, "animations", "Animate it", f"Moves picked: {', '.join(actions)}, in all 8 directions.",
                    {"kind": "run", "stage": "animate",
                     "args": {"facings": ["S", "SE", "E", "NE", "N", "NW", "W", "SW"], "actions": actions, "mirror": True},
                     "label": "Animate"})
    if not (job.root / "06_export" / "character").is_dir():
        return step(4, "export", "Check the clips, then export",
                    "Play each clip (Edit timeline); re-render any that look wrong. Export writes the files for your engine.",
                    {"kind": "export", "label": "Export for my engine"})
    return {"done": True, "step": 4, "of": 4, "tab": "export", "title": "Done",
            "text": "Exported. The folder holds Godot, Phaser, Unity and Aseprite files.", "action": {"kind": "none"}}
