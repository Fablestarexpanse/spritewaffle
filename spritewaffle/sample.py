"""The sample project (borrowed idea: SpriteCast's free "try it" run on a bundled example): a finished pixel
knight shipped in examples/sample, copied into the jobs folder so a new user can click through every tab
before rendering anything. Copying never overwrites: an existing knight/sample is left as it is."""
from __future__ import annotations

import shutil
from pathlib import Path

from . import paths

SOURCE = Path(__file__).resolve().parent.parent / "examples" / "sample"


def install(base: str | Path | None = None) -> dict:
    base = Path(base) if base else paths.jobs()
    if not SOURCE.is_dir():
        raise FileNotFoundError(f"sample not found: {SOURCE} (needs a source checkout)")
    made = []
    for job in sorted(SOURCE.glob("*/*/job.json")):
        rel = job.parent.relative_to(SOURCE)
        dest = base / rel
        if not dest.exists():
            shutil.copytree(job.parent, dest)
            made.append(rel.as_posix())
    first = next(iter(sorted(p.parent.relative_to(SOURCE).as_posix() for p in SOURCE.glob("*/*/job.json"))), None)
    return {"installed": made, "open": first}
