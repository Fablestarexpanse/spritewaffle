"""Settings shared by assets under a single jobs folder.

Projects are names inside that folder: each job.json may carry a "project", and project.json keeps
the list under "projects" ({name: {"style": {...}, "palette": [...]}}). A project's own style guide
or palette replaces the shared one; without its own it uses the shared one. "" is "no project"."""
from __future__ import annotations

import json
from contextlib import contextmanager
from pathlib import Path

from ..prompts import styles
from . import fsutil, profile

SCHEMA_VERSION = 1
STYLE_DEFAULTS = {"default_style": None, "default_profile": None, "target_engine": "", "art_direction": ""}


def project_path(base: Path) -> Path:
    return Path(base) / "project.json"


def read(base: Path) -> dict:
    try:
        record = json.loads(fsutil.read_text(project_path(base)))
    except FileNotFoundError:
        record = {}
    if not isinstance(record, dict):
        raise ValueError("project.json must contain a JSON object")
    return {"schema_version": SCHEMA_VERSION, **record, "id": record.get("id") or Path(base).resolve().name}


@contextmanager
def edit(base: Path):
    path = project_path(base)
    path.parent.mkdir(parents=True, exist_ok=True)
    with fsutil.locked(path.with_name(".project.lock"), "Project settings are being saved. Try again."):
        record = read(base)
        version = record["schema_version"]
        if type(version) is not int or version < 1:
            raise ValueError("Invalid project schema_version")
        if version > SCHEMA_VERSION:
            raise ValueError(f"Project schema {version} is newer than this SpriteWaffle ({SCHEMA_VERSION})")
        yield record
        fsutil.write_text(path, json.dumps(record, indent=2, ensure_ascii=False))


def _style_fields(record: dict) -> dict:
    fields = record.get("style", {})
    if not isinstance(fields, dict):
        raise ValueError("Project style must be a JSON object")
    return fields


MAX_NAME = 60


def clean_name(name) -> str:
    """A project name as stored: trimmed, 1-60 characters, no control characters."""
    if not isinstance(name, str):
        raise ValueError("A project name must be text")
    name = " ".join(name.split())
    if not name or len(name) > MAX_NAME or any(ord(c) < 32 for c in name):
        raise ValueError(f"Use a project name of 1-{MAX_NAME} characters")
    return name


def _projects(record: dict) -> dict:
    projects = record.get("projects", {})
    if not isinstance(projects, dict):
        raise ValueError("project.json projects must be a JSON object")
    return projects


def names(base: Path) -> list[str]:
    return sorted(_projects(read(base)), key=str.casefold)


def add(base: Path, name: str) -> str:
    """Register a project name; adding an existing one is a no-op (names match ignoring case)."""
    name = clean_name(name)
    with edit(base) as record:
        projects = _projects(record)
        same = next((n for n in projects if n.casefold() == name.casefold()), None)
        if same:
            return same
        record["projects"] = {**projects, name: {}}
    return name


def _scope(record: dict, name: str | None) -> dict:
    """Where a project's own settings live; the shared record for no project."""
    if not name:
        return record
    projects = _projects(record)
    if name not in projects:
        raise ValueError(f"Unknown project '{name}'")
    scope = projects[name]
    if not isinstance(scope, dict):
        raise ValueError(f"Project '{name}' settings must be a JSON object")
    return scope


def _style_view(record: dict, name: str | None = None) -> dict:
    scope = _scope(record, name)
    own = bool(name) and "style" in scope
    fields = _style_fields(scope if own else record)
    view = {"project_id": record["id"], "style": {key: fields.get(key, default) for key, default in STYLE_DEFAULTS.items()}}
    return view | ({"project": name, "own": own} if name else {})


def style(base: Path, name: str | None = None) -> dict:
    return _style_view(read(base), name)


def _check_profile(name: str) -> None:
    if name.endswith(".json") or name not in profile.names():
        raise ValueError(f"Project default game profile '{name}' is unavailable. Choose an installed profile in Project style.")
    try:
        profile.resolve(name)
    except (OSError, ValueError, TypeError) as error:
        raise ValueError(f"Cannot load project default game profile '{name}': {error}") from error


