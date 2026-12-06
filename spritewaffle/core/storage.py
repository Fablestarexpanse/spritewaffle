"""Disk use of the jobs folder and the few ways to free it (measured 2026-12-03: 3.3 GB, of which
archive 2.0 GB and hand-made backups 0.5 GB, with no way to delete anything from the app).

Deletes are permanent and limited to three kinds, each checked to stay inside its own folder:
an archived job (jobs/_archive/<character>/<job>), a backup folder (jobs/_backup/<name>), and the
kept takes of one job (<job>/**/takes). Active jobs are never deleted here: archive them first.
"""
from __future__ import annotations

import os
import shutil
from pathlib import Path

from .. import paths
from .job import Job


def _size(path: Path) -> tuple[int, int]:
    """(bytes, files) under path."""
    total = files = 0
    for root, _, names in os.walk(path):
        for n in names:
            try:
                total += os.stat(os.path.join(root, n)).st_size
                files += 1
            except OSError:
                pass
    return total, files


def _takes(job_root: Path) -> list[Path]:
    return [p for p in job_root.rglob("takes") if p.is_dir()]


def usage(base: str | Path | None = None) -> dict:
    """Sizes by area: active jobs, archived jobs, backups, queue, plus kept takes inside jobs."""
    base = Path(base) if base else paths.jobs()
    out = {"base": str(base), "jobs": [], "archived": [], "backups": [], "queue": None, "other": []}
    for char in sorted(p for p in base.iterdir() if p.is_dir()) if base.is_dir() else []:
        if char.name == "_archive":
            for c in sorted(p for p in char.iterdir() if p.is_dir()):
                for j in sorted(p for p in c.iterdir() if (p / "job.json").exists()):
                    b, f = _size(j)
                    out["archived"].append({"id": f"{c.name}/{j.name}", "bytes": b, "files": f})
        elif char.name == "_backup":
            for d in sorted(p for p in char.iterdir() if p.is_dir()):
                b, f = _size(d)
                out["backups"].append({"id": d.name, "bytes": b, "files": f})
        elif char.name == "_queue":
            b, f = _size(char)
            out["queue"] = {"bytes": b, "files": f}
        elif char.name.startswith("_"):
            b, f = _size(char)
            out["other"].append({"id": char.name, "bytes": b, "files": f})
        else:
            for j in sorted(p for p in char.iterdir() if (p / "job.json").exists()):
                b, f = _size(j)
                tb = sum(_size(t)[0] for t in _takes(j))
                out["jobs"].append({"id": f"{char.name}/{j.name}", "bytes": b, "files": f, "takes_bytes": tb})
    for k in ("jobs", "archived", "backups"):
        out[k].sort(key=lambda e: -e["bytes"])
    out["total_bytes"] = sum(e["bytes"] for k in ("jobs", "archived", "backups", "other") for e in out[k]) + \
        ((out["queue"] or {}).get("bytes") or 0)
    return out


def _inside(path: Path, parent: Path) -> Path:
    p, parent = path.resolve(), parent.resolve()
    if p == parent or not p.is_relative_to(parent):
        raise ValueError(f"{path} is not inside {parent}")
    return p


def _archived(job_id: str, base: Path) -> tuple[Path, list[str]]:
    """The folder of one archived job ('character/job') and the two parts of its id."""
    parts = [p for p in str(job_id).replace("\\", "/").split("/") if p]
    if len(parts) != 2 or any(p in (".", "..") for p in parts):
        raise ValueError("archived job id must be 'character/job'")
    root = _inside(base / "_archive" / parts[0] / parts[1], base / "_archive")
    if not (root / "job.json").exists():
        raise FileNotFoundError(f"no archived job {job_id}")
    return root, parts


def restore_archived(job_id: str, base: str | Path | None = None) -> dict:
    """Move one archived job ('character/job') back into the job list. The undo of Job.archive."""
    base = Path(base) if base else paths.jobs()
    root, parts = _archived(job_id, base)
    dest = base / parts[0] / parts[1]
    if dest.exists():
        raise FileExistsError(f"a job named {parts[0]}/{parts[1]} is already in the job list; rename or archive that one first")
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.move(str(root), dest)
    try:
        root.parent.rmdir()                           # the archived character folder, if now empty
    except OSError:
        pass
    return {"restored": f"{parts[0]}/{parts[1]}", "character": parts[0], "job_id": parts[1]}


def delete_archived(job_id: str, base: str | Path | None = None) -> dict:
    """Permanently delete one archived job ('character/job')."""
    base = Path(base) if base else paths.jobs()
    root, parts = _archived(job_id, base)
    b, f = _size(root)
    shutil.rmtree(root)
    try:
        root.parent.rmdir()                           # the character folder, if now empty
    except OSError:
        pass
    return {"deleted": f"_archive/{parts[0]}/{parts[1]}", "bytes": b, "files": f}


def delete_backup(name: str, base: str | Path | None = None) -> dict:
    """Permanently delete one folder in jobs/_backup."""
    base = Path(base) if base else paths.jobs()
    if not name or "/" in name or "\\" in name or name in (".", ".."):
        raise ValueError("backup name is one folder name")
    root = _inside(base / "_backup" / name, base / "_backup")
    if not root.is_dir():
        raise FileNotFoundError(f"no backup {name}")
    b, f = _size(root)
    shutil.rmtree(root)
    return {"deleted": f"_backup/{name}", "bytes": b, "files": f}


def delete_takes(job: Job) -> dict:
    """Delete the kept re-rolls (takes) of one job; the current images stay."""
    b = f = 0
    for t in _takes(job.root):
        _inside(t, job.root)
        tb, tf = _size(t)
        shutil.rmtree(t)
        b, f = b + tb, f + tf
    return {"deleted": "takes", "bytes": b, "files": f}
