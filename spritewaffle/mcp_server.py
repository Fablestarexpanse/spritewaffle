"""SpriteWaffle MCP server (stdio): generate, animate, status, approve.

Tools only queue work; the queue worker runs inside this process unless another worker (the web
UI or `spritewaffle worker`) already holds the queue. Approval stays a human decision: the
approve tool is for relaying a yes the human gave after looking at the output.
"""

import io
import json
import time
from pathlib import Path

from mcp.server.fastmcp import FastMCP, Image
from PIL import Image as PILImage
from pydantic import StrictInt

from . import paths
from .core import generate as gen
from .core import job_palette, project, project_references as references
from .core.job import Job
from .core.profile import resolve
from .core.queue import Queue, Worker
from .prompts import builder, styles

ORDER = ("S", "E", "N", "W", "SE", "NE", "NW", "SW")


def build(base: str | Path | None = None) -> tuple[FastMCP, Queue]:
    base = (Path(base) if base else paths.jobs()).resolve()
    base.mkdir(parents=True, exist_ok=True)
    q = Queue(base)
    mcp = FastMCP("spritewaffle", instructions=(
        "Turns a character description into game-ready pixel-art sprite sets via the local ComfyUI. "
        "Order: generate(stage='anchor') -> show the anchor to the human -> approve('anchor') only after "
        "they say yes -> generate(stage='facings') -> human approves -> approve('facings') -> animate(...) "
        "per facing/action. Use status(wait_seconds=...) to wait for one job, or wait_for(task_ids) for tasks across jobs, and include_images to see "
        "results. Hero asset first: make and approve one hero, then pass its job as style_ref for others."))

    def job_for(character: str, job_id: str) -> Job:
        root = (base / character / job_id).resolve()
        if base not in root.parents or not (root / "job.json").exists():
            raise ValueError(f"no job {character}/{job_id}")
        return Job(root)

    def thumb(p: Path, size: int = 512) -> Image:
        im = PILImage.open(p).convert("RGBA")
        im.thumbnail((size, size), PILImage.NEAREST)
        buf = io.BytesIO()
        im.save(buf, "PNG")
        return Image(data=buf.getvalue(), format="png")

    def open_tasks(job: Job | None = None) -> list[dict]:
        ts = q.list()
        if job:
            ts = [t for t in ts if Path(t["job"]).resolve() == job.root]
        return [t for t in ts if t["status"] in ("queued", "running")]

    @mcp.tool()
    async def studio(operation: str, character: str | None = None, job_id: str | None = None,
                     parameters: dict | None = None, body: dict | None = None, query: dict | None = None) -> dict:
        """Run a named local studio operation using the browser's validation.

        Pass operation='operations' to list supported operations, methods, and paths.
        Supply character and job_id together for a job operation. Other path parameters
        are named in the operation path. Writes take a JSON body. Calls never start a worker.
        """
        from .studio import OPERATIONS, invoke

        if operation == "operations":
            return {"result": {name: {"method": method, "path": path} for name, (method, path) in OPERATIONS.items()}}
        params = dict(parameters or {})
        if character is not None or job_id is not None:
            if not character or not job_id or params.keys() & {"char", "jid"}:
                raise ValueError("Supply character and job_id together or as explicit path parameters.")
            params.update(char=character, jid=job_id)
        return {"result": await invoke(base, operation, parameters=params, body=body, query=query)}

    @mcp.tool()
    def generate(character: str, stage: str = "anchor", description: str | None = None,
                 job_id: str | None = None, asset_type: str | None = None, style_ref: str | None = None,
                 image: str | None = None, seed: int | None = None, only: list[str] | None = None,
                 style: str | None = None, profile: str | None = None, project_reference_id: str | None = None,
                 project_reference_ids: list[str] | None = None, project: str | None = None) -> dict:
        """Queue a still-image stage.

        stage='anchor': creates the job when job_id is omitted. Needs `description` (or `image`, a path
        to import). asset_type: character | creature | prop | item. Omit it to keep the saved job type.
        style_ref: an approved hero as
        'character/job_id' (or an image path) to draw this asset in the hero's style.
        project_reference_id selects one active project library image instead of style_ref. Item anchors
        take only colour cues from either reference and draw the described object on its own.
        project_reference_ids: 2-3 project library images used together; the anchor takes the style
        they share (instead of one picture's), e.g. three characters drawn in the game's style.
        stage='facings': needs an approved anchor; `only` re-rolls specific facings, e.g. ['SW'].
        style (anchor and sheet): pixel, painted, anime, or comic. Omit style and profile to use the
        project defaults on new assets. Pass profile='' for built-in sizes.
        stage='sheet': import the human's own character sheet: image=<path>, only=<facing of each figure
        left to right, e.g. ['S','SE','E','N']>, description=<what to cut out, e.g. 'hare character'>.
        project: the project a new job belongs to (see `projects`); new jobs use its style guide and palette.
        Returns the job and queued task ids; call status(...) to follow progress."""
        if stage not in ("anchor", "facings", "sheet"):
            raise ValueError("stage must be 'anchor', 'facings' or 'sheet'")
        existing = job_for(character, job_id) if job_id else None
        asset_type = gen.anchor_asset_type(existing, asset_type) if existing else asset_type or "character"
        if project_reference_id is not None:
            if stage != "anchor":
                raise ValueError("A project reference can only be selected for the anchor stage.")
            gen.anchor_reference(base, project_reference_id, description=description, asset_type=asset_type,
                                 image=image, style_ref=style_ref)
        if project_reference_ids:
            if stage != "anchor":
                raise ValueError("A style set can only be used for the anchor stage.")
            gen.style_set(base, project_reference_ids, description=description, asset_type=asset_type, image=image,
                          style_ref=style_ref, project_reference_id=project_reference_id)
        inputs = {"project": project} if project and not existing else {}
        if stage != "facings" and style:
            inputs["style"] = styles.get(style)["name"]
        if stage != "facings" and profile is not None:
            resolve(profile)
            inputs["profile"] = profile or None
        if stage == "sheet":
            if not image or not only:
                raise ValueError("sheet: pass image=<sheet path> and only=<facing of each figure, left to right>")
            job = existing or Job.create(character, base=base, asset_type=asset_type, **inputs)
            args = {"image": image, "views": only, "subject": description or "character"}
        elif stage == "anchor":
            builder.asset(asset_type)
            job = existing or Job.create(character, base=base, asset_type=asset_type, **inputs)
            args = {"describe": description, "image": image, "seed": seed, "asset_type": asset_type,
                    "project_reference_id": project_reference_id,
                    **({"project_reference_ids": list(project_reference_ids)} if project_reference_ids else {})}
            if style_ref:
                ref = base / style_ref if "/" in style_ref and not Path(style_ref).exists() else Path(style_ref)
                args["style_ref"] = str(ref)
        else:
            if existing is None:
                raise ValueError("facings needs job_id")
            job = existing
            args = {"seed": seed, "only": only}
        if job_id and inputs:
            with job.mutate() as meta:
                meta["inputs"].update(inputs)
        t = q.submit(job.root, stage, {k: v for k, v in args.items() if v is not None},
                     profile=job.read_meta()["inputs"].get("profile"))
        return {"character": character, "job_id": job.root.name, "tasks": [t["id"]]}

    @mcp.tool()
    def animate(character: str, job_id: str, facing: str, action: str, seconds: float = 2.0,
                seed: int | None = None, reprocess_only: bool = False, motion: str | None = None,
                method: str = "tara") -> dict:
        """Queue an action for one facing: transition pose -> H3 clip -> frame selection -> pixelize ->
        QA -> export (PNG strip, .aseprite with tag, GIF). Needs approved facings.
        facing: S E N W SE NE NW SW. action: idle walk run attack jump.
        reprocess_only=True re-runs selection..export on the existing clip without a new render.
        motion=<approved library motion> (EXPERIMENTAL): transfer that clip's motion with TARA instead of
        rendering with H3; check identity_drift in status and fall back to H3 when it warns.
        method='flow' (with motion): pixel-exact transfer by optical flow, no render, identity exact,
        but it can only move the facing's existing pixels (no turns, no unseen parts)."""
        job = job_for(character, job_id)
        if facing not in ORDER:
            raise ValueError(f"facing must be one of {ORDER}")
        if action not in builder.ACTIONS and job.read_meta()["inputs"].get("prompt_writer") != "ai":
            builder.action_spec(action)                       # raises with the list of presets
        if not reprocess_only and job.read_meta()["stages"].get("facings", {}).get("status") != "approved":
            raise ValueError("facings are not approved yet; show them to the human first")
        if motion:
            from .core import motion as motion_lib
            m = motion_lib.get(motion, base)
            if m["status"] != "approved":
                raise ValueError(f"motion '{motion}' is not approved")
            args = {**({"seed": seed} if seed is not None else {})}
        else:
            args = {"seconds": seconds, **({"seed": seed} if seed is not None else {})}
        if method not in ("tara", "flow"):
            raise ValueError("method must be 'tara' or 'flow'")
        ts = q.submit_action_pipeline(job.root, facing, action, profile=job.read_meta()["inputs"].get("profile"),
                                      generate=not reprocess_only, motion=motion,
                                      method=method, **args)
        return {"character": character, "job_id": job_id, "tasks": [t["id"] for t in ts]}

    @mcp.tool()
    def export_character(character: str, job_id: str, frame_set: str = "12f", include_failed: bool = False,
                         max_size: int = 4096, mirror: str = "pack", pot: bool = False, extrude: int = 0) -> dict:
        """Bundle every QA-passed animation of a job into ONE .aseprite (a tag per facing x action, so
        Unity's Aseprite Importer makes one clip each) plus atlas pages. Defaults to a
        4096 px page limit and packed facings. Mirror 'flip' allows supported engine flips.
        Include_failed explicitly opts into frames with failed QA. pot: power-of-two pages; extrude:
        repeat sprite edges 0-4 px for bilinear filtering / mip maps. Returns files and skipped actions."""
        from .core.profile import resolve
        from .export import character as char_export
        job = job_for(character, job_id)
        prof = resolve(job.read_meta()["inputs"].get("profile"))
        out = char_export.export(job.root, job.stage_dir("06_export") / "character", character, prof.fps, frame_set,
                                 require_pass=not include_failed, max_size=max_size, mirror=mirror, profile=prof,
                                 pot=pot, extrude=extrude)
        job.set_stage("export:character", "done", **{k: out[k] for k in ("animations", "skipped", "mode", "colours")})
        return out

    @mcp.tool()
    def character_export_status(character: str, job_id: str) -> dict:
        """Check the latest character bundle for changed processing, alignment, or export files."""
        from .core.profile import resolve
        from .export import character as char_export
        job = job_for(character, job_id)
        profile = resolve(job.read_meta()["inputs"].get("profile"))
        return char_export.export_status(job.root, job.root / "06_export" / "character", profile.fps, profile=profile)

    @mcp.tool()
    def align_feet(character: str, job_id: str, facing: str | None = None, action: str | None = None) -> dict:
        """Queue a local rebuild of foot-aligned copies. Omit facing and action to align the whole job."""
        job = job_for(character, job_id)
        args = {key: value for key, value in (("facing", facing), ("action", action)) if value is not None}
        task = q.submit(job.root, "align", args, profile=job.read_meta()["inputs"].get("profile"))
        return {"tasks": [task["id"]]}

    @mcp.tool()
    def more_views(character: str, job_id: str, step: str = "views", count: int = 16, plan: str | None = None,
                   note: str | None = None, only: list[float] | None = None) -> dict:
        """More than 8 views from a 3D model (characters, creatures, animals). step='model' builds the
        TRELLIS.2 model from the approved anchor (plan: biped | animal | monster; default from the asset
        type); step='views' draws the in-between views of a count-view set (16, 24, 32) from it, left in
        review as stage 'views' (show them to the human; approve with stage 'views'). note: extra words for
        both steps (e.g. 'six legs', 'the tail curls up'). only: re-roll these yaws."""
        job = job_for(character, job_id)
        if step not in ("model", "views"):
            raise ValueError("step must be 'model' or 'views'")
        args = {k: v for k, v in (("plan", plan), ("note", note), ("count", count), ("only", only)) if v is not None}
        stage = "views_model" if step == "model" else "views"
        task = q.submit(job.root, stage, args, profile=job.read_meta()["inputs"].get("profile"))
        return {"tasks": [task["id"]]}

    @mcp.tool()
    def describe_anchor(character: str, job_id: str) -> dict:
        """Queue writing the job's description from its anchor image (local Qwen3-VL), e.g. after an
        import left it empty. Replaces the current description."""
        job = job_for(character, job_id)
        task = q.submit(job.root, "describe", {}, profile=job.read_meta()["inputs"].get("profile"))
        return {"tasks": [task["id"]]}

    @mcp.tool()
    def estimate_animate(character: str, job_id: str, facings: list[str], actions: list[str], mirror: bool = True,
                         motion: str | None = None, method: str = "tara") -> dict:
        """How many renders and roughly how long (seconds) an animate batch would take, before queueing it.
        Uses this machine's recent task times. Also: queue_eta for the work already queued."""
        job = job_for(character, job_id)
        return q.estimate_animate(job.root, facings, actions, job.read_meta()["inputs"].get("profile"), mirror, motion, method)

    @mcp.tool()
    def queue_eta() -> dict:
        """Roughly how many seconds of queued work are left (GPU tasks one at a time)."""
        return q.eta()

    @mcp.tool()
    def comfy_nodes(action: str = "status", comfy_dir: str | None = None) -> dict:
        """Our pixel nodes for ComfyUI (Pixelize, Remove Background, Save Sprite with alpha), for running our
        workflows inside ComfyUI. action: status | install. comfy_dir: the ComfyUI folder or its custom_nodes
        folder (default SPRITEWAFFLE_COMFY_DIR). Install only when the user asked; ComfyUI needs a restart after."""
        from . import comfy_nodes as cn
        if action not in ("status", "install"):
            raise ValueError("action is status or install")
        return cn.install(comfy_dir) if action == "install" else cn.status(comfy_dir)

    @mcp.tool()
    def install_sample() -> dict:
        """Copy the shipped sample knight (anchor, 8 directions, idle + walk clips) into the jobs folder as
        knight/sample, for trying every tool without rendering. Never overwrites."""
        from . import sample
        return sample.install(base)

    @mcp.tool()
    def next_step(character: str, job_id: str) -> dict:
        """The one next step for a character in plain words, and the call that does it (core/guide.py). An
        'approve_and_run' step needs the human's approval first: show them the picture, then approve and run."""
        from .core import guide
        return guide.next_step(job_for(character, job_id), q.list())

    @mcp.tool()
    def mannequin_motions(action: str, facings: list[str], body: str = "adult", elevation: float = 0.0) -> dict:
        """Render 3D mannequin driving clips (CPU, ~8 s each) into the motion library, in review for the human.
        action: idle | walk | run | jump | attack; facings: S SE E NE N NW W SW; body: adult | chibi;
        elevation: camera degrees above the horizon. Named <action>_<facing>_3d; recommended transfer TARA."""
        from .core import motion as motion_lib
        return {"motions": motion_lib.make_mannequin(action, facings, body, elevation, base)}

    @mcp.tool()
    def wind_sway(character: str, job_id: str, facing: str | None = None, strength: float | None = None,
                  stiffness: float | None = None) -> dict:
        """Queue a looping wind sway for a prop (trees, banners, grass; CPU, no render): the approved facing
        bends side to side, most at the top. Writes the 'sway' action (12f and 24f, looping) for `facing`, or
        every generated facing. strength 0-1 (default 0.5; the top moves up to 8% of the height), stiffness
        0-0.9 (default 0.3; the bottom part that stays still, e.g. a trunk). Left in review for the human."""
        job = job_for(character, job_id)
        args = {k: v for k, v in (("facing", facing), ("strength", strength), ("stiffness", stiffness)) if v is not None}
        task = q.submit(job.root, "sway", args, profile=job.read_meta()["inputs"].get("profile"))
        return {"tasks": [task["id"]]}

    @mcp.tool()
    def floor_shadows(character: str, job_id: str, squash: float | None = None, slant: float | None = None,
                      opacity: float | None = None, facing: str | None = None, action: str | None = None,
                      light: str | None = None, blur: float | None = None) -> dict:
        """Queue a floor shadow for every frame (CPU), cast from the sprite onto the floor at its feet.
        squash 0.05-1 (how flat), slant -2..2 (lean; + to screen right), opacity 0.05-1. Saved as NNN_shadow.png
        next to each frame; the character export writes a full-cell <name>_shadows.png sheet.
        light: a preset that sets all of them (afternoon, midday, morning, evening, grey_day, lamp_left,
        lamp_right); use the same light on every job of a scene. blur 0-6: edge softness (pixel art stays hard)."""
        job = job_for(character, job_id)
        if light is not None:
            from .core import shadows as shadowmod
            if light not in shadowmod.LIGHTS:
                raise ValueError(f"light must be one of {', '.join(shadowmod.LIGHTS)}")
        args = {k: v for k, v in (("squash", squash), ("slant", slant), ("opacity", opacity), ("facing", facing),
                                  ("action", action), ("light", light), ("blur", blur)) if v is not None}
        task = q.submit(job.root, "shadows", args, profile=job.read_meta()["inputs"].get("profile"))
        return {"tasks": [task["id"]]}

    @mcp.tool()
    def cast_heights(image: bool = False) -> dict:
        """Every character, creature and animal at its in-game height in pixels, with warnings (e.g. a cat as
        tall as a knight). image=True also writes the chart PNG and returns its path."""
        from .core import cast
        es = cast.entries(base)
        out = {"entries": es, "warnings": cast.warnings(es)}
        if image and es:
            out["chart"] = str(cast.render(base, base / "_cast_chart.png"))
        return out

    @mcp.tool()
    def disk_use() -> dict:
        """Sizes of active jobs (with their kept takes), archived jobs, backups and the queue, biggest first."""
        from .core import storage
        return storage.usage(base)

    @mcp.tool()
    def unarchive_job(id: str) -> dict:
        """Move an archived job ('character/job', as disk_use lists it under archived) back into the job
        list. Refuses when a job with that name is already there. Nothing is deleted."""
        from .core import storage
        return storage.restore_archived(id, base)

    @mcp.tool()
    def delete_storage(kind: str, id: str, confirm: bool = False) -> dict:
        """PERMANENT delete, only after the human said yes to this exact item. kind: archived
        ('character/job' under _archive) | backup (a folder in _backup) | takes ('character/job': its kept
        re-rolls). Active jobs cannot be deleted here: archive them first. Pass confirm=True."""
        from .core import storage
        if not confirm:
            raise ValueError("permanent delete: ask the human, then pass confirm=True")
        if kind == "archived":
            return storage.delete_archived(id, base)
        if kind == "backup":
            return storage.delete_backup(id, base)
        if kind == "takes":
            char, _, jid = id.partition("/")
            return storage.delete_takes(job_for(char, jid))
        raise ValueError("kind must be archived, backup or takes")

    @mcp.tool()
    def lighting_maps(character: str, job_id: str, facing: str | None = None, action: str | None = None) -> dict:
        """Queue depth + normal maps (Depth Anything V2 small on the GPU) for every pixelized clip, or
        one facing/action. Written next to each frame as NNN_depth.png / NNN_normal.png and listed in
        the manifest."""
        job = job_for(character, job_id)
        tasks = q.submit_maps(job.root, job.read_meta()["inputs"].get("profile"), facing, action)
        return {"tasks": [t["id"] for t in tasks]}

    @mcp.tool()
    def export_action(character: str, job_id: str, facing: str, action: str, format: str = "both") -> dict:
        """Export processed frames for one facing and action. Format is png, aseprite, or both."""
        from .core import stages
        from .core.profile import resolve
        job = job_for(character, job_id)
        return stages.export(job, resolve(job.read_meta()["inputs"].get("profile")), facing, action, format)

    @mcp.tool()
    def item_export_status(character: str, job_id: str) -> dict:
        """Check the last item export against its current views, profile settings, and files."""
        from .core import item
        job = job_for(character, job_id)
        return item.export_status(job, resolve(job.read_meta()["inputs"].get("profile")))

    @mcp.tool()
    def effect_export_status(character: str, job_id: str) -> dict:
        """Check the last effect export against its saved clip, processing settings, and files."""
        from .core import effect
        return effect.export_status(job_for(character, job_id))

    @mcp.tool()
    def action_export_status(character: str, job_id: str, facing: str, action: str) -> dict:
        """Check the PNG and Aseprite exports of one facing and action for changed or missing files."""
        from .core import stages
        from .core.profile import resolve
        job = job_for(character, job_id)
        return stages.export_status(job, resolve(job.read_meta()["inputs"].get("profile")), facing, action)

    @mcp.tool()
    def animation_timeline(character: str, job_id: str, facing: str, action: str, frame_set: str = "12f") -> dict:
        """Read the effective frames and timing of one processed animation."""
        from .core import timeline
        from .core.profile import resolve
        job = job_for(character, job_id)
        directory = timeline.directory(job.root, facing, action, frame_set)
        return timeline.describe(job.root, directory, resolve(job.read_meta()["inputs"].get("profile")).fps(action))

    @mcp.tool()
    def timeline_pixels(character: str, job_id: str, facing: str, action: str, frame: str,
                        frame_set: str = "12f", include_pixels: bool = False) -> dict:
        """Read the frame fingerprint, cell size, palette, and optionally base64 row-major RGBA bytes."""
        from .core import timeline
        job = job_for(character, job_id)
        directory = timeline.directory(job.root, facing, action, frame_set)
        return timeline.describe_pixels(job.root, directory, frame, include_pixels=include_pixels)

    @mcp.tool()
    def preview_frame_reprocess(character: str, job_id: str, facing: str, action: str, frame: str,
                                frame_set: str = "12f", despill: str = "profile", include_png: bool = False) -> dict:
        """Compare one retained frame locally. Optionally include the two images as base64 PNGs."""
        from .core import frame_repair, timeline

        job = job_for(character, job_id)
        directory = timeline.directory(job.root, facing, action, frame_set)
        return frame_repair.preview(job.root, directory, frame, despill=despill, include_png=include_png)

    @mcp.tool()
    def preview_frame_reposition(character: str, job_id: str, facing: str, action: str, frame: str,
                                 frame_set: str = "12f", dx: StrictInt = 0, dy: StrictInt = 0,
                                 reference: str | None = None, axes: str = "vertical", include_png: bool = False) -> dict:
        """Compare a whole-pixel shift or align to a different frame's foot point."""
        from .core import frame_repair, timeline

        job = job_for(character, job_id)
        directory = timeline.directory(job.root, facing, action, frame_set)
        return frame_repair.preview_reposition(job.root, directory, frame, dx=dx, dy=dy, reference=reference,
                                                axes=axes, include_png=include_png)

    @mcp.tool()
    def edit_timeline_frame(character: str, job_id: str, facing: str, action: str, operation: str,
                            frame: str | None = None, frame_set: str = "12f",
                            duration_ms: int | None = None, png_path: str | None = None,
                            version: int | None = None, position: int | None = None,
                            fingerprint: str | None = None, pixels: list[list[StrictInt]] | None = None,
                            playback: dict | None = None, tag_id: str | None = None, tag: dict | None = None,
                            despill: str = "profile", dx: StrictInt = 0, dy: StrictInt = 0,
                            reference: str | None = None, axes: str = "vertical",
                            pose_markers: list[str] | None = None) -> dict:
        """Playback takes a mode (source, loop, once) and optional start_frame and end_frame IDs.
        Paint takes a fingerprint and [x, y, r, g, b, a] rows. Move uses a zero-based position.
        Insert takes a PNG path and inserts after frame. Insert_blank adds a transparent frame.
        Remove hides a frame. Undo and redo reverse sequence edits.
        Save_tag takes name, start_frame, end_frame, loop in tag, with a tag_id to update.
        Remove_tag uses tag_id. Reprocess applies a comparison with its fingerprint and despill mode.
        Reposition applies a comparison with its fingerprint, plus dx and dy or a reference and axes.
        Pose replaces the selected frame's markers with pose_markers. An empty list clears them."""
        from .core import timeline
        job = job_for(character, job_id)
        directory = timeline.directory(job.root, facing, action, frame_set)
        value = duration_ms
        if operation in ("replace", "insert"):
            if not png_path:
                raise ValueError("Pass the PNG path in png_path.")
            with Path(png_path).open("rb") as stream:
                value = stream.read(timeline.MAX_IMAGE_BYTES + 1)
        elif operation == "activate":
            value = version
        elif operation == "move":
            value = position
        elif operation == "paint":
            value = {"fingerprint": fingerprint, "pixels": pixels}
        elif operation == "reprocess":
            value = {"fingerprint": fingerprint, "despill": despill}
        elif operation == "reposition":
            value = {"fingerprint": fingerprint, "dx": dx, "dy": dy, "reference": reference, "axes": axes}
        elif operation == "playback":
            value = playback
        elif operation == "save_tag":
            value = tag
        elif operation == "pose":
            value = pose_markers
        target = tag_id if operation in timeline.TAG_OPERATIONS else frame
        selected = timeline.update(job.root, directory, target, operation, value)
        return animation_timeline(character, job_id, facing, action, frame_set) | timeline.selected_result(operation, selected)

    @mcp.tool()
    def showcase(character: str, job_id: str, size: int = 512) -> dict:
        """GIF for showing the character to people: a turnaround through its facings, then each saved
        action with all its facings playing in a compass grid. Returns the file path."""
        from .core.profile import resolve
        from .export import showcase as sc
        job = job_for(character, job_id)
        return sc.for_job(job, resolve(job.read_meta()["inputs"].get("profile")), size=max(256, min(1024, size)))

    @mcp.tool()
    def stack(character: str, job_id: str, height: int = 24, regenerate_views: bool = True,
              seed: int | None = None, front: dict | None = None) -> dict:
        """Sprite stacking for a rigid prop/vehicle (approved anchor = front view): queue orthographic
        back/right/top views, then carve them into `height` horizontal slices + turntable GIF + an
        8-angle rotation sheet. regenerate_views=False rebuilds from existing views (CPU only, seconds).
        Hollow shapes come out solid; the left side mirrors the right.
        front: {"x": 0..1, "z": 0..1}, where a character stands inside the prop (an arch, a chair): the export
        also writes back and front layers per rotation (draw back, the character, then front) and feet_px, the
        pixel to put the feet at per angle. x, z are fractions of the top view <name>_top.png (x left to
        right, z top to bottom = back to front); look at it first, the prop can run either way. {} turns it off."""
        job = job_for(character, job_id)
        if front is not None:
            from .stack import stage as stack_stage
            stack_stage.set_front(job, front.get("x"), front.get("z"))
        if regenerate_views and job.read_meta()["stages"].get("anchor", {}).get("status") != "approved":
            raise ValueError("the anchor is not approved yet; show it to the human first")
        ts = q.submit_stack_pipeline(job.root, profile=job.read_meta()["inputs"].get("profile"),
                                     views=regenerate_views, height=height, seed=seed)
        return {"character": character, "job_id": job_id, "tasks": [t["id"] for t in ts]}

    @mcp.tool()
    def animate_all(character: str, job_id: str, actions: list[str], facings: list[str] | None = None,
                    mirror: bool = True, seconds: float = 2.0) -> dict:
        """Queue many facings x actions at once (default: all 8 facings). With mirror=True, W/NW/SW
        are flipped from E/NE/SE (exact pixels, no render). Needs approved facings."""
        job = job_for(character, job_id)
        facings = facings or list(ORDER)
        bad = [f for f in facings if f not in ORDER]
        if bad:
            raise ValueError(f"unknown facings {bad}")
        if job.read_meta()["inputs"].get("prompt_writer") != "ai":
            for a in actions:
                builder.action_spec(a)
        if job.read_meta()["stages"].get("facings", {}).get("status") != "approved":
            raise ValueError("facings are not approved yet; show them to the human first")
        ts = q.submit_animate(job.root, facings, actions, profile=job.read_meta()["inputs"].get("profile"),
                              mirror=mirror, seconds=seconds)
        return {"character": character, "job_id": job_id, "tasks": len(ts), "task_ids": [t["id"] for t in ts],
                "mirrored": sorted({t["args"]["facing"] for t in ts if t["stage"] == "mirror"})}

    @mcp.tool()
    def projects(action: str = "list", project_name: str | None = None, character: str | None = None,
                 job_id: str | None = None) -> dict:
        """Projects group jobs inside the jobs folder (the app's sidebar shows one at a time).
        list: every project with its job count, plus how many jobs have no project.
        create: add `project_name`. move: put character/job_id into `project_name` ('' = no project)."""
        if action == "list":
            return project.summary(base)
        if action == "create" and project_name:
            return {"name": project.add(base, project_name)}
        if action == "move" and character and job_id and project_name is not None:
            return {"project": project.move_job(job_for(character, job_id), project_name)}
        raise ValueError("Use action='list', 'create' with project_name, or 'move' with character, job_id and project_name")

    @mcp.tool()
    def help(query: str | None = None, page: str | None = None, limit: int = 8) -> dict:
        """The SpriteWaffle wiki. query: the sections that hold every word (best first). page: that page's
        full Markdown. Neither: the page names. Start with page='Guide' for "what do you want to make"."""
        from .core import help as wiki
        if page:
            return {"page": page, "text": wiki.read(page)}
        return {"pages": wiki.pages(), "results": wiki.search(query, limit) if query else []}

    @mcp.tool()
    def fill_between(character: str, job_id: str, facing: str, action: str, frame: str, frame_set: str = "12f",
                     seed: int | None = None) -> dict:
        """Queue an in-between: one short GPU clip between timeline frame `frame` and the frame after it (the
        first frame after the last), pixelized like its neighbours and inserted after `frame`. Use it where
        a motion jumps. Frame ids come from animation_timeline. Returns the task id for wait_for; the human
        should look at the new frame, and Undo in the timeline removes it."""
        job = job_for(character, job_id)
        task = q.submit(job.root, "fill", {"facing": facing, "action": action, "frame": frame, "frame_set": frame_set,
                                           **({"seed": seed} if seed is not None else {})},
                        profile=job.read_meta()["inputs"].get("profile"))
        return {"task_id": task["id"], "stage": "fill", "after": frame}

    @mcp.tool()
    def redraw(action: str, name: str | None = None, image: str | None = None, width: int | None = None,
               height: int | None = None, box: list[int] | None = None, colours: int = 16,
               palette: list[str] | str | None = None, rough: bool = False, ops: list[dict] | None = None,
               out: str | None = None, add: list[str] | None = None, character: str | None = None,
               kind: str = "sprite", asset_type: str = "prop", job_id: str | None = None,
               tile: int | None = None, project: str | None = None) -> dict | list:
        """Redraw a piece of concept art as real pixel art, placing the pixels yourself. Nothing is generated.
        action: start (image = file path, name, width, height = the canvas size the user wants; box =
        [left, top, right, bottom] picks one piece of the picture; palette = hex list or preset name, else
        `colours` are fitted to the piece; rough=true starts from the piece shrunk onto the palette, else the
        canvas starts clear), draw (ops, all or none), read, finish (writes result.png, and `out` if given),
        list, undo (takes back the last draw call), add_colours (add = hex list, appended to the palette; a
        fitted palette can miss a small accent colour), to_job (character = the new job's name; kind sprite
        makes a job of asset_type with the redraw as its anchor, waiting for a person to approve; kind tileset
        makes a tileset job from it, `tile` px square), anchor_start (character, job_id = an existing job: opens a
        redraw of its anchor with the green keyed away; width, height, colours default to the job's game
        profile; changes nothing in the job), to_anchor (name; makes the redraw that job's anchor, the old one
        kept as a take, waiting for a person to approve; character, job_id only to pick another job). Ops: {op:rows, y, x, rows:[...]} one character per pixel: the palette index 0-9 then a-z, '.'
        clears, a space leaves the pixel; {op:set,x,y,c}; {op:line,x1,y1,x2,y2,c}; {op:rect,x,y,w,h,c,fill};
        {op:fill,x,y,c}; {op:replace,from,to}; {op:mirror,axis:x|y}; {op:clear}. Every reply holds the canvas
        as rows and the palette key. After each draw call redraw_view and compare with the concept; take the
        size and palette from the user, never from grids or swatches drawn inside the concept art."""
        from .core import redraw as tool
        if action == "list":
            return tool.list_all(base)
        if action == "start":
            return tool.start(image, name, width, height, box=box, colours=colours, palette=palette, rough=rough, base=base)
        if action == "draw":
            return tool.draw(name, ops, base)
        if action == "read":
            return tool.read(name, base)
        if action == "finish":
            return tool.finish(name, out, base)
        if action == "undo":
            return tool.undo(name, base)
        if action == "add_colours":
            return tool.add_colours(name, add, base)
        if action == "anchor_start":
            options = {"width": width, "height": height, "palette": palette, "name": name}
            return tool.anchor_start(character, job_id, rough=rough, base=base,
                                     **{k: v for k, v in options.items() if v is not None},
                                     **({"colours": colours} if colours != 16 else {}))
        if action == "to_anchor":
            return tool.anchor_use(name, character, job_id, base)
        if action == "to_job":
            return tool.to_job(name, character, kind, asset_type=asset_type, job_id=job_id, tile=tile, project=project, base=base)
        raise ValueError("action: start, draw, read, undo, add_colours, finish, to_job, anchor_start, to_anchor or list")

    @mcp.tool()
    def redraw_view(name: str, tile: bool = False) -> Image:
        """The side-by-side picture of a redraw: the concept crop, your canvas enlarged (clear pixels show
        as a checker), then the canvas at true size. tile=true repeats it 3 x 3 to check that edges meet."""
        from io import BytesIO
        from .core import redraw as tool
        buffer = BytesIO()
        tool.view(name, tile, base).save(buffer, "PNG")
        return Image(data=buffer.getvalue(), format="png")

    @mcp.tool()
    def cleanup_image(tool: str, image: str, out: str, colours: int = 16, palette: str | None = None,
                      height: int | None = None, scale: int = 2) -> dict:
        """One clean-up tool on any picture on disk; no job, nothing generated. tool: remove_background (flat
        background to transparent), pixelize (back onto a pixel grid with few colours; give `height` when the
        picture has no grid), reduce_colours (same size, `colours` 2-64 or a `palette` preset name), resize
        (`scale` 2..8 enlarges, -2..-8 shrinks, whole steps). Writes a PNG to `out`; `image` is never changed."""
        from .core import cleanup_tools
        return cleanup_tools.run_file(image, out, tool, colours=colours, palette=palette, height=height, scale=scale)

    @mcp.tool()
    def tags(character: str, job_id: str, tags: list[str] | None = None) -> dict:
        """Free tags on a job, for finding it later (the app's search matches them). Leave `tags` out to read;
        pass a list to replace them ([] clears). Lower-cased; at most 12 tags of 32 letters."""
        job = job_for(character, job_id)
        return {"tags": project.job_tags(job.read_meta()) if tags is None else project.set_tags(job, tags)}

    @mcp.tool()
    def project_style(action: str = "get", style: dict | None = None, project_name: str | None = None) -> dict:
        """Get or patch the jobs folder's style guide. Actions are get, set, and clear.
        Set accepts default_style, default_profile, target_engine, and art_direction.
        New jobs inherit omitted defaults and save a snapshot alongside their asset metadata.
        project_name: that project's own guide (clear makes it use the shared guide again)."""
        if action == "get":
            return project.style(base, project_name)
        if action == "set" and style is not None:
            return project.set_style(base, style, project_name)
        if action == "clear":
            return project.set_style(base, None, project_name)
        raise ValueError("Use action='get', action='set' with a style object, or action='clear'")

    @mcp.tool()
    def project_palette(action: str = "get", colours: list[str] | None = None, file: str | None = None,
                        project_name: str | None = None) -> dict:
        """Read or set the master palette used by future jobs. Set takes #RRGGBB colours.
        Import takes a local palette file and clear removes the default for future jobs.
        project_name: that project's own palette (clear makes it use the shared one again)."""
        if action == "get":
            return {"colours": project.palette(base, project_name)}
        if action == "set" and colours is not None:
            return {"colours": project.set_palette(base, colours, project_name)}
        if action == "import" and file:
            return {"colours": project.set_palette(base, job_palette.load_file(file), project_name)}
        if action == "clear":
            return {"colours": project.set_palette(base, None, project_name)}
        raise ValueError("Use get, set with colours, import with file, or clear")

    @mcp.tool()
    def palette(character: str, job_id: str, action: str = "get", colours: list[str] | None = None,
                preset: str | None = None) -> dict:
        """Read the effective asset palette. Set provides an asset override as #RRGGBB colours.
        Preset uses a named palette (pico8, gameboy, db16, sweetie16, endesga32, c64, zx, cga,
        waffle_fantasy, waffle_dungeon). Unlock clears the override, revealing the saved project
        palette or automatic fitting. Re-pixelize the clips afterwards (reprocess) to apply it."""
        job = job_for(character, job_id)
        if action == "preset" and preset:
            from .pixel import presets
            job_palette.save(job, presets.get(preset), f"preset {presets.label(preset)}")
        elif action == "set" and colours is not None:
            job_palette.save(job, colours, "job override")
        elif action == "unlock":
            job_palette.clear(job)
        elif action != "get":
            raise ValueError("Use get, set with colours, preset with a preset name, or unlock")
        return job_palette.current(job, resolve(job.read_meta()["inputs"].get("profile"))) or {}

    @mcp.tool()
    def tileset(character: str, job_id: str, operation: str = "inspect", path: str | None = None,
                grid: dict | None = None, tile: int | None = None, solid: bool = True,
                revision: str | None = None, terrain: dict | None = None,
                vertices: list[list[str | None]] | None = None, frames: list[dict] | None = None,
                overrides: dict | None = None, override_atlas: str | None = None, allow_unknown: bool = False,
                module: dict | None = None, shape: dict | None = None, properties: dict | None = None,
                weight: float | None = None) -> dict:
        """Import, inspect, edit, preview, or export a local PNG tileset.

        Import takes a local path and grid with tile_width, tile_height, margin and spacing.
        Collision takes a zero-based tile ID and solid true or false. Pass a revision to guard edits.
        Optional shape for a solid tile: {"shape": full | half_bottom | half_top | slope_up | slope_down |
        slope_up_low | slope_up_high | slope_down_low | slope_down_high} or {"points": [[x, y], ...]} in
        tile pixels (top-left origin), plus "one_way": true for jump-through platforms.
        Properties takes a tile ID and properties {name: bool | int | float | text}; {} clears them.
        Weight takes a tile ID and weight: how often Tiled picks it among tiles that fit the same place
        (random brush, terrain fill), exported as the tile's probability. 1 is normal, 0 never; null resets.
        Terrain takes colors (named terrains) and tiles (ID keys with NW, NE, SE, SW names or null).
        Animation takes a tile ID and ordered frames with tile and duration_ms. Pass [] to clear.
        Preview resolves cells from a rectangular vertex lattice of terrain names or null.
        It accepts manual cell overrides and their atlas binding from a saved map.
        Module takes a module object with name, start, and end atlas corner IDs.
        Stamp takes a module object with name, cell, vertices, and optional overrides,
        override_atlas, and revision. It returns overrides for the map draft.
        Export-module takes a saved module name and optional pivot [x, y] in the module argument.
        Export writes the PNG and two metadata files to the job's 06_export/tileset folder.
        """
        from .core import tileset as workspace

        if operation == "import":
            if not path or grid is None:
                raise ValueError("Import requires a local PNG path and grid.")
            job = workspace.create(base, character, job_id)
            return workspace.import_file(job, Path(path), grid)
        job = job_for(character, job_id)
        if operation == "inspect":
            return workspace.inspect(job)
        if operation == "collision":
            return workspace.collision(job, tile, solid, revision, shape)
        if operation == "properties":
            return workspace.properties(job, tile, properties or {}, revision)
        if operation == "weight":
            return workspace.probability(job, tile, weight, revision)
        if operation == "export":
            return workspace.export(job)
        if operation == "terrain":
            return workspace.update_terrain(job, terrain, revision)
        if operation == "animation":
            return workspace.update_animation(job, tile, frames, revision)
        if operation == "preview":
            return workspace.preview(job, vertices, revision, allow_unknown=allow_unknown,
                                     overrides=overrides, override_atlas=override_atlas)
        if operation == "module":
            options = module or {}
            return workspace.save_module(job, options.get("name"), options.get("start"), options.get("end"), revision)
        if operation == "stamp":
            options = module or {}
            return workspace.stamp(job, options.get("name"), options.get("cell"), options.get("vertices"),
                                   options.get("overrides"), options.get("override_atlas"), options.get("revision", revision))
        if operation == "export-module":
            from .core import tile_module_export
            options = module or {}
            return tile_module_export.export(job, options.get("name"), options.get("pivot"), options.get("revision", revision))
        raise ValueError("Choose import, inspect, collision, terrain, animation, preview, module, stamp, export-module, or export.")

    @mcp.tool()
    def tilemap(character: str, job_id: str, operation: str = "list", map_id: str | None = None,
                name: str | None = None, vertices: list[list[str | None]] | None = None,
                revision: str | None = None, tileset_revision: str | None = None,
                overrides: dict | None = None, override_atlas: str | None = None,
                objects: list[dict] | None = None, template_id: str | None = None,
                template: dict | None = None, placement: dict | None = None,
                allow_empty: bool = False, mix: bool | None = None, layers: list[dict] | None = None) -> dict | list[dict]:
        """Manage named terrain maps and reusable object templates in a tileset job.

        Save takes a name and a rectangular lattice of terrain names or null. Updates need
        the map ID and loaded revision. Export writes a portable ZIP to the job; it refuses
        unresolved cells unless allow_empty is true (they are then left empty).
        mix (save): true picks among terrain variants (tiles with the same corners) per cell by
        tile weight (tileset weight); false uses the first; omitted keeps the saved choice.
        layers (save): up to 4 extra tile layers above the terrain, [{"name": "Decor", "tiles": {"12": 5}}]
        (cell ID -> atlas tile ID), bottom first; [] removes them, omitted keeps them. They export as
        extra Tiled tile layers and LDtk Tiles layers.
        Overrides map row-major cell IDs to atlas tile IDs or null. An empty object clears
        overrides. Pass the loaded override_atlas to retain its source binding.
        Objects have an id, name, kind, cell, state, and list of named atlas states.
        Pass [] to clear them and retain each loaded atlas binding when updating.
        Templates lists reusable definitions. Save-template takes a template with name,
        kind, state, and states. Instantiate-template takes a template_id and placement
        with cell and optional state. It returns an object draft for the map's objects list.
        """
        from .core import object_templates
        from .core import tilemap as maps

        job = job_for(character, job_id)
        if operation == "list":
            return maps.list_maps(job)
        if operation == "load":
            return maps.load(job, map_id)
        if operation == "save":
            return maps.save(job, name, vertices, map_id, revision, tileset_revision,
                             overrides=overrides, override_atlas=override_atlas, objects=objects, mix=mix, layers=layers)
        if operation == "export":
            return maps.export(job, map_id, revision, tileset_revision, allow_empty=allow_empty)
        if operation == "templates":
            return object_templates.list_templates(job)
        if operation == "save-template":
            return object_templates.save(job, template)
        if operation == "instantiate-template":
            options = placement or {}
            return object_templates.instantiate(job, template_id, options.get("cell"), options.get("state"))
        raise ValueError("Choose list, load, save, export, templates, save-template, or instantiate-template.")

    @mcp.tool()
    def project_references(action: str = "list", reference_id: str | None = None, path: str | None = None,
                           fields: dict | None = None, include_archived: bool = False) -> dict:
        """Manage images in the local project's reference library. List hides archived images by default.
        Add takes a local path and optional name, collection, and notes in fields.
        Update takes a reference ID and fields to patch. Set archived=true to hide or false to restore.
        Use project_reference_image to look at a reference."""
        if action == "list":
            return {"references": references.list_all(base, include_archived)}
        if action == "add" and path:
            details = fields or {}
            if details.keys() - references.TEXT_LIMITS.keys():
                raise ValueError("Add fields are name, collection, and notes")
            return references.import_file(base, Path(path), **details)
        if action == "update" and reference_id and fields is not None:
            return references.update(base, reference_id, fields)
        raise ValueError("Use list, add with path, or update with reference_id and fields")

    @mcp.tool()
    def project_reference_image(reference_id: str) -> Image:
        """Show a preview of a local project reference by stable ID."""
        return thumb(references.image(base, reference_id, thumbnail=True))

    @mcp.tool()
    def camera_profile(action: str = "get", camera: dict | None = None, character: str | None = None,
                       job_id: str | None = None, project_id: str | None = None) -> dict:
        """Camera profile (elevation, framing, character_scale, light, background, border, style notes).
        Without character/job_id: the project's (jobs folder) profile; with them: one asset's override.
        action='get' reads; action='set' writes `camera` (only the fields to set; camera=None clears).
        Fields: camera_elevation_degrees, framing, character_scale, light_yaw, light_elevation,
        background_mode (green|black|transparent), canvas_border_px, style_notes."""
        from dataclasses import asdict

        from .core import camera as cam
        from .core import manifest
        if action not in ("get", "set"):
            raise ValueError("action must be 'get' or 'set'")
        if character and job_id:
            job = job_for(character, job_id)
            if action == "set":
                cam.set_asset(job, camera)
                manifest.refresh(job)
            return {"effective": cam.snapshot(job), "override": job.read_meta()["inputs"].get("camera")}
        if action == "set":
            cam.set_project(base, camera, project_id)
        return cam.project(base) | {"defaults": asdict(cam.CameraProfile())}

    @mcp.tool()
    def mirror_policy(character: str, job_id: str, policy: str, mirror_map: dict | None = None) -> dict:
        """Per-asset mirror policy: legacy (today's per-run choices, the default), none (never flip;
        use for asymmetric characters: shield arm, eyepatch, emblem), mirror_left_from_right (render S,
        N and the right-facing half, flip the left half), custom (mirror_map {"<view_index>": source})."""
        from .core import manifest
        return manifest.set_mirror_policy(job_for(character, job_id), policy, mirror_map)

    @mcp.tool()
    def style_check(character: str, job_id: str) -> dict:
        """Read-only comparison of an asset and processed clips against the current project style and palette."""
        from .qa import style_check as check
        return check.inspect(job_for(character, job_id))

    @mcp.tool()
    def manifest(character: str, job_id: str, rebuild: bool = False) -> dict:
        """The asset manifest (docs/MANIFEST.md): views by yaw, every frame's angle, foot point,
        colour/depth/normal/master paths and downscale record, camera snapshot, mirror policy."""
        from .core import manifest as mf
        job = job_for(character, job_id)
        if rebuild:
            mf.write(job)
        return mf.read(job)

    @mcp.tool()
    def texture(character: str, job_id: str = "t1", action: str = "status", description: str | None = None,
                tile_size: int | None = None, variants: int | None = None, colours: int | None = None,
                style: str | None = None, only: list[int] | None = None, seed: int | None = None,
                shared_edges: bool | None = None, surface_maps: bool | None = None,
                surface_strength: float | None = None, match: str | None = None,
                match_style: bool | None = None, match_extra: int | None = None) -> dict:
        """Seamless tileable textures (ground, walls, water). action: 'setup' (creates the job, saves
        settings), 'generate' (queues every variant, or `only` = 1-based variant numbers to re-roll),
        'retile' (queues re-cutting tiles at a new tile_size/colours, no render), 'status',
        'export' and 'to_tileset' (need the human's approval first: approve(character, job_id,
        'texture')). Each variant is seamed in code and gets a wrap score (about 1.0 = seamless).
        shared_edges: every variant takes variant 1's border (tone-matched, joined on least-visible cuts) so any
        two variants fit side by side; cross_score in the status is the worst join between different variants.
        surface_maps: export also writes a height and a normal map (OpenGL, green up) per tile and as sheets,
        estimated from the colour and seamless like the tile; surface_strength (0.25-16, default 2) sets the slope.
        match: 'character/job_id' (approved anchor) whose palette the tiles snap to, copied now ('' clears);
        match_style: also give the image model that character's anchor as a style reference (off by default);
        match_extra (0-8, default 4): colours the tiles may add for what that palette cannot draw, 0 = strict."""
        from .core import texture as tx
        root = base / character / job_id
        job = Job.open(root) if (root / "job.json").exists() else Job.create(character, job_id, base=base,
                                                                              asset_type=tx.TYPE, style=style or "pixel")
        if job.read_meta()["inputs"].get("asset_type") != tx.TYPE:
            raise ValueError(f"{character}/{job_id} is not a texture job")
        s = tx.configure(job, description=description, tile_size=tile_size, variants=variants, colours=colours, style=style,
                         shared_edges=shared_edges, surface_maps=surface_maps, surface_strength=surface_strength,
                         match=match, match_style=match_style, match_extra=match_extra)
        if action == "generate":
            if not s["description"]:
                raise ValueError("give a description first")
            t = q.submit(job.root, "texture", {"only": [int(x) - 1 for x in only]} if only else ({"seed": seed} if seed is not None else {}))
            return {"queued": t["id"], "settings": s}
        if action == "retile":
            return {"queued": q.submit(job.root, "texture_retile", {})["id"], "settings": s}
        if action == "export":
            return tx.export(job)
        if action == "to_tileset":
            return tx.to_tileset(job)
        rp = job.root / "02_facings" / "texture_report.json"
        return {"settings": s, "stage": job.read_meta()["stages"].get("texture"),
                "variants": json.loads(rp.read_text())["variants"] if rp.exists() else {}}

    @mcp.tool()
    def transition(a: str, b: str, names: list[str] | None = None, tile_size: int | None = None, roughness: float = 0.5,
                   seed: int = 0, variant_a: int = 1, variant_b: int = 1, name: str | None = None,
                   job_id: str | None = None, kind: str = "corner", band: float | None = None) -> dict:
        """Terrain transition: two approved seamless texture jobs ('character/job_id') -> a tileset job
        with the 16-tile corner set (every corner combination) and its corner terrain rules filled in,
        ready for the terrain map preview and Tiled export. roughness 0 (straight border) .. 1 (ragged).
        kind 'corner' (16 tiles), 'blob' (47 blob tiles + plain, painted in Tiled/Godot) or 'edge' (16 path
        tiles: b is the path on ground a, every N/E/S/W combination; painted in Tiled/Godot). band: darker
        lip on the lower terrain in px. Variants are 1-based."""
        from .core import transition as tr
        ja, jb = (job_for(*x.split("/", 1)) for x in (a, b))
        return tr.make(ja, jb, name, job_id, tuple(names) if names else None, tile_size, roughness, seed,
                       variant_a - 1, variant_b - 1, kind, band)

    @mcp.tool()
    def manifest_migrate(rebuild: bool = False, limit: int = 0) -> dict:
        """Write manifests for jobs that have none (rebuild=True: all). limit > 0 stops after that
        many writes, so very large projects can be migrated in batches."""
        from .core import manifest as mf
        counts, failed = {}, []
        for job, st in mf.migrate(base, rebuild=rebuild):
            k = st.split(":")[0]
            counts[k] = counts.get(k, 0) + 1
            if k == "failed":
                failed.append(f"{job.root.parent.name}/{job.root.name}: {st}")
            if limit and counts.get("written", 0) >= limit:
                break
        return {"counts": counts, "failed": failed[:50]}

    @mcp.tool()
    def prompt(character: str, job_id: str, file: str, text: str | None = None, clear: bool = False) -> dict:
        """Read or edit the prompt behind one generated still before re-rolling it. file is the
        image inside the job, e.g. '02_facings/NE.png' or '01_anchor/anchor.png'. Without text:
        returns the prompt last used ('used') and any saved edit ('custom'). With text: saves it as
        that file's prompt for its next generation (then re-roll it: generate(..., stage='facings',
        only=['NE']) or the anchor). clear=True goes back to the built prompt. A human still approves
        the result."""
        from .core import prompt_edit
        job = job_for(character, job_id)
        if clear:
            return prompt_edit.set_prompt(job, file, None)
        if text is not None:
            return prompt_edit.set_prompt(job, file, text)
        return prompt_edit.get(job, file)

    @mcp.tool()
    def approve(character: str, job_id: str, stage: str) -> dict:
        """Mark a stage approved ('anchor' or 'facings'). ONLY call this after the human has looked at
        the output (status with include_images) and said yes; never approve on your own judgement."""
        gen.approve(job_for(character, job_id), stage)
        return {"approved": stage}

    @mcp.tool()
    def unapprove(character: str, job_id: str, stage: str) -> dict:
        """Take an approval back when the human changes their mind: the stage returns to review. Nothing is
        deleted or re-drawn. Returns built_from_it: what was already made from that stage and should be
        looked at again."""
        return gen.unapprove(job_for(character, job_id), stage)

    @mcp.tool()
    def status(character: str | None = None, job_id: str | None = None, wait_seconds: float = 0,
               include_images: bool = False) -> list:
        """Without a job: list jobs and open queue tasks. With character+job_id: stage statuses,
        output file paths, facing drift, per-action QA verdicts, open/failed tasks.
        wait_seconds (max 900): block until this job has no queued or running tasks.
        include_images: also return the anchor / facings sheet / action previews as images."""
        if not (character and job_id):
            jobs = [{"character": p.parent.parent.name, "job_id": p.parent.name,
                     "stages": {k: v["status"] for k, v in json.loads(p.read_text())["stages"].items()}}
                    for p in sorted(base.glob("*/*/job.json"))]
            from .core import motion as motion_lib
            motions = [{k: m[k] for k in ("name", "status", "action", "facing", "frames", "method")} for m in motion_lib.list_all(base)]
            return [json.dumps({"jobs": jobs, "motions": motions, "open_tasks": open_tasks()}, indent=1)]
        job = job_for(character, job_id)
        deadline = time.time() + min(max(wait_seconds, 0), 900)
        while open_tasks(job) and time.time() < deadline:
            time.sleep(2)
        meta = job.read_meta()
        r = job.root
        fr = r / "02_facings" / "facings_report.json"
        from .core import stages
        actions = {}
        for d in sorted((r / "03_actions").glob("*/*")):
            if d.is_dir():
                key = f"{d.parent.name}/{d.name}"
                qa = stages.qa_review(job, d.parent.name, d.name)
                exp = r / "06_export" / d.parent.name / d.name
                actions[key] = {"qa": qa, "exports": sorted(str(p) for p in exp.glob("*/*") if p.suffix in (".png", ".aseprite", ".gif", ".json"))}
        failed = [t for t in q.list("failed") if Path(t["job"]).resolve() == r][-5:]
        st_dir = r / "06_export" / "stack"
        stack_out = sorted(str(p) for p in st_dir.glob("*")) if st_dir.is_dir() else []
        out = {"character": character, "job_id": job_id, "inputs": meta["inputs"],
               "stages": {k: v["status"] for k, v in meta["stages"].items()},
               "anchor": str(r / "01_anchor" / "anchor.png") if (r / "01_anchor" / "anchor.png").exists() else None,
               "facings": json.loads(fr.read_text())["facings"] if fr.exists() else {},
               "actions": actions, "open_tasks": [{k: t[k] for k in ("id", "stage", "status", "args")} for t in open_tasks(job)],
               "recent_failures": [{k: t[k] for k in ("id", "stage", "error")} for t in failed],
               "stack": stack_out}
        result: list = [json.dumps(out, indent=1, default=str)]
        if include_images:
            for p in [r / "01_anchor" / "anchor.png", r / "02_facings" / "facings_sheet.png"]:
                if p.exists():
                    result.append(thumb(p))
            for gif in sorted(r.glob("06_export/*/*/12f/*_preview.gif"))[:6]:
                result.append(thumb(gif, 256))
            for rot in sorted(r.glob("06_export/stack/*_rotations.png"))[:1]:
                result.append(thumb(rot, 1024))
        return result

    @mcp.tool()
    def tile_image(character: str, job_id: str, kind: str = "tileset", map_id: str | None = None,
                   max_size: int = 1024) -> Image:
        """See tile work as a picture (the other tile tools return data only).
        kind='tileset': the imported tile sheet. kind='map': a saved map drawn from that sheet (terrain,
        extra layers, objects in their active state; unresolved cells are transparent); needs map_id from
        tilemap(operation='list'). kind='texture': a texture job's first tile repeated 3 x 3 so seams show.
        The picture is shrunk to fit max_size (64 to 2048); it is never enlarged. Looking changes nothing."""
        import numpy as np
        from .core import texture as tx, tilemap as maps, tileset as workspace
        job = job_for(character, job_id)
        size = min(max(int(max_size), 64), 2048)
        if kind == "tileset":
            directory = workspace._workspace(job)
            record = workspace._read(directory)
            if record is None:
                raise ValueError("Import a tile sheet first.")
            picture = PILImage.open(io.BytesIO(workspace._export_image(directory, record)[1])).convert("RGBA")
        elif kind == "map":
            if not map_id:
                raise ValueError("kind='map' needs map_id (see tilemap(operation='list'))")
            picture = maps.render(job, map_id)
        elif kind == "texture":
            tile = job.root / "02_facings" / "tile_0.png"
            if not tile.exists():
                raise ValueError("no texture tile yet: queue texture(action='generate') and wait for it")
            picture = PILImage.fromarray(tx.tiled(np.array(PILImage.open(tile).convert("RGB")), 3, 3))
        else:
            raise ValueError("kind must be 'tileset', 'map' or 'texture'")
        picture.thumbnail((size, size), PILImage.NEAREST)
        buf = io.BytesIO()
        picture.save(buf, "PNG")
        return Image(data=buf.getvalue(), format="png")

    @mcp.tool()
    def wait_for(task_ids: list[str], timeout_seconds: float = 240) -> dict:
        """Block until every listed task has left the queue (done, failed or cancelled), or the timeout passes.
        The ids come from generate / animate / animate_all / stack / texture and may belong to different jobs
        (status(wait_seconds=...) waits on one job only). timeout_seconds is capped at 900; tasks keep running
        after a timeout. Returns finished (false on timeout) and each task's job, stage, status and error.
        Waiting approves nothing: show the results to the human before any approve()."""
        import re
        if not task_ids:
            raise ValueError("wait_for needs at least one task id")

        def read(tid: str) -> dict:
            if not isinstance(tid, str) or not re.fullmatch(r"[0-9a-f]{6,32}", tid):
                raise ValueError(f"no task {tid!r}")
            try:
                t = q.get(tid)
            except (OSError, ValueError):
                raise ValueError(f"no task {tid!r}") from None
            out = {"id": tid, "job": "/".join(Path(str(t["job"])).parts[-2:]), "stage": t["stage"], "status": t["status"]}
            if t.get("error"):
                out["error"] = t["error"]
            return out

        start = time.time()
        deadline = start + min(max(timeout_seconds, 0), 900)
        tasks = [read(t) for t in task_ids]
        while any(t["status"] in ("queued", "running") for t in tasks) and time.time() < deadline:
            time.sleep(1)
            tasks = [read(t) for t in task_ids]
        return {"finished": not any(t["status"] in ("queued", "running") for t in tasks),
                "waited_seconds": round(time.time() - start, 1), "tasks": tasks}

    return mcp, q


def main(base: str | None = None) -> None:
    mcp, q = build(base)
    worker = Worker(q)
    worker.start(standby=True)             # idle while the web UI or a CLI worker holds the queue
    try:
        mcp.run("stdio")
    finally:
        worker.stop()
