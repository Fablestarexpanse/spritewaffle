"""Write the golden file for the Rust job view (crates/sw-job/src/view.rs).

Run from the repo root:  .venv\\Scripts\\python rust/parity/make_view_golden.py
One made-up job with every clip shape, read by the real Python job page route; and profile cases read by
core/profile.py. The Rust tests rebuild the same folders and must give the same. No real job data.
"""
import json
import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import profile
from spritewaffle.ui.server import create_app

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-job" / "tests" / "golden" / "view.json"
V1 = {"processing": {"version": 1}, "sets": {"12": {}}}
FRAMES12 = [f"12f/frames/{i:03d}.png" for i in range(3)]
FRAMES24 = [f"24f/frames/{i:03d}.png" for i in range(5)]
FILES = {
    "01_anchor/anchor.png": None,
    "02_facings/S.png": None, "02_facings/E.png": None, "02_facings/W.png": None,
    "02_facings/facings_report.json": {"mirrored": {"W": "E"}, "warnings": [],
                                       "facings": {"S": {"color": 0.0, "height_ratio": 1.0}, "E": {"color": 0.412, "height_ratio": 0.97}}},
    # a raw render only
    "03_actions/S/idle/raw.mp4": b"",
    # finished frames only, with per-frame maps and a stray file next to them
    **{f"04_pixel/E/walk/{f}": None for f in FRAMES12 + FRAMES24},
    "04_pixel/E/walk/12f/frames/000_depth.png": None, "04_pixel/E/walk/12f/frames/000_normal.png": None,
    "04_pixel/E/walk/12f/frames/notes.txt": b"x", "04_pixel/E/walk/12f/frames/0000.png": None,
    # tracked processing that kept only the 12-frame set: the 24f folder is stale and must not show
    "03_actions/S/walk/raw.mp4": b"",
    **{f"04_pixel/S/walk/{f}": None for f in FRAMES12 + FRAMES24},
    "04_pixel/S/walk/pixel_report.json": V1,
    # an unfinished processing run counts as untracked: both sets show
    **{f"04_pixel/N/run/{f}": None for f in FRAMES12 + FRAMES24},
    "04_pixel/N/run/pixel_report.json": {"processing": {"version": 1, "incomplete": True}, "sets": {"12": {}}},
    # a report that is not JSON, and one from before tracking
    **{f"04_pixel/SE/attack/{f}": None for f in FRAMES12},
    "04_pixel/SE/attack/pixel_report.json": b"not json",
    **{f"04_pixel/W/walk/{f}": None for f in FRAMES24},
    "04_pixel/W/walk/pixel_report.json": {"grid": {"size": 7}},
    # a tracked run with an odd set name and an empty frames folder
    "04_pixel/NE/jump/pixel_report.json": {"processing": {"version": 1}, "sets": {"12": {}, "24": {}, "x": {}}},
    "04_pixel/NE/jump/12f/frames/readme.txt": b"x",
    "04_pixel/loose_file.txt": b"x",
}
STAGES = {"anchor": "approved", "facings": "review", "action:S/idle": "review", "action:E/walk": "approved",
          "qa:E/walk": "pass", "qa:S/walk": "warn", "action:S/walk": "failed"}
PROFILES = {"saved": {"name": "saved", "fps_per_action": {"idle": 6, "walk": 10, "swim": 20}},
            "std-32": {"name": "std-32", "cell_size": 48, "sprite_height_px": 32, "fps_per_action": {"walk": 9}},
            "plain": {"name": "plain"}}
FPS_CASES = [(p, a) for p in (None, "", "default", "std-16", "std-32", "saved", "plain", "missing")
             for a in ("idle", "walk", "run", "attack", "swim", "jump")]


def main() -> None:
    picture = Image.new("RGB", (32, 32), "#00ff00")
    picture.paste("#804020", (12, 8, 20, 28))
    with tempfile.TemporaryDirectory() as tmp:
        base, profiles = Path(tmp) / "jobs", Path(tmp) / "profiles"
        root = base / "hero" / "v1"
        meta = {"character": "hero", "job_id": "v1", "inputs": {"asset_type": "character"},
                "stages": {k: {"status": v} for k, v in STAGES.items()}, "provenance": []}
        root.mkdir(parents=True)
        (root / "job.json").write_text(json.dumps(meta), encoding="utf-8")
        files = {}
        for rel, content in FILES.items():
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            if content is None:
                picture.save(path)
                files[rel] = ""
            elif isinstance(content, bytes):
                path.write_bytes(content)
                files[rel] = content.decode()
            else:
                path.write_text(json.dumps(content), encoding="utf-8")
                files[rel] = json.dumps(content)
        with TestClient(create_app(base, worker=False)) as client:
            page = client.get("/api/jobs/hero/v1").json()
        name = lambda url: url.split("?")[0].rsplit("/", 1)[1]
        view = {"anchor": page["anchor"] is not None,
                "facings": [{"facing": f["facing"], "has": f["image"] is not None, "mirrored": f["mirrored"], "drift": f["drift"]} for f in page["facings"]],
                "clips": [{"facing": a["facing"], "action": a["action"], "status": a["status"], "has_clip": a["has_clip"],
                           "sets": {n: {"has_frames": s["has_frames"], **({"frames": [name(u) for u in s["frames"]]} if n == "12f" else {})}
                                    for n, s in a["sets"].items()}} for a in page["actions"]]}

        profiles.mkdir()
        for n, body in PROFILES.items():
            (profiles / f"{n}.json").write_text(json.dumps(body), encoding="utf-8")
        fps = []
        for p, action in FPS_CASES:
            try:
                fps.append({"profile": p, "action": action, "fps": profile.resolve(p, profiles).fps(action)})
            except FileNotFoundError as error:
                fps.append({"profile": p, "action": action, "error": str(error).replace(str(profiles), "$PROFILES")})
    OUT.write_text(json.dumps({"meta": meta, "files": files, "view": view, "profiles": PROFILES, "fps": fps}, indent=1) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"{OUT}: {len(view['clips'])} clips, {len(fps)} fps cases")


if __name__ == "__main__":
    main()
