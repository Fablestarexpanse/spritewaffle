"""QA report for one exported animation: metrics, errors, warnings, re-roll suggestion."""
from __future__ import annotations

import re

import json
from dataclasses import asdict, dataclass
from pathlib import Path

import numpy as np

from ..core import fsutil


@dataclass
class Thresholds:
    pop_ratio: float = 3.0          # adjacent diff > pop_ratio * median adjacent diff -> motion pop
    pop_min: float = 0.15           # ...and above this absolute 1-IoU
    dup_eps: float = 0.0            # identical frames (exact pixel equality) count as duplicates
    max_duplicates: int = 1
    size_cv: float = 0.12           # coefficient of variation of bbox height
    stray_px: int = 3               # isolated opaque pixels allowed per frame
    loop_seam: float = 0.35         # 1-IoU last->first, relative check below
    loop_seam_ratio: float = 2.5    # seam diff vs median adjacent diff


def _bbox(a: np.ndarray):
    ys, xs = np.where(a)
    if not len(ys):
        return None
    return [int(xs.min()), int(ys.min()), int(xs.max() - xs.min() + 1), int(ys.max() - ys.min() + 1)]


def _iou_dist(a, b) -> float:
    u = (a | b).sum()
    return 0.0 if u == 0 else float(1 - (a & b).sum() / u)


def _stray(a: np.ndarray) -> int:
    p = np.pad(a, 1)
    nb = p[:-2, 1:-1] | p[2:, 1:-1] | p[1:-1, :-2] | p[1:-1, 2:]
    return int((a & ~nb).sum())


def _abrupt_seam(distance: float, median_step: float, t: Thresholds) -> bool:
    return distance > t.loop_seam and distance > t.loop_seam_ratio * max(median_step, 1e-6)