def set_style(base: Path, changes: dict | None, name: str | None = None) -> dict:
    """Patch the known style fields, or clear them all with None. With a project name, this edits that
    project's own guide (starting from the shared one); clearing it goes back to the shared guide."""
    if changes is not None and not isinstance(changes, dict):
        raise ValueError("Style settings must be a JSON object or null")
    clear = changes is None
    changes = STYLE_DEFAULTS.copy() if changes is None else changes.copy()
    if unknown := changes.keys() - STYLE_DEFAULTS.keys():
        raise ValueError(f"Unknown project style settings: {', '.join(sorted(unknown))}")
    for key, value in changes.items():
        if not isinstance(value, str) and not (value is None and STYLE_DEFAULTS[key] is None):
            raise ValueError(f"{key} must be text" + (" or null" if STYLE_DEFAULTS[key] is None else ""))
        if isinstance(value, str):
            changes[key] = value.strip() or STYLE_DEFAULTS[key]
    if art := changes.get("default_style"):
        if art not in styles.STYLES:
            raise ValueError(f"Unknown project art style '{art}'")
    if size := changes.get("default_profile"):
        _check_profile(size)
    with edit(base) as record:
        scope = _scope(record, name)
        if name and clear:
            scope.pop("style", None)
            return _style_view(record, name)
        fields = _style_fields(scope if not name or "style" in scope else record).copy()
        for key, value in changes.items():
            if value == STYLE_DEFAULTS[key]:
                fields.pop(key, None)
            else:
                fields[key] = value
        if fields or name:
            scope["style"] = fields
        else:
            scope.pop("style", None)
        return _style_view(record, name)


def palette(base: Path, name: str | None = None) -> list[str] | None:
    record = read(base)
    scope = _scope(record, name)
    return scope["palette"] if name and "palette" in scope else record.get("palette")


def set_palette(base: Path, colours: list[str] | None, name: str | None = None) -> list[str] | None:
    """Set or clear the palette; with a project name, its own palette (clearing uses the shared one again)."""
    from .job_palette import clean_colours
    cleaned = clean_colours(colours) if colours is not None else None
    with edit(base) as record:
        scope = _scope(record, name)
        if cleaned is None:
            scope.pop("palette", None)
        else:
            scope["palette"] = cleaned
    return cleaned if cleaned is not None or not name else palette(base)


def job_project(meta: dict) -> str:
    value = meta.get("project")
    return value if isinstance(value, str) else ""


def summary(base: Path) -> dict:
    """Every project with its job count, and how many jobs have none (archived and _ folders skipped)."""
    counts: dict = {}
    for meta in Path(base).glob("*/*/job.json"):
        if not meta.parts[-3].startswith("_"):
            key = job_project(json.loads(fsutil.read_text(meta)))
            counts[key] = counts.get(key, 0) + 1
    listed = sorted({*names(base), *(k for k in counts if k)}, key=str.casefold)
    return {"projects": [{"name": n, "jobs": counts.get(n, 0)} for n in listed], "no_project": counts.get("", 0)}


def move_job(job, name: str) -> str:
    """Put a job in a project ("" takes it out of any). Unknown names are added to the list."""
    name = add(job.root.parent.parent, name) if name else ""
    with job.mutate() as meta:
        if name:
            meta["project"] = name
        else:
            meta.pop("project", None)
    return name


MAX_TAGS, MAX_TAG_LENGTH = 12, 32


def job_tags(meta: dict) -> list[str]:
    value = meta.get("tags")
    return [t for t in value if isinstance(t, str)] if isinstance(value, list) else []


def set_tags(job, tags) -> list[str]:
    """Replace a job's free tags (an empty list clears them). Tags are lower-cased, trimmed and de-duplicated."""
    if not isinstance(tags, list) or not all(isinstance(t, str) for t in tags):
        raise ValueError("tags must be a list of words")
    clean = []
    for tag in tags:
        tag = " ".join(tag.lower().split())
        if not tag or tag in clean:
            continue
        if len(tag) > MAX_TAG_LENGTH or any(c in tag for c in ",<>\"/\\"):
            raise ValueError(f"tag {tag[:40]!r} is too long or has a character tags cannot hold (max {MAX_TAG_LENGTH} letters)")
        clean.append(tag)
    if len(clean) > MAX_TAGS:
        raise ValueError(f"a job holds at most {MAX_TAGS} tags")
    with job.mutate() as meta:
        if clean:
            meta["tags"] = clean
        else:
            meta.pop("tags", None)
    return clean


def creation_inputs(base: Path, inputs: dict, name: str | None = None) -> dict:
    """Apply project defaults to new independent assets and save the creation-time guide."""
    if inputs.get("base_job"):
        return inputs
    record = read(base)
    guide = _style_view(record, name)["style"]
    colours = palette(base, name)
    result = inputs.copy()
    if guide != STYLE_DEFAULTS:
        result["style_guide"] = guide
    if colours and "project_palette" not in inputs:
        result["project_palette"] = colours
    if "style" not in result and guide["default_style"]:
        result["style"] = styles.get(guide["default_style"])["name"]
    if "profile" not in result and (name := guide["default_profile"]):
        _check_profile(name)
        result["profile"] = name
    return result
