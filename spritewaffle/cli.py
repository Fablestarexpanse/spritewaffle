"""spritewaffle command line.

Run `spritewaffle -h` for the grouped command list, `spritewaffle <command> -h` for details.
Known errors print one line and exit 1; add --debug for the full traceback.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from . import __version__, paths
from .comfy.client import DEFAULT_URL
from .core import stages
from .core.job import Job
from .core.profile import GameProfile, resolve

FACINGS = ("S", "E", "N", "W", "SE", "NE", "NW", "SW")

OVERVIEW = """\
setup         doctor, profile, projects, project-style, project-palette, project-references, comfy
character     anchor -> approve -> facings -> approve -> animate (or action) -> export-character
              also: mirror, bridge, archive
props         anchor --asset-type prop -> approve -> ortho -> stack   (sprite stacking)
tilesets      tileset import -> collision / terrain / animation / module / stamp -> tileset export
video->art    run (all of): extract, sheet, select, pixelize, qa, export
motion lib    motion, transfer (TARA), flow (pixel-exact)          [experimental]
services      ui (web app), worker, queue, mcp

Typical start:  spritewaffle doctor   then   spritewaffle ui
"""


# --- helpers ----------------------------------------------------------------------------------

def _job(path: str, create: bool = False, **inputs) -> Job:
    """A job folder; `<character>/<job_id>` is resolved under the jobs folder. Only commands that
    start a job pass create=True; everywhere else a typo is an error, not a new empty job."""
    p = Path(path)
    if not p.is_absolute() and not (p / "job.json").exists() and not p.parts[0] == paths.jobs().name:
        p = paths.jobs() / p
    if (p / "job.json").exists():
        return Job.open(p)
    if len(p.parts) >= 2 and create:
        return Job.create(p.parent.name, p.name, base=p.parent.parent, **inputs)
    if len(p.parts) >= 2:
        import difflib
        known = [f"{d.parent.name}/{d.name}" for d in paths.jobs().glob("*/*") if (d / "job.json").exists()]
        near = difflib.get_close_matches(f"{p.parent.name}/{p.name}", known, n=3, cutoff=0.6)
        hint = f"; did you mean {', '.join(near)}?" if near else " (start one with `spritewaffle anchor --job ...`)"
        raise FileNotFoundError(f"no such job: {path}{hint}")
    raise SystemExit(f"error: --job must be <character>/<job_id> (got {path})")


def _profile(a, job: Job | None = None) -> GameProfile:
    """--profile if given, else the profile recorded on the job, else the built-in default."""
    name = getattr(a, "profile", None)
    if not name and job is not None:
        name = job.read_meta()["inputs"].get("profile")
    return resolve(name)


def _print(obj) -> None:
    print(json.dumps(obj, indent=2, default=str))


def cmd_tileset(a):
    from .core import tileset

    if a.operation == "import":
        if not a.file:
            raise ValueError("Pass --file with a PNG tile sheet.")
        job = _job(a.job, create=True, asset_type=tileset.TYPE)
        grid = {key: getattr(a, key) for key in ("tile_width", "tile_height", "margin", "spacing")}
        result = tileset.import_file(job, Path(a.file), grid)
    else:
        job = _job(a.job)
        if a.operation == "collision":
            from .core import tile_collision
            shape = None
            if a.points:
                shape = {"points": json.loads(a.points)}
            elif a.shape:
                shape = {"shape": a.shape}
            if a.one_way:
                shape = {**(shape or {}), "one_way": True}
            result = tileset.collision(job, a.tile, not a.clear, shape=shape)
        elif a.operation == "weight":
            result = tileset.probability(job, a.tile, None if a.clear else a.weight)
        elif a.operation == "properties":
            from .core import tile_collision
            result = tileset.properties(job, a.tile, {} if a.clear else tile_collision.parse_text(a.set or ""))
        elif a.operation == "export":
            result = tileset.export(job)
        elif a.operation == "animation":
            if bool(a.file) == a.clear:
                raise ValueError("Pass either --file with JSON animation frames or --clear.")
            frames = [] if a.clear else json.loads(Path(a.file).read_text(encoding="utf-8"))
            result = tileset.update_animation(job, a.tile, frames)
        elif a.operation in ("terrain", "preview", "module", "stamp", "export-module"):
            if not a.file:
                raise ValueError("Pass --file with JSON terrain rules, vertices, or a module request.")
            data = json.loads(Path(a.file).read_text(encoding="utf-8"))
            if a.operation == "terrain":
                result = tileset.update_terrain(job, data)
            elif a.operation == "preview":
                draft = data if isinstance(data, dict) else {"vertices": data}
                result = tileset.preview(job, draft.get("vertices"), allow_unknown=draft.get("allow_unknown") is True,
                                         overrides=draft.get("overrides"), override_atlas=draft.get("override_atlas"))
            elif not isinstance(data, dict):
                raise ValueError("A module request must be a JSON object.")
            elif a.operation == "module":
                result = tileset.save_module(job, data.get("name"), data.get("start"), data.get("end"),
                                             data.get("revision"))
            elif a.operation == "export-module":
                from .core import tile_module_export
                result = tile_module_export.export(job, data.get("name"), data.get("pivot"), data.get("revision"))
            else:
                result = tileset.stamp(job, data.get("name"), data.get("cell"), data.get("vertices"),
                                       data.get("overrides"), data.get("override_atlas"), data.get("revision"))
        else:
            result = tileset.inspect(job)
    _print(result)


def cmd_tilemap(a):
    from .core import object_templates, tilemap

    job = _job(a.job)
    if a.operation == "list":
        result = tilemap.list_maps(job)
    elif a.operation == "load":
        result = tilemap.load(job, a.map_id)
    elif a.operation == "templates":
        result = object_templates.list_templates(job)
    elif a.operation == "instantiate-template":
        result = object_templates.instantiate(job, a.template_id, a.cell, a.state)
    elif a.operation in ("save", "save-template"):
        if not a.file:
            raise ValueError("Pass --file with the map draft or object template.")
        data = json.loads(Path(a.file).read_text(encoding="utf-8"))
        if a.operation == "save-template":
            result = object_templates.save(job, data)
        else:
            draft = data if isinstance(data, dict) else {"vertices": data}
            mix = {"on": True, "off": False}.get(a.mix) if a.mix else draft.get("mix")
            result = tilemap.save(job, a.name, draft.get("vertices"), a.map_id, a.revision,
                                  overrides=draft.get("overrides"), override_atlas=draft.get("override_atlas"),
                                  objects=draft.get("objects"), mix=mix if isinstance(mix, bool) else None,
                                  layers=draft.get("layers"))
    else:
        result = tilemap.export(job, a.map_id, allow_empty=a.allow_empty)
    _print(result)


def _kv(items) -> dict:
    out = {}
    for it in items or []:
        k, _, v = it.partition("=")
        try:
            out[k] = json.loads(v)
        except json.JSONDecodeError:
            out[k] = v
    return out


def cmd_studio(a):
    import asyncio
    from .studio import invoke

    if any(not key or not separator for key, separator, _ in (value.partition("=") for value in (*a.param, *a.query))):
        raise ValueError("Write --param and --query as NAME=VALUE.")
    parameters = dict(value.split("=", 1) for value in a.param)
    if a.job:
        character, separator, job_id = a.job.partition("/")
        if not separator or not character or not job_id or parameters.keys() & {"char", "jid"}:
            raise ValueError("Pass --job CHARACTER/JOB or explicit char and jid parameters.")
        parameters.update(char=character, jid=job_id)
    body = json.loads(Path(a.file).read_text(encoding="utf-8")) if a.file else None
    query = dict(value.split("=", 1) for value in a.query)
    result = asyncio.run(invoke(paths.jobs(), a.operation, parameters=parameters, body=body, query=query))
    _print(result)


def _csv(s: str | None) -> list[str] | None:
    return [x.strip() for x in s.split(",") if x.strip()] if s else None


def _task_line(t) -> str:
    dep = f" after {','.join(t['after'])}" if t["after"] else ""
    err = f"  !! {t['error']}" if t.get("error") and t["status"] == "failed" else ""
    return f"{t['id']}  {t['status']:<9} {t['resource']}  {t['stage']:<8} {t['job']} {json.dumps(t['args'])}{dep}{err}"


# --- setup ------------------------------------------------------------------------------------

def cmd_shortcut(a):
    from . import shortcut
    folders = [Path(a.dir)] if a.dir else None
    done = shortcut.remove(folders) if a.remove else shortcut.create(folders)
    print(("removed: " if a.remove else "created: ") + (", ".join(done) or "nothing"))


def cmd_doctor(a):
    from . import doctor
    rows = doctor.check(a.url)
    print(doctor.render(rows))
    return 1 if any(s == doctor.FAIL for s, _, _ in rows) else 0


def cmd_profile(a):
    from .core.profile import STANDARD, list_all
    if a.sub == "list":
        for n, (cell, height) in STANDARD.items():
            print(f"{n:<10} standard: {height} px tall in a {cell} px cell" + ("  (built-in default)" if n == "default" else ""))
        for n in list_all():
            if n not in STANDARD:
                print(n)
    elif a.sub == "show":
        from dataclasses import asdict
        _print(asdict(resolve(a.name)))
    else:
        p = GameProfile(name=a.name, projection=a.projection, cell_size=a.cell, sprite_height_px=a.height,
                        palette=a.palette, outline=a.outline, directions=a.directions)
        print(p.save(paths.profiles() / f"{a.name}.json"))


def cmd_projects(a):
    from .core import project
    base = paths.jobs()
    if a.sub == "new":
        _print({"name": project.add(base, a.name)})
    elif a.sub == "move":
        _print({"project": project.move_job(_job(a.job), a.name)})
    else:
        _print(project.summary(base))


def cmd_docs(a):
    from .core import help as wiki
    if a.search:
        for r in wiki.search(" ".join(a.search)):
            print(f"## {r['page']}: {r['heading']}\n{r['text']}\n")
    elif a.page:
        print(wiki.read(a.page))
    else:
        print("\n".join(wiki.pages()))


def cmd_redraw(a):
    import json
    from .core import redraw
    if a.sub == "list":
        for m in redraw.list_all():
            print(f"{m['name']:<24} {m['width']}x{m['height']}  {len(m['palette'])} colours  {m['status']}")
    elif a.sub == "start":
        palette = a.palette.split(",") if a.palette and a.palette.startswith("#") else a.palette
        _print(redraw.start(a.image, a.name, a.width, a.height, box=a.box, colours=a.colours, palette=palette, rough=a.rough))
    elif a.sub == "draw":
        _print(redraw.draw(a.name, json.loads(Path(a.ops).read_text(encoding="utf-8"))))
    elif a.sub == "view":
        redraw.view(a.name, a.tile).save(a.dest)
        print(a.dest)
    elif a.sub == "finish":
        _print(redraw.finish(a.name, a.out))
    elif a.sub == "undo":
        _print(redraw.undo(a.name))
    elif a.sub == "colours":
        _print(redraw.add_colours(a.name, a.colours))
    elif a.sub == "anchor":
        palette = a.palette.split(",") if a.palette and a.palette.startswith("#") else a.palette
        options = {"width": a.width, "height": a.height, "colours": a.colours, "palette": palette, "name": a.name}
        _print(redraw.anchor_start(a.character, a.job_id, rough=a.rough, **{k: v for k, v in options.items() if v is not None}))
    elif a.sub == "to-anchor":
        _print(redraw.anchor_use(a.name, a.character, a.job_id))
    elif a.sub == "job":
        _print(redraw.to_job(a.name, a.character, a.kind, asset_type=a.asset_type, job_id=a.job_id, tile=a.tile, project=a.project))


def cmd_cleanup(a):
    from .core import cleanup_tools
    options = {"colours": a.colours, "palette": a.palette, "height": a.height, "scale": a.scale}
    _print(cleanup_tools.run_file(a.source, a.dest, a.tool, **options))


def cmd_tags(a):
    from .core import project
    job = _job(a.job)
    if a.clear or a.tags:
        _print({"tags": project.set_tags(job, [] if a.clear else a.tags)})
    else:
        _print({"tags": project.job_tags(job.read_meta())})


def cmd_project_style(a):
    from .core import project
    base = paths.jobs()
    if a.clear:
        _print(project.set_style(base, None, a.project))
    elif a.set:
        value = json.loads(a.set.read_text(encoding="utf-8"))
        if not isinstance(value, dict):
            raise ValueError("--set expects a JSON object. Use --clear to reset the guide.")
        _print(project.set_style(base, value, a.project))
    else:
        _print(project.style(base, a.project))


def cmd_project_references(a):
    from .core import project_references as refs
    base = paths.jobs()
    if a.sub == "list":
        _print(refs.list_all(base, a.all))
    elif a.sub == "path":
        print(refs.image(base, a.reference_id))
    elif a.sub in ("archive", "restore"):
        _print(refs.update(base, a.reference_id, {"archived": a.sub == "archive"}))
    else:
        fields = {key: getattr(a, key) for key in refs.TEXT_LIMITS if getattr(a, key) is not None}
        if a.sub == "add":
            _print(refs.import_file(base, a.image, **fields))
        else:
            _print(refs.update(base, a.reference_id, fields))


def cmd_project_palette(a):
    from .core import job_palette, project
    base = paths.jobs()
    if a.import_file:
        colours = project.set_palette(base, job_palette.load_file(a.import_file), a.project)
    elif a.clear:
        colours = project.set_palette(base, None, a.project)
    else:
        colours = project.palette(base, a.project)
    _print({"colours": colours})


def cmd_comfy_check(a):
    from .comfy import templates
    from .comfy.client import ComfyClient
    c = ComfyClient(a.url)
    _print(c.check())
    for slot in ([a.template] if a.template else templates.SLOTS):
        if not (paths.templates() / f"{slot}.json").exists():
            print(f"{slot}: no template exported yet")
            continue
        try:
            miss = c.missing_nodes(templates.load(slot)[0])
            print(f"{slot}: {'OK' if not miss else 'missing nodes ' + str(miss)}")
        except ValueError as e:
            print(f"{slot}: {e}")


# --- character --------------------------------------------------------------------------------

def cmd_anchor(a):
    from .core import generate, manifest
    job = _job(a.job, create=True, **({"profile": a.profile} if a.profile else {}))
    inputs = job.read_meta()["inputs"]
    had_reference = inputs.get("project_reference_id") is not None or bool(inputs.get("project_reference_ids"))
    if a.profile:
        job.update_inputs(profile=a.profile)
    group = _csv(a.style_set) if a.style_set else None
    print(generate.anchor(job, _profile(a, job), description=a.describe, image=a.image, seed=a.seed,
                          asset_type=a.asset_type, style_ref=a.style_ref, project_reference_id=a.project_reference,
                          project_reference_ids=group))
    if had_reference or a.project_reference is not None or group:
        manifest.refresh(job)


def cmd_sheet_import(a):
    from .core import manifest, sheet_import
    job = _job(a.job, create=True)
    had_reference = job.read_meta()["inputs"].get("project_reference_id") is not None
    if a.style:
        from .prompts import styles
        job.update_inputs(style=styles.get(a.style)["name"])
    _print(sheet_import.import_sheet(job, a.image, _csv(a.views), subject=a.subject, mirror=not a.no_mirror))
    if had_reference:
        manifest.refresh(job)
    print("next: look at 02_facings, then `spritewaffle approve anchor` and generate any missing facings with "
          "`spritewaffle facings --only ...`")


def cmd_approve(a):
    from .core import generate
    generate.approve(_job(a.job), a.stage)
    print(f"{a.stage}: approved")


def cmd_unapprove(a):
    from .core import generate
    r = generate.unapprove(_job(a.job), a.stage)
    built = f"; already built from it: {', '.join(r['built_from_it'])}" if r["built_from_it"] else ""
    print(f"{a.stage}: back to review{built}")


def cmd_facings(a):
    from .core import generate
    job = _job(a.job)
    _print(generate.facings(job, _profile(a, job), only=_csv(a.only), seed=a.seed, mirror=a.mirror,
                            diagonals=a.diagonals))


def cmd_action(a):
    from .core import generate
    job = _job(a.job)
    _print(generate.action(job, _profile(a, job), a.facing, a.action, seconds=a.seconds, mode=a.mode, seed=a.seed))


def cmd_animate(a):
    from .core.queue import Queue
    facings = _csv(a.facings) or list(FACINGS)
    bad = [f for f in facings if f not in FACINGS]
    if bad:
        raise ValueError(f"unknown facings {bad}; use {','.join(FACINGS)}")
    job = _job(a.job)
    args = {"seconds": a.seconds} if not a.motion else {}
    if a.estimate:
        e = Queue().estimate_animate(job.root, facings, _csv(a.actions), a.profile or job.read_meta()["inputs"].get("profile"),
                                     mirror=not a.no_mirror, motion=a.motion, method=a.method)
        print(f"{e['renders']} renders ({e['render_stage']}), {e['mirrored']} mirrored: about {e['seconds'] // 60} min "
              f"{e['seconds'] % 60} s, {e['gpu_seconds'] // 60} min of it on the GPU. Nothing queued.")
        return
    ts = Queue().submit_animate(job.root, facings, _csv(a.actions), a.profile or job.read_meta()["inputs"].get("profile"),
                                mirror=not a.no_mirror,
                                motion=a.motion, method=a.method, **args)
    for t in ts:
        print(_task_line(t))
    print(f"\nqueued {len(ts)} tasks; run `spritewaffle worker` or keep `spritewaffle ui` open")


def cmd_style(a):
    from .prompts import styles
    job = _job(a.job)
    job.update_inputs(style=styles.get(a.style)["name"])
    print(f"style: {a.style} ({styles.STYLES[a.style]['label']}); generate a new anchor to see it")


def cmd_palette(a):
    from .core import job_palette
    job = _job(a.job)
    prof = _profile(a, job)
    if a.file:
        job_palette.save(job, job_palette.load_file(a.file), f"file {Path(a.file).name}")
    elif a.preset:
        from .pixel import presets
        job_palette.save(job, presets.get(a.preset), f"preset {presets.label(a.preset)}")
    elif a.rebuild:
        job_palette.rebuild(job, prof)
    elif a.unlock:
        job_palette.clear(job)
    from .prompts import styles
    if styles.get(styles.of_job(job))["post"] != "pixel":
        print(f"style '{styles.of_job(job)}' is full colour: no palette is used (--apply still re-lays out every clip)")
    cur = job_palette.current(job, prof)
    if cur:
        print(f"job palette: {len(cur['colours'])} colours from {cur['source']}")
        print(" ".join(cur["colours"]))
    else:
        print("no job palette yet: the next pixelize builds it from the anchor + facings")
    stale = [c for c in job_palette.clips(job) if cur and c["colours"] and c["colours"] != len(cur["colours"])]
    if a.apply:
        from .core.queue import Queue
        ts = Queue(paths.jobs()).submit_reprocess(job.root, a.profile or job.read_meta()["inputs"].get("profile"))
        print(f"queued {len(ts)} tasks: every clip re-pixelized with this palette, then QA + export")
    elif stale or (cur and (a.file or a.rebuild)):
        print("clips made before this palette keep their old colours: add --apply to re-process them (no rendering)")


def cmd_writer(a):
    job = _job(a.job)
    job.update_inputs(prompt_writer=a.mode)
    print(f"prompt writer: {a.mode}")


def cmd_prompts(a):
    """Template text vs AI text for one action, side by side (nothing is rendered)."""
    from .core import generate
    from .prompts import builder
    job = _job(a.job)
    rows = []
    if a.action in builder.ACTIONS:
        rows.append(("template", builder.ACTIONS[a.action]))
    mode = job.read_meta()["inputs"].get("prompt_writer")
    job.update_inputs(prompt_writer="ai")
    try:
        rows.append(("ai", generate.resolve_action_spec(job, a.action)))
    finally:
        job.update_inputs(prompt_writer=mode or "template")
    for who, spec in rows:
        print(f"[{who}]")
        for k in ("motion", "transition", "sound", "cyclic"):
            print(f"  {k:<10} {spec.get(k)}")
        print()
    vd = job.read_meta()["inputs"].get("visual_description")
    if vd:
        print(f"[ai] visual description: {vd}")


def cmd_mirror(a):
    job = _job(a.job)
    _print(stages.mirror_action(job, _profile(a, job), a.facing, a.action, a.source))


def cmd_bridge(a):
    from .core import generate
    job = _job(a.job)
    dest = job.action_dir(a.facing, a.action) / "bridges" / f"{a.name}.png"
    print(generate.bridge(job, a.a, a.b, dest, seed=a.seed, method=a.method))


def cmd_fill_between(a):
    from .core import frame_repair
    _print(frame_repair.fill_between(_job(a.job), a.facing, a.action, a.set, a.frame, seed=a.seed))


def cmd_prompt(a):
    """Show or edit the prompt behind one generated still (before re-rolling it)."""
    from .core import prompt_edit
    job = _job(a.job)
    if a.clear:
        r = prompt_edit.set_prompt(job, a.file, None)
    elif a.set is not None or a.from_file:
        text = Path(a.from_file).read_text(encoding="utf-8") if a.from_file else a.set
        r = prompt_edit.set_prompt(job, a.file, text)
    else:
        r = prompt_edit.get(job, a.file)
    print(f"{r['file']}\n--- used last time ---\n{r['used'] or '(not generated yet)'}\n--- saved edit ---\n{r['custom'] or '(none)'}")

def cmd_export_character(a):
    from .export import character
    job = _job(a.job)
    prof = _profile(a, job)
    out = character.export(job.root, job.stage_dir("06_export") / "character", job.read_meta()["character"],
                           prof.fps, a.set, require_pass=not a.include_failed, max_size=a.max_size, mirror=a.mirror,
                           profile=prof, pot=a.pot, extrude=a.extrude)
    job.set_stage("export:character", "done", pages=len(out["pages"]), mirror=a.mirror,
                  **{k: out[k] for k in ("animations", "skipped", "mode", "colours")})
    _print(out)


def cmd_character_export_status(a):
    from .export import character
    job = _job(a.job)
    prof = _profile(a, job)
    _print(character.export_status(job.root, job.root / "06_export" / "character", prof.fps, profile=prof))


def cmd_showcase(a):
    from .export import showcase
    job = _job(a.job)
    _print(showcase.for_job(job, _profile(a, job), size=a.size, frame_set=a.set))


def cmd_archive(a):
    print(f"archived to {_job(a.job).archive()}")


def cmd_unarchive(a):
    from .core import storage
    _print(storage.restore_archived(a.job))


def cmd_item_export_status(a):
    from .core import item
    job = _job(a.job)
    _print(item.export_status(job, _profile(a, job)))


def cmd_effect_export_status(a):
    from .core import effect
    _print(effect.export_status(_job(a.job)))


def cmd_style_check(a):
    from .qa import style_check
    _print(style_check.inspect(_job(a.job)))


def cmd_texture(a):
    """Seamless textures: set up / generate / re-cut / export / send to a tileset."""
    from .core import texture
    job = _job(a.job, create=True, asset_type=texture.TYPE, style=a.style or "pixel")
    if job.read_meta()["inputs"].get("asset_type") != texture.TYPE:
        raise ValueError(f"{a.job} is not a texture job")
    a.shared_edges = None if a.shared_edges is None else a.shared_edges == "on"
    a.surface_maps = None if a.surface_maps is None else a.surface_maps == "on"
    s = texture.configure(job, description=a.describe, tile_size=a.tile_size, variants=a.variants,
                          colours=a.colours, style=a.style, shared_edges=a.shared_edges,
                          surface_maps=a.surface_maps, surface_strength=a.surface_strength,
                          match=a.match, match_style=None if a.match_style is None else a.match_style == "on",
                          match_extra=a.match_extra)
    if a.generate:
        rep = texture.generate(job, seed=a.seed, only=[int(x) - 1 for x in a.only.split(",")] if a.only else None)
        for k, v in rep["variants"].items():
            print(f"variant {int(k) + 1}: seed {v['seed']}, wrap {v['wrap_raw']} -> {v['wrap_tile']}")
        print(f"variants side by side: {rep.get('cross_score')}")
    if a.retile:
        texture.retile(job)
    if a.approve:
        from .core import generate as gen
        gen.approve(job, "texture")
    if a.to_tileset:
        r = texture.to_tileset(job)
        print(f"tileset {r['character']}/{r['job_id']}: {r['tiles']} tiles")
    elif a.export:
        info = texture.export(job)
        print(f"exported {info['variants']} tiles of {info['tile_size']} px: {info['sheet']}")
    if not (a.generate or a.retile or a.export or a.to_tileset):
        print(json.dumps(s, indent=2))


def cmd_transition(a):
    """16-tile corner transition between two approved seamless textures -> a tileset job."""
    from .core import transition
    names = tuple(x.strip() for x in a.names.split(",")) if a.names else None
    r = transition.make(_job(a.a), _job(a.b), a.name, a.job_id, names, a.tile_size, a.roughness, a.seed or 0,
                        a.variant_a - 1, a.variant_b - 1, a.kind, a.band)
    print(f"tileset {r['character']}/{r['job_id']}: {r['tiles']} tiles of {r['tile_size']} px, terrains {r['names'][0]} / {r['names'][1]}")


def cmd_manifest(a):
    """Write asset manifests (docs/MANIFEST.md): one job, or every job (the migration)."""
    from .core import manifest
    if a.job:
        job = _job(a.job)
        print(manifest.write(job) if a.rebuild or not manifest.path(job).exists() else f"kept {manifest.path(job)}")
        return
    counts = {}
    for job, st in manifest.migrate(paths.jobs(), rebuild=a.rebuild):
        counts[st.split(":")[0]] = counts.get(st.split(":")[0], 0) + 1
        print(f"{job.root.parent.name}/{job.root.name}: {st}")
    print(", ".join(f"{v} {k}" for k, v in counts.items()) or "no jobs")


# --- props ------------------------------------------------------------------------------------

def cmd_ortho(a):
    from .stack import stage
    _print(stage.ortho(_job(a.job), seed=a.seed, only=_csv(a.only)))


def cmd_stack(a):
    from .stack import stage
    job = _job(a.job)
    if a.no_walk_through:
        stage.set_front(job, None, None)
    elif a.walk_through:
        x, z = (float(v) for v in a.walk_through.split(","))
        stage.set_front(job, x, z)
    _print(stage.build(job, _profile(a, job), stack_height=a.height, layer_px=a.layer_px))


# --- video -> pixel art -----------------------------------------------------------------------

def cmd_run(a):
    job = Job.create(a.character, a.job_id, **({"profile": a.profile} if a.profile else {}))
    prof = _profile(a, job)
    loop = True if a.loop else (False if a.no_loop else None)
    print(f"job: {job.root}")
    rep = stages.extract(job, a.video, a.facing, a.action)
    if rep["frozen"]:
        print(f"warning: clip looks frozen (mean frame diff {rep['mean_frame_diff']}); regenerate without last frame (rule 7)")
    for w in stages.select(job, loop=loop)["warnings"]:
        print("warning:", w)
    px = stages.pixel(job, prof)
    if "grid" in px:
        print(f"grid {px['grid']}  palette {len(px['palette'])} colours")
    else:
        print(f"{px['style']}  scale {px['scale']}  {px['cell']} px canvas")
    q = stages.qa(job, prof)
    print(f"qa {q}")
    _print(stages.export(job, prof, fmt="both"))
    return 1 if "fail" in q.values() else 0


def cmd_extract(a):
    _print(stages.extract(_job(a.job, create=True), a.video, a.facing, a.action))


def cmd_sheet(a):
    print(stages.contact_sheet(_job(a.job), a.dir, a.facing, a.action))


def cmd_select(a):
    counts = (a.frames,) if a.frames else (12, 24)
    loop = True if a.loop else (False if a.no_loop else None)
    r = stages.select(_job(a.job), a.facing, a.action, counts=counts, indices=a.indices, loop=loop)
    _print({k: r[k] for k in ("start", "end", "loop", "keys", "warnings")} | {"sets": {k: len(v) for k, v in r["sets"].items()}})


def cmd_pixelize(a):
    job = _job(a.job)
    r = stages.pixel(job, _profile(a, job), a.facing, a.action, palette=a.palette)
    _print({"grid": r["grid"], "palette": r["palette"]})


def cmd_align_feet(a):
    from .core import manifest
    job = _job(a.job)
    result = stages.align(job, _profile(a, job), a.facing, a.action)
    manifest.refresh(job)
    _print(result)


def cmd_views3d(a):
    from .core import views3d
    job = _job(a.job)
    if a.note is not None:
        job.update_inputs(views_note=a.note.strip() or None)
    if a.step == "model":
        _print(views3d.model(job, seed=a.seed, plan=a.plan))
    else:
        only = [float(x) for x in _csv(a.only)] if a.only else None
        _print(views3d.views(job, count=a.count, seed=a.seed, only=only))


def cmd_sway(a):
    from .core import sway
    from .core.profile import resolve
    job = _job(a.job)
    prof = resolve(job.read_meta().get("profile"))
    facings = [a.facing] if a.facing else sorted(p.stem for p in (job.root / "02_facings").glob("*.png"))
    _print([sway.make(job, prof, f, a.strength, a.stiffness) for f in facings])


def cmd_shadows(a):
    from .core import shadows
    job = _job(a.job)
    if any(v is not None for v in (a.squash, a.slant, a.opacity, a.blur, a.light)):
        shadows.set_settings(job, a.squash, a.slant, a.opacity, a.blur, a.light)
    _print(shadows.make(job, a.facing, a.action))


def cmd_comfy_nodes(a):
    from . import comfy_nodes
    _print(comfy_nodes.install(a.comfy) if a.sub == "install" else comfy_nodes.status(a.comfy))


def cmd_sample(a):
    from . import sample
    r = sample.install()
    print(("installed " + ", ".join(r["installed"])) if r["installed"] else "the sample is already in your jobs folder", "-> open", r["open"])


def cmd_next(a):
    from .core import guide
    from .core.queue import Queue
    g = guide.next_step(_job(a.job), Queue().list())
    if g.get("done"):
        print("done" + (f": {g['text']}" if g.get("text") else ""))
    else:
        print(f"step {g['step']} of {g['of']}: {g['title']}. {g['text']}")


def cmd_cast(a):
    from .core import cast
    es = cast.entries()
    for e in es:
        print(f"{e['height_px']:4d} px  {e['id']:<36} {e['type']:<10} profile {e['profile']} ({e['profile_height_px']} px)  {e['source']}")
    for w in cast.warnings(es):
        print("! " + w)
    if a.out and es:
        print(cast.render(dest=a.out))


def cmd_describe(a):
    from .core import generate
    print(generate.describe_anchor(_job(a.job), seed=a.seed))


def cmd_storage(a):
    from .core import storage
    if a.delete_archived or a.delete_backup or a.delete_takes:
        if not a.yes:
            raise SystemExit("permanent delete: add --yes")
        if a.delete_archived:
            _print(storage.delete_archived(a.delete_archived))
        if a.delete_backup:
            _print(storage.delete_backup(a.delete_backup))
        if a.delete_takes:
            _print(storage.delete_takes(_job(a.delete_takes)))
        return
    u = storage.usage()
    mb = lambda b: f"{b / 1e6:8.1f} MB"
    print(f"total {mb(u['total_bytes'])}")
    for k in ("jobs", "archived", "backups"):
        print(f"\n{k}:")
        for e in u[k]:
            extra = f"  (takes {mb(e['takes_bytes'])})" if e.get("takes_bytes") else ""
            print(f"  {mb(e['bytes'])}  {e['id']}{extra}")
    if u["queue"]:
        print(f"\nqueue: {u['queue']['files']} task files")


def cmd_maps(a):
    from .core import depthmaps
    job = _job(a.job)
    if a.facing and a.action:
        clips = [(a.facing, a.action)]
    else:
        clips = sorted((rp.parent.parent.name, rp.parent.name) for rp in (job.root / "04_pixel").glob("*/*/pixel_report.json")
                       if (not a.facing or rp.parent.parent.name == a.facing) and (not a.action or rp.parent.name == a.action))
    _print([depthmaps.make(job, f, act) for f, act in clips])


def cmd_qa(a):
    job = _job(a.job)
    r = stages.qa(job, _profile(a, job), a.facing, a.action)
    _print(r)
    return 1 if "fail" in r.values() else 0


def cmd_qa_review(a):
    _print(stages.qa_review(_job(a.job), a.facing, a.action))


def cmd_export(a):
    job = _job(a.job)
    _print(stages.export(job, _profile(a, job), a.facing, a.action, a.format))


def cmd_action_export_status(a):
    job = _job(a.job)
    _print(stages.export_status(job, _profile(a, job), a.facing, a.action))


def cmd_timeline(a):
    from .core import timeline
    job = _job(a.job)
    directory = timeline.directory(job.root, a.facing, a.action, a.set)
    if (a.range_start is not None or a.range_end is not None) and not a.playback:
        raise ValueError("Pass --playback when setting a frame range.")
    if a.despill is not None and not (a.preview_reprocess or a.apply_reprocess):
        raise ValueError("Pass --preview-reprocess or --apply-reprocess with --despill.")
    if any(option is not None for option in (a.dx, a.dy, a.reference, a.axes)) and not (a.preview_reposition or a.apply_reposition):
        raise ValueError("Pass --preview-reposition or --apply-reposition with repositioning options.")
    offsets = {"dx": a.dx or 0, "dy": a.dy or 0, "reference": a.reference, "axes": a.axes or "vertical"}
    if a.preview_reprocess or a.preview_reposition:
        from .core import frame_repair

        if not a.frame:
            raise ValueError("Pass the frame ID with --frame, such as --frame 001.png.")
        preview = (frame_repair.preview(job.root, directory, a.frame, despill=a.despill or "profile") if a.preview_reprocess
                   else frame_repair.preview_reposition(job.root, directory, a.frame, **offsets))
        _print(preview)
        return
    if a.pixels:
        if not a.frame:
            raise ValueError("Pass the frame ID with --frame, such as --frame 001.png.")
        _print(timeline.describe_pixels(job.root, directory, a.frame))
        return
    selected = None
    operation = ""
    if a.save_tag or a.remove_tag:
        if a.save_tag:
            operation = "save_tag"
            tag = json.loads(Path(a.save_tag).read_text(encoding="utf-8-sig"))
            if not isinstance(tag, dict):
                raise ValueError("The tag JSON must be an object.")
            selected = timeline.update(job.root, directory, tag.get("id"), operation, tag)
        else:
            operation = "remove_tag"
            timeline.update(job.root, directory, a.remove_tag, operation)
    elif a.playback:
        selected = timeline.update(job.root, directory, None, "playback",
                                   {"mode": a.playback, "start_frame": a.range_start, "end_frame": a.range_end})
    elif a.undo_order or a.redo_order:
        timeline.update(job.root, directory, None, "undo" if a.undo_order else "redo")
    elif (a.duration is not None or a.reset_duration or a.replace or a.restore or a.use_version is not None
          or a.duplicate or a.move_to is not None or a.paint or a.insert or a.insert_blank or a.remove
          or a.apply_reprocess or a.apply_reposition or a.pose or a.clear_poses):
        if not a.frame:
            raise ValueError("Pass the frame ID with --frame, such as --frame 001.png.")
        if a.replace or a.insert:
            with Path(a.replace or a.insert).open("rb") as stream:
                operation = "replace" if a.replace else "insert"
                selected = timeline.update(job.root, directory, a.frame, operation, stream.read(timeline.MAX_IMAGE_BYTES + 1))
        elif a.insert_blank or a.remove:
            selected = timeline.update(job.root, directory, a.frame, "insert_blank" if a.insert_blank else "remove")
        elif a.paint:
            patch = json.loads(Path(a.paint).read_text(encoding="utf-8-sig"))
            selected = timeline.update(job.root, directory, a.frame, "paint", patch)
        elif a.apply_reprocess:
            selected = timeline.update(job.root, directory, a.frame, "reprocess",
                                       {"fingerprint": a.apply_reprocess, "despill": a.despill or "profile"})
        elif a.apply_reposition:
            selected = timeline.update(job.root, directory, a.frame, "reposition", {"fingerprint": a.apply_reposition, **offsets})
        elif a.pose or a.clear_poses:
            selected = timeline.update(job.root, directory, a.frame, "pose", a.pose or [])
        elif a.restore:
            selected = timeline.update(job.root, directory, a.frame, "restore")
        elif a.use_version is not None:
            selected = timeline.update(job.root, directory, a.frame, "activate", a.use_version)
        elif a.duplicate:
            selected = timeline.update(job.root, directory, a.frame, "duplicate")
        elif a.move_to is not None:
            selected = timeline.update(job.root, directory, a.frame, "move", a.move_to)
        else:
            selected = timeline.update(job.root, directory, a.frame, "duration", a.duration)
    result = timeline.describe(job.root, directory, _profile(a, job).fps(a.action))
    _print(result | timeline.selected_result(operation, selected))


# --- motion library (experimental) ------------------------------------------------------------

def cmd_motion(a):
    from .core import motion
    if a.sub == "add":
        _print(motion.add(a.name, _job(a.job), a.facing, a.action, notes=a.notes or "", method=a.method))
    elif a.sub == "approve":
        _print(motion.approve(a.name))
    elif a.sub == "mannequin":
        _print(motion.make_mannequin(a.action, _csv(a.facings) or ["S"], a.body, a.elevation))
    else:
        for m in motion.list_all():
            rec = f"  [{m['method']} recommended]" if m.get("method") else ""
            print(f"{m['name']:<22} {m['status']:<9} {m['action']}/{m['facing']} {m['frames']}f  {m['notes']}{rec}")


def cmd_transfer(a):
    from .core import generate
    job = _job(a.job)
    _print(generate.transfer(job, _profile(a, job), a.facing, a.action, a.motion, size=a.size, steps=a.steps, seed=a.seed))


def cmd_flow(a):
    job = _job(a.job)
    _print(stages.flow_transfer(job, _profile(a, job), a.facing, a.action, a.motion))


# --- services ---------------------------------------------------------------------------------

def cmd_queue(a):
    from .core.queue import Queue
    q = Queue()
    if a.sub == "add":
        job = _job(a.job)
        print(_task_line(q.submit(job.root, a.stage, _kv(a.arg), a.profile or job.read_meta()["inputs"].get("profile"), _csv(a.after))))
    elif a.sub == "pipeline":
        job = _job(a.job)
        for t in q.submit_action_pipeline(job.root, a.facing, a.action, a.profile or job.read_meta()["inputs"].get("profile"), generate=not a.no_generate,
                                          motion=a.motion, method=a.method, **_kv(a.arg)):
            print(_task_line(t))
    elif a.sub == "list":
        for t in q.list(a.status):
            print(_task_line(t))
    elif a.sub == "cancel":
        print(_task_line(q.cancel(a.id)))
    elif a.sub == "retry":
        if a.id == "failed":
            r = q.retry_failed()
            print(f"queued {r['retried']} failed tasks again" + (f"; {r['skipped']} skipped (their job is gone)" if r["skipped"] else ""))
        else:
            print(_task_line(q.retry(a.id)))
    elif a.sub == "clear":
        statuses = ("failed",) if a.only_failed else ("done", "cancelled", "failed") if a.failed else ("done", "cancelled")
        print(f"removed {q.clear(statuses)} tasks")


def cmd_worker(a):
    import time
    from .core.queue import Queue, Worker
    w = Worker(Queue(), {"gpu": a.gpu, "cpu": a.cpu})
    if a.once:
        w.run_until_idle(force=a.force)
        return 0
    w.start(force=a.force)
    print(f"worker running (gpu {a.gpu}, cpu {a.cpu}) on {paths.jobs()}; Ctrl-C to stop")
    try:
        while True:
            time.sleep(1)
    except KeyboardInterrupt:
        w.stop()


def cmd_ui(a):
    from .ui.server import serve
    print(f"SpriteWaffle UI on http://127.0.0.1:{a.port}  (jobs: {paths.jobs()}; Ctrl-C to stop)")
    serve(port=a.port)


def cmd_mcp(a):
    import os
    if a.root:
        os.environ["SPRITEWAFFLE_HOME"] = str(Path(a.root).resolve())
    from .mcp_server import main as mcp_main
    mcp_main()


# --- parser -----------------------------------------------------------------------------------

def build() -> argparse.ArgumentParser:
    from .studio import OPERATIONS as STUDIO_OPERATIONS
    from .core.timeline import POSE_MARKER_TYPES

    ap = argparse.ArgumentParser(prog="spritewaffle", description="AI image/video -> game-ready pixel-art sprites.",
                                 epilog=OVERVIEW, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--version", action="version", version=f"spritewaffle {__version__}")
    ap.add_argument("--debug", action="store_true", help="show full tracebacks")
    sub = ap.add_subparsers(dest="cmd", required=True, metavar="<command>")

    def cmd(name, fn, help_, *specs, **kw):
        p = sub.add_parser(name, help=help_, description=help_, **kw)
        for flags, opts in specs:
            p.add_argument(*flags, **opts)
        p.set_defaults(fn=fn)
        return p

    JOB = (("--job",), {"required": True, "help": "job as <character>/<job_id> (or a folder path)"})
    PROFILE = (("--profile",), {"help": "profile name (default: the job's profile, else built-in)"})
    SEED = (("--seed",), {"type": int, "help": "fixed seed (default: random)"})
    FACING = (("--facing",), {"required": True, "choices": FACINGS})
    ACTION = (("--action",), {"required": True, "help": "idle, walk, run, attack, jump"})
    OPT_FACING = (("--facing",), {"choices": FACINGS, "help": "default: the job's last facing"})
    OPT_ACTION = (("--action",), {"help": "default: the job's last action"})
    cmd("studio", cmd_studio, "run named local studio operations shared with the browser",
        (("operation",), {"choices": tuple(STUDIO_OPERATIONS)}),
        (("--job",), {"help": "job path as CHARACTER/JOB"}),
        (("--file",), {"help": "JSON request body for write operations"}),
        (("--param",), {"action": "append", "default": [], "help": "route parameter as NAME=VALUE"}),
        (("--query",), {"action": "append", "default": [], "help": "query parameter as NAME=VALUE"}))

    cmd("tileset", cmd_tileset, "import, edit, preview, or export a local tileset",
        (("operation",), {"choices": ("import", "inspect", "collision", "properties", "weight", "terrain", "animation", "preview",
                                      "module", "stamp", "export-module", "export")}), JOB,
        (("--file",), {"help": "source PNG for import, JSON for terrain, animation, preview or module placement"}),
        (("--tile-width",), {"type": int, "default": 16}), (("--tile-height",), {"type": int, "default": 16}),
        (("--margin",), {"type": int, "default": 0}), (("--spacing",), {"type": int, "default": 0}),
        (("--tile",), {"type": int, "help": "zero-based tile ID"}),
        (("--clear",), {"action": "store_true", "help": "remove collision, properties or animation from the tile"}),
        (("--shape",), {"help": "collision preset: full, half_bottom, half_top, slope_up, slope_down, slope_up_low, "
                                "slope_up_high, slope_down_low, slope_down_high"}),
        (("--points",), {"help": "collision polygon as JSON [[x, y], ...] in tile pixels, top-left origin"}),
        (("--one-way",), {"action": "store_true", "help": "jump-through platform collision"}),
        (("--set",), {"help": "properties as name=value, comma separated (damage=5, water=true)"}),
     (("--weight",), {"type": float, "help": "weight: how often Tiled picks this tile at random (1 normal, 0 never)"}))

    cmd("tilemap", cmd_tilemap, "manage named terrain maps and object templates",
        (("operation",), {"choices": ("list", "load", "save", "export", "templates", "save-template",
                                      "instantiate-template")}), JOB,
        (("--name",), {"help": "display name when saving a map"}),
        (("--file",), {"help": "JSON terrain corners, map draft, or object template to save"}),
        (("--map-id",), {"help": "saved map ID for load, update, or export"}),
        (("--mix",), {"choices": ("on", "off"), "help": "save: mix terrain variants by tile weight (default: keep)"}),
        (("--revision",), {"help": "required revision when updating a saved map"}),
        (("--template-id",), {"help": "ID of the object template to instantiate"}),
        (("--cell",), {"type": int, "help": "zero-based cell for the new object"}),
        (("--state",), {"help": "optional active state for the new object"}),
        (("--allow-empty",), {"action": "store_true", "help": "export: leave unresolved cells empty instead of refusing"}))

    # setup
    cmd("shortcut", cmd_shortcut, "Windows: add (or --remove) Desktop and Start Menu shortcuts that start the app",
        (("--remove",), {"action": "store_true", "help": "delete the shortcuts this made"}),
        (("--dir",), {"help": "make the shortcut in this folder instead of Desktop + Start Menu"}))
    cmd("doctor", cmd_doctor, "check ComfyUI, templates, models, folders and the queue worker",
        (("--url",), {"default": DEFAULT_URL, "help": "ComfyUI address ($SPRITEWAFFLE_COMFY)"}))
    pp = sub.add_parser("profile", help="game profiles: list, show, new").add_subparsers(dest="sub", required=True)
    pp.add_parser("list", help="list saved profiles")
    pp.add_parser("show", help="print one profile").add_argument("name")
    pn = pp.add_parser("new", help="save a new profile")
    pn.add_argument("name")
    pn.add_argument("--projection", default="side", choices=("side", "topdown_34", "iso_2to1"))
    pn.add_argument("--cell", type=int, default=64, help="cell size in px")
    pn.add_argument("--height", type=int, default=48, help="sprite height in art px")
    pn.add_argument("--palette", type=int, default=16, help="max colours")
    pn.add_argument("--outline", default="none", choices=("none", "dark_1px", "selout"))
    pn.add_argument("--directions", type=int, default=8, choices=(4, 8))
    for spp in pp.choices.values():
        spp.set_defaults(fn=cmd_profile)
    pj = sub.add_parser("projects", help="list projects, start one, or move a job into one")
    pj.set_defaults(fn=cmd_projects, sub="list")
    pj_sub = pj.add_subparsers(dest="sub")
    pj_sub.add_parser("list", help="every project and its job count")
    pj_sub.add_parser("new", help="start a project").add_argument("name")
    pj_move = pj_sub.add_parser("move", help="put a job in a project ('' = no project)")
    pj_move.add_argument("job", help="CHARACTER/JOB_ID")
    pj_move.add_argument("name")
    dc = sub.add_parser("docs", help="the wiki: list its pages, print one, or --search words")
    dc.set_defaults(fn=cmd_docs)
    dc.add_argument("page", nargs="?", help="page name, e.g. Guide")
    dc.add_argument("--search", nargs="+", help="words to find in every page")
    rd = sub.add_parser("redraw", help="redraw a piece of concept art as pixel art by placing pixels (made for agents)")
    rd.set_defaults(fn=cmd_redraw)
    rds = rd.add_subparsers(dest="sub", required=True)
    rds.add_parser("list", help="every redraw")
    r = rds.add_parser("start", help="open a redraw of a picture, or of one box inside it")
    r.add_argument("image"); r.add_argument("name")
    r.add_argument("--width", type=int, required=True); r.add_argument("--height", type=int, required=True)
    r.add_argument("--box", type=int, nargs=4, metavar=("LEFT", "TOP", "RIGHT", "BOTTOM"))
    r.add_argument("--colours", type=int, default=16, help="colours fitted to the piece when no palette is given")
    r.add_argument("--palette", help="a preset name, or hex colours separated by commas")
    r.add_argument("--rough", action="store_true", help="start from the piece shrunk onto the palette")
    r = rds.add_parser("draw", help="apply drawing ops from a JSON file")
    r.add_argument("name"); r.add_argument("ops", help="JSON file holding a list of ops")
    r = rds.add_parser("view", help="write the side-by-side picture")
    r.add_argument("name"); r.add_argument("dest"); r.add_argument("--tile", action="store_true")
    r = rds.add_parser("finish", help="mark it done and write the PNG")
    r.add_argument("name"); r.add_argument("--out")
    rds.add_parser("undo", help="take back the last draw").add_argument("name")
    r = rds.add_parser("colours", help="add colours to the end of the palette")
    r.add_argument("name"); r.add_argument("colours", nargs="+", help="hex colours like #2a7fd4")
    r = rds.add_parser("job", help="make a job from a redraw, for review")
    r.add_argument("name"); r.add_argument("character", help="the new job's name")
    r.add_argument("--kind", choices=("sprite", "tileset"), default="sprite")
    r.add_argument("--asset-type", default="prop"); r.add_argument("--job-id")
    r.add_argument("--tile", type=int, help="tile size in px for a tileset"); r.add_argument("--project")
    r = rds.add_parser("anchor", help="open a redraw of a job's anchor, for an agent to draw as pixel art")
    r.add_argument("character"); r.add_argument("job_id")
    r.add_argument("--width", type=int); r.add_argument("--height", type=int, help="default: the profile's sprite height")
    r.add_argument("--colours", type=int, help="default: the profile's colour count")
    r.add_argument("--palette", help="hex list or a preset name"); r.add_argument("--rough", action="store_true")
    r.add_argument("--name", help="the redraw's name; made from the job's when left out")
    r = rds.add_parser("to-anchor", help="make a redraw a job's anchor (the old one is kept as a take), for review")
    r.add_argument("name"); r.add_argument("--character"); r.add_argument("--job-id", dest="job_id")

    cu = sub.add_parser("cleanup", help="one clean-up tool on any picture, no job: remove_background, pixelize, reduce_colours, resize")
    cu.set_defaults(fn=cmd_cleanup)
    cu.add_argument("tool", choices=("remove_background", "pixelize", "reduce_colours", "resize"))
    cu.add_argument("source", help="the picture to read (PNG, JPEG or WebP); it is not changed")
    cu.add_argument("dest", help="where to write the result (.png)")
    cu.add_argument("--colours", type=int, default=16, help="pixelize, reduce_colours: how many colours (2 to 64)")
    cu.add_argument("--palette", help="pixelize, reduce_colours: a palette preset name instead of a colour count")
    cu.add_argument("--height", type=int, help="pixelize: sprite height in pixels when the picture has no pixel grid")
    cu.add_argument("--scale", type=int, default=2, help="resize: 2 to 8 enlarges, -2 to -8 shrinks, whole steps only")
    tg = sub.add_parser("tags", help="show a job's tags, replace them (list the new ones), or --clear them")
    tg.set_defaults(fn=cmd_tags)
    tg.add_argument("job", help="CHARACTER/JOB_ID")
    tg.add_argument("tags", nargs="*", help="the new tags; none = just show")
    tg.add_argument("--clear", action="store_true", help="remove every tag")
    ps = sub.add_parser("project-style", help="read or edit art direction and defaults for the jobs folder")
    ps.set_defaults(fn=cmd_project_style)
    ps.add_argument("--project", help="that project's own guide instead of the shared one")
    changes = ps.add_mutually_exclusive_group()
    changes.add_argument("--set", type=Path, metavar="FILE", help="patch fields from a UTF-8 JSON file")
    changes.add_argument("--clear", action="store_true", help="clear the project style guide")
    pp = sub.add_parser("project-palette", help="show or change the project palette for new jobs")
    pp.set_defaults(fn=cmd_project_palette)
    pp.add_argument("--project", help="that project's own palette instead of the shared one")
    pp_changes = pp.add_mutually_exclusive_group()
    pp_changes.add_argument("--import", dest="import_file", type=Path, metavar="FILE", help="read a .gpl, .hex, or image palette")
    pp_changes.add_argument("--clear", action="store_true", help="clear the palette default for future jobs")
    pr = sub.add_parser("project-references", help="manage the project's local image references")
    pr.set_defaults(fn=cmd_project_references)
    refs = pr.add_subparsers(dest="sub", required=True)
    refs.add_parser("list", help="list image references").add_argument("--all", action="store_true", help="include archived")
    add_ref = refs.add_parser("add", help="copy an image into the reference library")
    add_ref.add_argument("image", type=Path)
    edit_ref = refs.add_parser("edit", help="change a reference's details")
    edit_ref.add_argument("reference_id")
    for entry in (add_ref, edit_ref):
        entry.add_argument("--name")
        entry.add_argument("--collection")
        entry.add_argument("--notes")
    refs.add_parser("archive", help="hide a reference and keep its image").add_argument("reference_id")
    refs.add_parser("restore", help="return an archived reference to the library").add_argument("reference_id")
    refs.add_parser("path", help="print a reference image's local path").add_argument("reference_id")
    cp = sub.add_parser("comfy", help="ComfyUI connection and templates").add_subparsers(dest="sub", required=True)
    cc = cp.add_parser("check", help="connect and validate exported templates")
    cc.add_argument("--url", default=DEFAULT_URL)
    cc.add_argument("--template", help="only this slot")
    cc.set_defaults(fn=cmd_comfy_check)

    # character
    cmd("anchor", cmd_anchor, "generate (or import) the anchor still a character is built from",
        JOB, PROFILE, SEED,
        (("--describe",), {"help": "what the asset looks like"}),
        (("--image",), {"help": "import this image instead of generating"}),
        (("--asset-type",), {"choices": ("character", "creature", "prop", "item"),
                              "help": "defaults to the saved job type, or character for new jobs"}),
        (("--style-ref",), {"help": "approved hero job (<character>/<job_id>) to copy the art style from"}),
        (("--project-reference",), {"metavar": "ID", "help": "use one active project library image to guide the art style"}),
        (("--style-set",), {"metavar": "ID,ID[,ID]", "help": "2-3 project library images; the anchor uses the style they share"}))
    cmd("sheet-import", cmd_sheet_import, "use YOUR character sheet (views side by side, any background) as anchor + facings",
        (("image",), {}), JOB,
        (("--views",), {"required": True, "help": "facing of each figure left to right, e.g. S,SE,E,N (S becomes the anchor)"}),
        (("--subject",), {"default": "character", "help": "what SAM 3 should cut out, e.g. 'hare character'"}),
        (("--style",), {"help": "set the job's art style too (pixel, painted, anime, comic)"}),
        (("--no-mirror",), {"action": "store_true", "help": "don't flip missing W/SW/NW from E/SE/NE"}))
    cmd("approve", cmd_approve, "mark a stage approved after you've looked at it (anchor, facings, ortho)",
        (("stage",), {}), JOB)
    cmd("unapprove", cmd_unapprove, "take an approval back: the stage returns to review, nothing is deleted",
        (("stage",), {}), JOB)
    cmd("facings", cmd_facings, "generate the other 7 facings from the approved anchor",
        JOB, PROFILE, SEED,
        (("--only",), {"help": "re-roll just these, e.g. NW,SW"}),
        (("--mirror",), {"choices": ("auto", "none"), "default": "auto", "help": "mirror a drifting facing from its partner"}),
        (("--diagonals",), {"choices": ("nearest", "multi"), "default": "nearest"}))
    cmd("action", cmd_action, "render one action clip for one facing now (no queue)",
        JOB, PROFILE, FACING, ACTION, SEED,
        (("--seconds",), {"type": float, "default": 2.0}),
        (("--mode",), {"choices": ("fl2va", "i2v"), "default": "fl2va"}))
    cmd("animate", cmd_animate, "queue many facings x actions at once (W/NW/SW mirrored from E/NE/SE)",
        JOB, PROFILE,
        (("--actions",), {"required": True, "help": "comma list, e.g. idle,walk"}),
        (("--facings",), {"help": "comma list (default: all 8)"}),
        (("--seconds",), {"type": float, "default": 2.0}),
        (("--no-mirror",), {"action": "store_true", "help": "render W/NW/SW instead of mirroring"}),
        (("--motion",), {"help": "use this library motion instead of H3 [experimental]"}),
        (("--method",), {"choices": ("tara", "flow"), "default": "flow", "help": "with --motion"}),
        (("--estimate",), {"action": "store_true", "help": "print how many renders and how long; queue nothing"}))
    from .prompts.styles import STYLES
    cmd("style", cmd_style, "art style of this job: " + ", ".join(f"{k} ({v['label']})" for k, v in STYLES.items()),
        JOB, (("style",), {"choices": tuple(STYLES)}))
    cmd("palette", cmd_palette, "the job's one palette (all facings and actions share it): show, rebuild, load a file",
        JOB, PROFILE,
        (("--file",), {"help": "load colours from .gpl (Aseprite/GIMP/Lospec), .hex/.txt or an image"}),
        (("--rebuild",), {"action": "store_true", "help": "build it again from the anchor + facing stills"}),
        (("--preset",), {"help": "a named palette: pico8, gameboy, db16, sweetie16, endesga32, c64, zx, cga, waffle_fantasy, waffle_dungeon"}),
        (("--unlock",), {"action": "store_true", "help": "forget it; the next pixelize builds a new one"}),
        (("--apply",), {"action": "store_true", "help": "queue every existing clip to be re-pixelized with it (no rendering)"}))
    cmd("writer", cmd_writer, "who writes the creative prompt text for this job: template (default) or ai (Qwen3-VL 4B)",
        JOB, (("mode",), {"choices": ("template", "ai")}))
    cmd("prompts", cmd_prompts, "show template vs AI motion text for one action (renders nothing)",
        JOB, ACTION)
    cmd("mirror", cmd_mirror, "make a facing by flipping its partner's finished pixel art (e.g. W from E)",
        JOB, PROFILE, FACING, ACTION, (("--source",), {"choices": FACINGS, "help": "default: the mirror partner"}))
    cmd("bridge", cmd_bridge, "in-between pose of two images (a 1 s clip's middle frame)",
        JOB, FACING, ACTION, SEED,
        (("--a",), {"required": True}), (("--b",), {"required": True}),
        (("--name",), {"default": "bridge"}), (("--method",), {"choices": ("video", "image"), "default": "video"}))
    cmd("fill-between", cmd_fill_between, "generate the pose between a timeline frame and the next one, and insert it",
        JOB, FACING, ACTION, SEED, (("--frame",), {"required": True, "help": "frame id from the timeline, e.g. 003.png"}),
        (("--set",), {"default": "12f", "choices": ("12f", "24f")}))
    cmd("prompt", cmd_prompt, "show or edit the prompt behind one generated image, then re-roll it",
        JOB, (("--file",), {"required": True, "help": "image inside the job, e.g. 02_facings/NE.png"}),
        (("--set",), {"help": "new prompt text for the next generation of that file"}),
        (("--from-file",), {"help": "read the new prompt from a UTF-8 text file"}),
        (("--clear",), {"action": "store_true", "help": "go back to the built prompt"}))
    cmd("export-character", cmd_export_character, "one .aseprite (a tag per animation) + atlas for the whole job",
        JOB, PROFILE, (("--set",), {"default": "12f", "choices": ("12f", "24f")}),
        (("--include-failed",), {"action": "store_true", "help": "also ship animations that failed QA"}),
        (("--max-size",), {"type": int, "default": 4096, "help": "atlas page limit in px (default 4096)"}),
        (("--mirror",), {"choices": ("pack", "flip"), "default": "pack",
                         "help": "flip: leave exact W/NW/SW mirrors out of the atlas; the engine flips E/NE/SE"}),
        (("--pot",), {"action": "store_true", "help": "power-of-two atlas pages"}),
        (("--extrude",), {"type": int, "default": 0, "help": "repeat sprite edges 0-4 px (bilinear / mip maps)"}))
    cmd("showcase", cmd_showcase, "GIF to show people: turnaround through the facings, then every action in all its facings",
        JOB, PROFILE, (("--size",), {"type": int, "default": 512, "help": "square size in px"}),
        (("--set",), {"default": "12f", "choices": ("12f", "24f")}))
    cmd("export-character-status", cmd_character_export_status,
        "check the last character bundle for changed inputs or files", JOB, PROFILE)
    cmd("export-item-status", cmd_item_export_status, "check the last item bundle for changed inputs or files", JOB, PROFILE)
    cmd("export-effect-status", cmd_effect_export_status, "check the last effect bundle for changed inputs or files", JOB)
    cmd("archive", cmd_archive, "move a job to jobs/_archive (reversible: unarchive)", JOB)
    cmd("unarchive", cmd_unarchive, "move an archived job back into the job list",
        (("job",), {"metavar": "CHAR/JOB", "help": "the archived job as <character>/<job_id>"}))
    cmd("style-check", cmd_style_check, "compare one asset and its processed clips with the project style", JOB)
    cmd("texture", cmd_texture, "seamless tileable textures: set up, --generate, --retile, --approve, --export, --to-tileset",
        JOB, (("--describe",), {"help": "what it is, e.g. 'mossy cobblestone ground'"}),
        (("--tile-size",), {"type": int, "help": "16 24 32 48 64 96 128 256 512"}),
        (("--variants",), {"type": int}), (("--colours",), {"type": int, "help": "pixel art palette size"}),
        (("--style",), {"choices": ("pixel", "painted", "anime", "comic")}), SEED,
        (("--shared-edges",), {"choices": ("on", "off"), "help": "variants take variant 1's border so any two fit side by side"}),
         (("--surface-maps",), {"choices": ("on", "off"), "help": "export a height and a normal map per tile (they tile too)"}),
         (("--surface-strength",), {"type": float, "help": "how steep the normal map reads (0.25-16, default 2)"}),
        (("--match",), {"help": "character job whose palette the tiles take, e.g. knight/k1 ('' = none)"}),
        (("--match-style",), {"choices": ("on", "off"), "help": "also use that character's anchor as a style reference"}),
        (("--match-extra",), {"type": int, "help": "colours the tiles may add to that palette (0-8, default 4; 0 = strict)"}),
        (("--only",), {"help": "re-roll these variants, e.g. 2,4"}),
        (("--generate",), {"action": "store_true"}), (("--retile",), {"action": "store_true"}),
        (("--approve",), {"action": "store_true", "help": "only after a human looked at the variants"}),
        (("--export",), {"action": "store_true"}), (("--to-tileset",), {"action": "store_true"}))
    cmd("transition", cmd_transition, "terrain transition: two approved seamless textures -> 16-tile corner tileset with rules",
        (("--a",), {"required": True, "help": "first texture job, e.g. grass/t1"}),
        (("--b",), {"required": True, "help": "second texture job, e.g. dirt/t1"}),
        (("--names",), {"help": "terrain names, e.g. grass,dirt (default: the job names)"}),
        (("--name",), {"help": "tileset name (default: <a>_<b>)"}), (("--job-id",), {"help": "default: transition"}),
        (("--tile-size",), {"type": int}), (("--roughness",), {"type": float, "default": 0.5, "help": "0 straight .. 1 ragged border"}),
        SEED, (("--variant-a",), {"type": int, "default": 1}), (("--variant-b",), {"type": int, "default": 1}),
        (("--kind",), {"choices": ("corner", "blob", "edge"), "default": "corner", "help": "corner: 16 tiles; blob: 47 + plain (48); edge: 16 path tiles (B is the path)"}),
        (("--band",), {"type": float, "help": "darker lip on the lower terrain, px (default 1 for pixel art; 0 = none)"}))
    cmd("manifest", cmd_manifest, "write asset manifests (angles, foot points, maps, masters): one job, or all (migration)",
        (("--job",), {"help": "jobs/<character>/<job_id>; default: every job"}),
        (("--rebuild",), {"action": "store_true", "help": "rewrite manifests that already exist"}))

    # props
    cmd("ortho", cmd_ortho, "sprite stacking: back/right/top views of an approved prop anchor",
        JOB, SEED, (("--only",), {"help": "e.g. top,right"}))
    cmd("stack", cmd_stack, "sprite stacking: carve the 4 views into slices + turntable + rotations",
        JOB, PROFILE, (("--height",), {"type": int, "default": 24, "help": "number of slices"}),
        (("--layer-px",), {"type": int, "default": 1}),
        (("--walk-through",), {"metavar": "X,Z", "help": "stand point 0..1 across,depth: also write back + front layers"}),
        (("--no-walk-through",), {"action": "store_true", "help": "stop writing the walk-through layers"}))

    # video -> pixel art
    cmd("run", cmd_run, "whole video pipeline on an existing clip: extract, select, pixelize, qa, export",
        (("video",), {}), PROFILE, (("--character",), {"required": True}), ACTION, FACING,
        (("--job-id",), {}), (("--loop",), {"action": "store_true"}), (("--no-loop",), {"action": "store_true"}))
    cmd("extract", cmd_extract, "extract every frame of a clip into the job", (("video",), {}), JOB,
        (("--facing",), {"choices": FACINGS, "default": "S"}), (("--action",), {"default": "walk"}))
    cmd("sheet", cmd_sheet, "numbered contact sheet of a frame folder", (("dir",), {}), JOB, OPT_FACING, OPT_ACTION)
    cmd("select", cmd_select, "pick 12f/24f frame sets (start, end, key beats, in-betweens)", JOB, OPT_FACING, OPT_ACTION,
        (("--indices",), {"help": "manual: '1,6,11,17' or '24-48'"}), (("--frames",), {"type": int, "choices": (12, 24)}),
        (("--loop",), {"action": "store_true"}), (("--no-loop",), {"action": "store_true"}))
    cmd("pixelize", cmd_pixelize, "turn the selected frames into pixel art (one palette)", JOB, PROFILE,
        OPT_FACING, OPT_ACTION, (("--palette",), {"type": int, "help": "override max colours"}))
    cmd("views3d", cmd_views3d, "more than 8 views from a 3D model: --step model, then --step views", JOB,
        (("--step",), {"choices": ("model", "views"), "default": "views"}),
        (("--count",), {"type": int, "choices": (16, 24, 32), "default": 16}),
        (("--plan",), {"choices": ("biped", "animal", "monster")}),
        (("--note",), {"help": "extra words for the 3D steps, e.g. 'six legs'"}),
        (("--only",), {"metavar": "YAW,YAW", "help": "re-roll these views"}),
        (("--seed",), {"type": int}))
    cmd("sway", cmd_sway, "a looping wind sway for a prop (trees, banners; CPU, no render)", JOB,
        (("--facing",), {"choices": FACINGS, "help": "default: every generated facing"}),
        (("--strength",), {"type": float, "help": "0-1, how far the top moves (default 0.5)"}),
        (("--stiffness",), {"type": float, "help": "0-0.9, the bottom part that stays still (default 0.3)"}))
    cmd("shadows", cmd_shadows, "a floor shadow for every frame, cast from the sprite (CPU)", JOB, OPT_FACING, OPT_ACTION,
        (("--squash",), {"type": float, "help": "0.05-1, how flat (default 0.3)"}),
        (("--slant",), {"type": float, "help": "-2..2, lean; + to screen right (default 0.45)"}),
        (("--opacity",), {"type": float, "help": "0.05-1 (default 0.45)"}),
        (("--blur",), {"type": float, "help": "0-6 edge softness for non-pixel styles (default 1.2)"}),
        (("--light",), {"choices": ("afternoon", "midday", "morning", "evening", "grey_day", "lamp_left", "lamp_right"),
                        "help": "a light preset that sets all four; use the same one for a whole scene"}))
    cmd("comfy-nodes", cmd_comfy_nodes, "our pixel nodes for ComfyUI: install them or check what is installed",
        (("sub",), {"choices": ["install", "status"]}),
        (("--comfy",), {"help": "ComfyUI folder or its custom_nodes folder (default: SPRITEWAFFLE_COMFY_DIR)"}))
    cmd("sample", cmd_sample, "copy the sample knight into the jobs folder to try every tool without rendering")
    cmd("next", cmd_next, "the one next step for a character, in plain words", JOB)
    cmd("cast", cmd_cast, "every character, creature and animal at its game height; --out writes the chart PNG",
        (("--out",), {"help": "chart PNG path"}))
    cmd("describe", cmd_describe, "write the job's description from its anchor image (local vision model)", JOB,
        (("--seed",), {"type": int}))
    cmd("storage", cmd_storage, "disk use of the jobs folder; --delete-archived / --delete-backup / --delete-takes (permanent, needs --yes)",
        (("--delete-archived",), {"metavar": "CHAR/JOB"}), (("--delete-backup",), {"metavar": "NAME"}),
        (("--delete-takes",), {"metavar": "CHAR/JOB"}), (("--yes",), {"action": "store_true"}))
    cmd("maps", cmd_maps, "depth + normal maps for processed frames (Depth Anything V2 small, GPU)", JOB, OPT_FACING, OPT_ACTION)
    cmd("align-feet", cmd_align_feet, "build foot-aligned copies of the processed frames", JOB, PROFILE, OPT_FACING, OPT_ACTION)
    cmd("qa", cmd_qa, "check the pixel art and write report.json", JOB, PROFILE, OPT_FACING, OPT_ACTION)
    cmd("qa-review", cmd_qa_review, "read the saved QA findings for one action", JOB, OPT_FACING, OPT_ACTION)
    cmd("export", cmd_export, "PNG strip, sheet.json, GIF and .aseprite for one action", JOB, PROFILE, OPT_FACING,
        OPT_ACTION, (("--format",), {"choices": ("png", "aseprite", "both"), "default": "both"}))
    cmd("export-action-status", cmd_action_export_status, "check the PNG and Aseprite files for one action",
        JOB, PROFILE, OPT_FACING, OPT_ACTION)
    ep = cmd("timeline", cmd_timeline, "read or edit the timing, artwork, and order of one action",
             JOB, PROFILE, FACING, ACTION, (("--set",), {"default": "12f"}),
             (("--frame",), {"help": "frame ID, such as 001.png, copy-1, or insert-1"}))
    edits = ep.add_mutually_exclusive_group()
    edits.add_argument("--duration", type=int, help="frame duration in milliseconds")
    edits.add_argument("--reset-duration", action="store_true", help="restore the profile duration")
    edits.add_argument("--replace", metavar="PNG", help="replace the frame with a same-size PNG")
    edits.add_argument("--restore", action="store_true", help="restore the source image")
    edits.add_argument("--use-version", type=int, help="apply a saved replacement version")
    edits.add_argument("--duplicate", action="store_true", help="copy the frame and its edits")
    edits.add_argument("--insert", metavar="PNG", help="insert a same-size PNG after the frame")
    edits.add_argument("--insert-blank", action="store_true", help="insert a transparent frame after the frame")
    edits.add_argument("--remove", action="store_true", help="hide the frame from this timeline")
    edits.add_argument("--move-to", type=int, metavar="POSITION", help="move the frame to a zero-based position")
    edits.add_argument("--undo-order", action="store_true", help="undo the last frame order change")
    edits.add_argument("--redo-order", action="store_true", help="redo the last undone frame order change")
    edits.add_argument("--pixels", action="store_true", help="read exact RGBA bytes and the frame fingerprint")
    edits.add_argument("--paint", metavar="PATCH_JSON", help="save a pixel patch as a replacement version")
    edits.add_argument("--preview-reprocess", action="store_true", help="compare the current frame with local reprocessing")
    edits.add_argument("--apply-reprocess", metavar="FINGERPRINT", help="apply a matching reprocessed frame preview")
    ep.add_argument("--despill", choices=("profile", "all", "edge"), help="green spill cleanup for frame reprocessing")
    edits.add_argument("--preview-reposition", action="store_true", help="compare a frame with a whole-pixel shift")
    edits.add_argument("--apply-reposition", metavar="FINGERPRINT", help="apply a matching repositioned frame preview")
    ep.add_argument("--dx", type=int, help="horizontal offset in pixels (positive is right)")
    ep.add_argument("--dy", type=int, help="vertical offset in pixels (positive is down)")
    ep.add_argument("--reference", metavar="FRAME", help="match the foot point of a different frame in this set")
    ep.add_argument("--axes", choices=("vertical", "both"), help="foot alignment axes (default: vertical)")
    edits.add_argument("--playback", choices=("source", "loop", "once"), help="set playback mode and optional range")
    edits.add_argument("--save-tag", metavar="TAG_JSON", help="create or edit a named range from JSON")
    edits.add_argument("--remove-tag", metavar="TAG_ID", help="remove a named range by ID")
    edits.add_argument("--pose", action="append", choices=tuple(POSE_MARKER_TYPES), metavar="MARKER",
                       help="replace the selected frame's pose markers, repeating for each marker")
    edits.add_argument("--clear-poses", action="store_true", help="clear the selected frame's pose markers")
    ep.add_argument("--range-start", help="first frame ID for --playback")
    ep.add_argument("--range-end", help="last frame ID for --playback")

    # motion library
    mp = sub.add_parser("motion", help="[experimental] library of approved driving clips").add_subparsers(dest="sub", required=True)
    ma = mp.add_parser("add", help="add a job's rendered clip")
    ma.add_argument("name")
    ma.add_argument("--job", required=True)
    ma.add_argument("--facing", required=True, choices=FACINGS)
    ma.add_argument("--action", required=True)
    ma.add_argument("--notes")
    ma.add_argument("--method", choices=("flow", "tara"), help="recommended transfer for this motion")
    mp.add_parser("approve", help="approve a motion for use").add_argument("name")
    mq = mp.add_parser("mannequin", help="render 3D mannequin driving clips into the library (review)")
    mq.add_argument("--action", required=True, choices=("idle", "walk", "run", "jump", "attack"))
    mq.add_argument("--facings", help="comma list, default S")
    mq.add_argument("--body", choices=("adult", "chibi"), default="adult")
    mq.add_argument("--elevation", type=float, default=0.0, help="camera degrees above the horizon")
    mp.add_parser("list", help="list motions")
    for spp in mp.choices.values():
        spp.set_defaults(fn=cmd_motion)
    cmd("transfer", cmd_transfer, "[experimental] TARA: render an action from a library motion", JOB, PROFILE,
        FACING, ACTION, SEED, (("--motion",), {"required": True}),
        (("--size",), {"type": int, "default": 768}), (("--steps",), {"type": int, "default": 8}))
    cmd("flow", cmd_flow, "[experimental] pixel-exact: move the facing's pixels with a library motion",
        JOB, PROFILE, FACING, ACTION, (("--motion",), {"required": True}))

    # services
    qp = sub.add_parser("queue", help="background task queue").add_subparsers(dest="sub", required=True)
    qa = qp.add_parser("add", help="queue one stage")
    qa.add_argument("stage")
    qa.add_argument("--job", required=True)
    qa.add_argument("--profile")
    qa.add_argument("--after", help="task ids, comma separated")
    qa.add_argument("--arg", action="append", help="key=value (JSON values allowed), repeatable")
    qpl = qp.add_parser("pipeline", help="queue one action: render -> select -> pixelize -> qa -> export")
    qpl.add_argument("--job", required=True)
    qpl.add_argument("--facing", required=True, choices=FACINGS)
    qpl.add_argument("--action", required=True)
    qpl.add_argument("--profile")
    qpl.add_argument("--no-generate", action="store_true", help="re-process the existing clip only")
    qpl.add_argument("--arg", action="append", help="action args key=value, e.g. seconds=2")
    qpl.add_argument("--motion", help="[experimental] library motion instead of an H3 render")
    qpl.add_argument("--method", choices=("tara", "flow"), default="tara")
    qp.add_parser("list", help="list tasks").add_argument("--status", choices=("queued", "running", "done", "failed", "cancelled"))
    qp.add_parser("cancel", help="cancel a queued task").add_argument("id")
    qp.add_parser("retry", help="queue a failed task again").add_argument("id", help="task id, or 'failed' for every failed task")
    qc = qp.add_parser("clear", help="remove finished tasks")
    qc.add_argument("--failed", action="store_true", help="failed ones too")
    qc.add_argument("--only-failed", action="store_true", help="only the failed ones")
    for spp in qp.choices.values():
        spp.set_defaults(fn=cmd_queue)
    cmd("worker", cmd_worker, "run queued tasks (the web UI runs one itself)",
        (("--gpu",), {"type": int, "default": 1}), (("--cpu",), {"type": int, "default": 2}),
        (("--once",), {"action": "store_true", "help": "drain the queue and exit"}),
        (("--force",), {"action": "store_true", "help": "take over a live worker's lock"}))
    cmd("ui", cmd_ui, "start the web app on http://127.0.0.1:<port>", (("--port",), {"type": int, "default": 8765}))
    cmd("mcp", cmd_mcp, "MCP server on stdio (for agents)", (("--root",), {"help": "project folder (default: auto)"}))
    return ap


KNOWN_ERRORS = (FileNotFoundError, FileExistsError, ValueError, RuntimeError, KeyError)


def main(argv=None) -> int:
    args = build().parse_args(argv)
    try:
        return args.fn(args) or 0
    except Exception as e:
        from .comfy.client import ComfyError
        if args.debug or not isinstance(e, KNOWN_ERRORS + (ComfyError,)):
            raise
        msg = e.args[0] if isinstance(e, KeyError) and e.args else e
        print(f"error: {msg}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