def run(cells: np.ndarray, placements: list[dict], layout_mode: str, palette_size: int,
        loop: bool, t: Thresholds = Thresholds(), *, playback_range: list[int] | None = None,
        named_tags: list[dict] | None = None) -> dict:
    n, h, w = cells.shape[:3]
    alpha = cells[..., 3] > 0
    errors, warnings, reroll = [], [], set()

    bboxes = [_bbox(a) for a in alpha]
    if any(b is None for b in bboxes):
        errors.append(f"empty frames: {[i for i, b in enumerate(bboxes) if b is None]}")
        reroll.add("select")

    adj = [_iou_dist(alpha[i], alpha[i + 1]) for i in range(n - 1)]
    med = float(np.median(adj)) if adj else 0.0
    pops = [i for i, d in enumerate(adj) if d > t.pop_min and d > t.pop_ratio * max(med, 1e-6)]
    if pops:
        warnings.append(f"motion pops between frames {[(i, i + 1) for i in pops]}")
        reroll.add("select")

    dups = [i for i in range(n - 1) if np.array_equal(cells[i], cells[i + 1])]
    if len(dups) > t.max_duplicates:
        warnings.append(f"{len(dups)} consecutive duplicate frames {dups}")
        reroll.add("select")

    edge = [i for i, a in enumerate(alpha) if a[0].any() or a[-1].any() or a[:, 0].any() or a[:, -1].any()]
    if edge:
        errors.append(f"sprite touches cell border in frames {edge}")
        reroll.add("layout/profile cell_size")

    heights = np.array([b[3] for b in bboxes if b])
    cv = float(heights.std() / heights.mean()) if len(heights) else 0.0
    if cv > t.size_cv:
        warnings.append(f"sprite height varies (CV {cv:.2f})")
        reroll.add("action video")

    colors = {tuple(c) for c in cells[alpha][:, :3].tolist()} if alpha.any() else set()
    if len(colors) > palette_size:
        errors.append(f"{len(colors)} colours used > palette {palette_size}")
        reroll.add("pixelize")

    stray = [_stray(a) for a in alpha]
    if max(stray, default=0) > t.stray_px:
        warnings.append(f"stray pixels per frame up to {max(stray)}")
        reroll.add("pixelize")

    if layout_mode == "preserve-canvas":
        if any(p != placements[0] for p in placements):
            errors.append("preserve-canvas placements differ between frames (fake camera motion)")
            reroll.add("layout")

    start, end = playback_range if playback_range is not None else (0, n - 1)
    seam = _iou_dist(alpha[end], alpha[start]) if end > start else 0.0
    loop_med = med
    if playback_range is not None:
        loop_med = float(np.median(adj[start:end])) if end > start else 0.0
    if loop and _abrupt_seam(seam, loop_med, t):
        warnings.append(f"loop seam {seam:.2f} vs median step {loop_med:.2f}")
        reroll.add("select (loop point)")
    tag_seams = []
    for tag in named_tags or []:
        first, last = tag["start"], tag["end"]
        if not tag["loop"] or first == last:
            continue
        distance = _iou_dist(alpha[last], alpha[first])
        step = float(np.median(adj[first:last]))
        warn = _abrupt_seam(distance, step, t)
        if warn:
            warnings.append(f"Animation tag {tag['name']!r} loop seam {distance:.2f} vs median step {step:.2f}")
            reroll.add("adjust animation tag endpoints")
        tag_seams.append({"name": tag["name"], "start": first, "end": last, "loop_seam_diff": round(distance, 4), "warning": warn})

    return {
        "status": "fail" if errors else "pass",
        "errors": errors, "warnings": warnings, "reroll": sorted(reroll),
        "frame_count": n, "cell_size": [w, h], "sheet_size": [w * n, h],
        "layout": layout_mode, "placements": placements,
        "placements_identical": all(p == placements[0] for p in placements),
        "bbox_per_frame": bboxes, "adjacent_silhouette_diff": [round(d, 4) for d in adj],
        "duplicate_frames": dups, "motion_pops": pops, "edge_contact_frames": edge,
        "height_cv": round(cv, 4), "palette_used": len(colors), "palette_size": palette_size,
        "stray_pixels": stray, "loop": loop, "loop_seam_diff": round(seam, 4),
        **({"playback_range": playback_range} if playback_range is not None else {}),
        **({"tag_seams": tag_seams} if tag_seams else {}),
        "thresholds": asdict(t),
    }


def review(report: dict) -> dict:
    """Summarize saved QA without rerunning it. Frame indices are zero-based."""
    status = report.get("status", "review")
    errors = report.get("errors", [])
    warnings = report.get("warnings", [])
    classification = "fail" if errors or status == "fail" else "warn" if warnings else status
    count = report.get("frame_count", 0)
    thresholds = report.get("thresholds") or {}
    frames: dict[int, list[dict]] = {}

    def add(index: int, code: str, severity: str, message: str) -> None:
        if 0 <= index < count:
            frames.setdefault(index, []).append({"code": code, "severity": severity, "message": message})

    for index, box in enumerate(report.get("bbox_per_frame", [])):
        if box is None:
            add(index, "empty", "fail", "No visible pixels.")
    for index in report.get("edge_contact_frames", []):
        add(index, "border", "fail", "Sprite touches the cell border.")
    for index in report.get("motion_pops", []):
        add(index, "motion-pop", "warn", f"Abrupt silhouette change to frame {index + 1:03d}.")
        add(index + 1, "motion-pop", "warn", f"Abrupt silhouette change from frame {index:03d}.")
    duplicates = report.get("duplicate_frames", [])
    if len(duplicates) > thresholds.get("max_duplicates", Thresholds.max_duplicates):
        for index in duplicates:
            add(index + 1, "duplicate", "warn", f"Repeats frame {index:03d}.")
    for index, pixels in enumerate(report.get("stray_pixels", [])):
        if pixels > thresholds.get("stray_px", Thresholds.stray_px):
            add(index, "stray", "warn", f"{pixels} isolated opaque pixels.")
    if report.get("layout") == "preserve-canvas" and report.get("placements_identical") is False:
        placements = report.get("placements") or []
        for index, placement in enumerate(placements):
            if placement != placements[0]:
                add(index, "placement", "fail", "Placement differs from frame 000.")
    if any(message.startswith("loop seam ") for message in warnings):
        if bounds := report.get("playback_range"):
            start, end = bounds
            add(start, "loop-seam", "warn", "Abrupt transition from the end of the playback range.")
            add(end, "loop-seam", "warn", "Abrupt transition to the start of the playback range.")
        else:
            add(0, "loop-seam", "warn", "Abrupt transition from the last frame.")
            add(count - 1, "loop-seam", "warn", "Abrupt transition to the first frame.")
    for seam in report.get("tag_seams", []):
        if seam["warning"]:
            message = f"Abrupt transition across the endpoints of animation tag {seam['name']!r}."
            add(seam["start"], "tag-loop-seam", "warn", message)
            add(seam["end"], "tag-loop-seam", "warn", message)
    names = report.get("frame_files") or []
    order = report.get("timeline_order") or []
    findings = []
    for index in sorted(frames):
        name = names[index] if isinstance(names, list) and index < len(names) else None
        findings.append({"frame": index, "file": name if isinstance(name, str) else f"{index:03d}.png",
                         **({"frame_id": order[index]} if index < len(order) else {}),
                         "issues": frames[index]})
    return {"status": status, "classification": classification, "errors": errors, "warnings": warnings,
            "reroll": report.get("reroll", []), "frame_findings": findings,
            "summary": [plain(m) for m in errors + warnings]}


def _frames(text: str) -> str:
    nums = re.findall(r"\d+", text)
    return ", ".join(nums[:8]) + ("…" if len(nums) > 8 else "")


def plain(message: str) -> str:
    """A saved QA message as a sentence a person can act on (frame numbers zero-based, as in the
    timeline). Stored reports keep their original wording; this is for display."""
    m = message.strip()
    if g := re.match(r"motion pops between frames (\[.*\])", m):
        pairs = re.findall(r"\((\d+), (\d+)\)", g.group(1))
        return ("The silhouette jumps between frames " + ", ".join(f"{a}-{b}" for a, b in pairs[:6])
                + ": pick other frames (Edit timeline) or re-render the clip.")
    if g := re.match(r"(\d+) consecutive duplicate frames", m):
        return f"{g.group(1)} frames repeat the frame before them: the motion stalls there."
    if g := re.match(r"empty frames: (.*)", m):
        return f"Frames {_frames(g.group(1))} are empty."
    if g := re.match(r"sprite touches cell border in frames (.*)", m):
        return (f"The sprite touches the cell edge in frames {_frames(g.group(1))}, so it gets cut off: "
                "use a bigger cell (Profile sizes).")
    if g := re.match(r"sprite height varies \(CV ([\d.]+)\)", m):
        return "The sprite's height changes a lot between frames (it grows or shrinks)."
    if g := re.match(r"(\d+) colours used > palette (\d+)", m):
        return f"Uses {g.group(1)} colours; the palette allows {g.group(2)}."
    if g := re.match(r"stray pixels per frame up to (\d+)", m):
        return f"Up to {g.group(1)} loose stray pixels in a frame."
    if m.startswith("preserve-canvas placements differ"):
        return "Frames are placed differently, so the character seems to slide (fake camera motion)."
    if g := re.match(r"(Animation tag '.*' )?loop seam", m, re.I):
        who = f"In tag {g.group(1).split(' ', 2)[2].strip()}, the" if g.group(1) else "The"
        return f"{who} last frame doesn't lead smoothly back to the first, so the loop visibly jumps."
    return m[0].upper() + m[1:] if m else m


def read(path: Path) -> dict | None:
    try:
        return json.loads(fsutil.read_text(path))
    except FileNotFoundError:
        return None


def write(report: dict, path: str | Path) -> Path:
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    fsutil.write_text(path, json.dumps(report, indent=2))
    return path
