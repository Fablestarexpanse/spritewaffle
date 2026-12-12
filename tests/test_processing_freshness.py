from pathlib import Path

import pytest
from PIL import Image

from spritewaffle.core import job_palette, motion, stages
from spritewaffle.core.job import Job
from spritewaffle.core.profile import resolve
from spritewaffle.core.queue import Queue, Worker
from spritewaffle.export import character
from spritewaffle.frames import video
from synth import draw_sprite, render, write_clip


@pytest.fixture
def processed(tmp_path):
    job = Job.create("hero", "one", base=tmp_path)
    prof = resolve(None)
    job_palette.save(job, ["#13131c", "#584088", "#eec051"], "first palette")
    clip = tmp_path / "walk.mp4"
    write_clip(clip, frames=24)
    stages.extract(job, clip, "E", "walk")
    stages.select(job, "E", "walk")
    stages.pixel(job, prof, "E", "walk")
    stages.export(job, prof, "E", "walk")
    return job, prof


def test_palette_refresh_requires_processing_for_both_exports(processed, tmp_path):
    job, prof = processed
    out = tmp_path / "character"
    package = character.export(job.root, out, "hero", prof.fps, require_pass=False)
    original_package = Path(package["aseprite"]).read_bytes()
    original_action = (job.root / "06_export/E/walk/12f/walk_E_12f.aseprite").read_bytes()
    job_palette.save(job, ["#13131c", "#584088", "#eec051"], "renamed palette")
    assert stages.export_status(job, prof)["processing"]["status"] == "current"
    first = job.root / "03_actions/E/walk/raw.mp4"
    raw = first.read_bytes()
    job_palette.save(job, ["#151517", "#2d6472", "#dd7622"], "same size, new colours")
    status = stages.export_status(job, prof)
    assert status["processing"]["settings_changed"] == ["palette"]
    assert {entry["status"] for entry in status["formats"].values()} == {"stale"}
    assert character.export_status(job.root, out, prof.fps)["processing"]["E/walk"]["step"] == "pixelize"
    with pytest.raises(RuntimeError, match="Re-process"):
        stages.export(job, prof)
    with pytest.raises(RuntimeError, match="Re-process"):
        character.export(job.root, out, "hero", prof.fps, require_pass=False)
    assert Path(package["aseprite"]).read_bytes() == original_package
    assert (job.root / "06_export/E/walk/12f/walk_E_12f.aseprite").read_bytes() == original_action
    stages.pixel(job, prof, "E", "walk")
    assert stages.export_status(job, prof)["processing"]["status"] == "current"
    stages.export(job, prof)
    character.export(job.root, out, "hero", prof.fps, require_pass=False)
    assert character.export_status(job.root, out, prof.fps)["status"] == "current"
    assert first.read_bytes() == raw


def test_replaced_raw_clip_is_decoded_again_without_rendering(processed, tmp_path):
    job, prof = processed
    root = job.root / "03_actions/E/walk"
    selection = root / "selection_report.json"
    before = selection.read_bytes()
    (root / "raw.mp4").unlink()
    with pytest.raises(RuntimeError, match="Re-process"):
        stages.select(job, "E", "walk")
    assert selection.read_bytes() == before
    write_clip(root / "raw.mp4", frames=18, scale=7)
    check = stages.export_status(job, prof)["processing"]
    assert check["step"] == "extract"
    assert check["changed_inputs"] == ["03_actions/E/walk/raw.mp4"]
    with pytest.raises(RuntimeError, match="Re-process"):
        stages.pixel(job, prof, "E", "walk")
    q = Queue(tmp_path)
    tasks = q.submit_action_pipeline(job.root, "E", "walk", generate=False)
    assert [t["stage"] for t in tasks] == ["extract", "select", "pixelize", "qa", "export"]
    for t in tasks:
        Worker(q)._execute(t)
        assert q.get(t["id"])["status"] == "done", q.get(t["id"])["error"]
    assert len(video.list_frames(root / "extracted")) == 18
    assert stages.export_status(job, prof)["processing"]["status"] == "current"


def test_changed_selected_frame_requires_local_reprocessing(processed):
    job, prof = processed
    selection = job.root / "03_actions/E/walk/extracted"
    for frame in video.list_frames(selection):
        with Image.open(frame) as image:
            updated = image.copy()
        updated.putpixel((0, 0), (1, 255, 0))
        updated.save(frame)
    check = stages.export_status(job, prof)["processing"]
    assert check["step"] == "pixelize"
    assert check["changed_inputs"]
    assert all(name.startswith("03_actions/E/walk/extracted/") for name in check["changed_inputs"])


def test_explicit_per_clip_palette_and_interrupted_extraction(processed, monkeypatch):
    job, prof = processed
    stages.pixel(job, prof, "E", "walk", palette=4)
    stages.export(job, prof)
    job_palette.save(job, ["#151517", "#2d6472", "#dd7622"], "replacement")
    assert stages.export_status(job, prof)["processing"] == {"status": "current"}

    raw = job.root / "03_actions/E/walk/raw.mp4"
    before = raw.read_bytes()

    def interrupted(*args, **kwargs):
        raise OSError("the decoder stopped")

    with monkeypatch.context() as patch:
        patch.setattr(video, "extract", interrupted)
        with pytest.raises(OSError, match="decoder stopped"):
            stages.extract(job, raw, "E", "walk")
    assert stages.export_status(job, prof)["processing"]["step"] == "extract"
    with pytest.raises(RuntimeError, match="Re-process"):
        stages.export(job, prof)
    assert raw.read_bytes() == before
    stages.extract(job, raw, "E", "walk")
    stages.select(job, "E", "walk")
    stages.pixel(job, prof, "E", "walk", palette=4)
    assert stages.export_status(job, prof)["processing"] == {"status": "current"}


def test_mirror_tracks_source_processing_and_source_frames(processed, tmp_path):
    job, prof = processed
    stages.mirror_action(job, prof, "W", "walk", source="E")
    stages.mirror_action(job, prof, "NW", "walk", source="W")
    stages.export(job, prof, "NW", "walk")
    assert stages.export_status(job, prof, "NW", "walk")["processing"] == {"status": "current"}
    job_palette.save(job, ["#151517", "#2d6472", "#dd7622"], "replacement")
    result = stages.export_status(job, prof, "NW", "walk")["processing"]
    assert result["step"] == "mirror" and result["source_facing"] == "W"
    with pytest.raises(RuntimeError, match="W/walk"):
        stages.export(job, prof, "NW", "walk")
    with pytest.raises(ValueError, match="cycle"):
        stages.mirror_action(job, prof, "E", "walk", source="NW")

    q = Queue(tmp_path)
    tasks = q.submit_reprocess(job.root)
    mirrors = [t for t in tasks if t["stage"] == "mirror"]
    assert [t["args"]["facing"] for t in mirrors] == ["W", "NW"]
    assert mirrors[1]["after"] == [mirrors[0]["id"]]
    for task in tasks:
        Worker(q)._execute(task)
        assert q.get(task["id"])["status"] == "done", q.get(task["id"])["error"]

    frame = job.root / "04_pixel/W/walk/12f/frames/000.png"
    with Image.open(frame) as image:
        updated = image.copy()
    updated.putpixel((0, 0), (10, 20, 30, 255))
    updated.save(frame)
    result = stages.export_status(job, prof, "NW", "walk")["processing"]
    assert result["changed_inputs"] == ["04_pixel/W/walk/12f/frames/000.png"]


def test_optical_flow_tracks_guide_and_facing_and_queues_local_recovery(processed, tmp_path):
    job, prof = processed
    motion.add("guide", job, "E", "walk", tmp_path)
    motion.approve("guide", tmp_path)
    job.set_stage("facings", "approved")
    face = job.root / "02_facings/S.png"
    Image.fromarray(render(draw_sprite())).save(face)
    stages.flow_transfer(job, prof, "S", "idle", "guide", counts=(12,), loop=False)
    stages.export(job, prof, "S", "idle")
    assert stages.export_status(job, prof, "S", "idle")["processing"] == {"status": "current"}
    guide = Path(motion.get("guide", tmp_path)["clip"])
    write_clip(guide, frames=20, scale=7)
    Image.fromarray(render(draw_sprite(1))).save(face)
    result = stages.export_status(job, prof, "S", "idle")["processing"]
    assert result["step"] == "flow"
    assert "02_facings/S.png" in result["changed_inputs"]
    assert any(path.endswith("_library/motions/guide/clip.mp4") for path in result["changed_inputs"])
    q = Queue(tmp_path)
    tasks = q.submit_action_pipeline(job.root, "S", "idle", generate=False)
    assert [t["stage"] for t in tasks] == ["flow", "qa", "export"]
    assert tasks[0]["args"]["counts"] == [12] and tasks[0]["args"]["loop"] is False
    for task in tasks:
        Worker(q)._execute(task)
        assert q.get(task["id"])["status"] == "done", q.get(task["id"])["error"]
    assert stages.export_status(job, prof, "S", "idle")["processing"] == {"status": "current"}


def test_palette_only_rebuild_keeps_manual_selection_bytes(processed, tmp_path):
    job, prof = processed
    stages.select(job, "E", "walk", indices="0,2,4,6,8,10,12,14,16,18,20,22", loop=False)
    stages.pixel(job, prof, "E", "walk")
    report = job.root / "03_actions/E/walk/selection_report.json"
    before = report.read_bytes()
    job_palette.save(job, ["#151517", "#2d6472", "#dd7622"], "replacement")
    q = Queue(tmp_path)
    tasks = q.submit_action_pipeline(job.root, "E", "walk", generate=False)
    assert [t["stage"] for t in tasks] == ["pixelize", "qa", "export"]
    for task in tasks:
        Worker(q)._execute(task)
        assert q.get(task["id"])["status"] == "done", q.get(task["id"])["error"]
    assert report.read_bytes() == before
    assert set(q.get(tasks[-1]["id"])["result"]) == {"12f"}
    assert (job.root / "04_pixel/E/walk/24f/frames/000.png").exists()
    with pytest.raises(RuntimeError, match="no pixelized animations"):
        character.export(job.root, tmp_path / "old-set", "hero", prof.fps, "24f", require_pass=False)


def test_repixelize_keeps_frame_files_whose_pixels_did_not_change(processed):
    """Timeline replacements pin the sha256 of the frame they replace; the Rust app writes other PNG
    bytes for the same pixels. Re-processing keeps a frame file whose pixels come out the same."""
    import io

    import numpy as np
    from spritewaffle.core import timeline
    job, prof = processed
    sd = job.root / "04_pixel/E/walk/12f"
    frames = sd / "frames"
    cell = np.array(Image.open(frames / "003.png"))
    edited = cell.copy()
    edited[..., :3] = 255 - edited[..., :3]
    data = io.BytesIO()
    Image.fromarray(edited).save(data, format="PNG")
    timeline.update(job.root, sd, "003.png", "replace", data.getvalue())
    Image.open(frames / "003.png").save(frames / "003.png", compress_level=1)    # other bytes, same pixels
    other = (frames / "003.png").read_bytes()
    want = np.array(Image.open(frames / "004.png"))
    Image.fromarray(want[::-1].copy()).save(frames / "004.png")                   # other pixels
    Image.open(frames / "005.png").convert("RGB").save(frames / "005.png")       # another kind of PNG
    timeline.update(job.root, sd, "003.png", "replace", data.getvalue())          # pinned to the other bytes
    stages.pixel(job, prof, "E", "walk")
    assert (frames / "003.png").read_bytes() == other
    assert timeline.read_clip(job.root, sd).items[3].replaced
    assert np.array_equal(np.array(Image.open(frames / "004.png")), want)
    assert Image.open(frames / "004.png").mode == Image.open(frames / "005.png").mode == "RGBA"


def test_extracting_again_keeps_frame_files_whose_pixels_did_not_change(processed):
    """The Rust app writes the same frames as different PNG bytes. Extracting the clip again in Python keeps
    such files, so the processed frames made from them stay current; a frame whose pixels differ is written."""
    job, prof = processed
    extracted = job.root / "03_actions/E/walk/extracted"
    same, changed = extracted / "00003.png", extracted / "00004.png"
    Image.open(same).save(same, compress_level=0)                # same pixels, other bytes
    kept = same.read_bytes()
    with Image.open(changed) as im:
        Image.eval(im, lambda v: 255 - v).save(changed)
    stages.extract(job, job.root / "03_actions/E/walk/raw.mp4", "E", "walk")
    assert same.read_bytes() == kept
    with Image.open(changed) as im, Image.open(extracted / "00005.png") as other:
        assert im.getpixel((0, 0)) == other.getpixel((0, 0))     # the inverted frame was decoded again


def test_processing_again_keeps_placements_whose_content_did_not_change(processed):
    """The Rust app writes placements.json without Windows line endings. Pixelizing the clip again in Python keeps
    the file when the placements are the same, so the export made from it stays current."""
    job, prof = processed
    path = job.root / "04_pixel/E/walk/12f/placements.json"
    path.write_bytes(path.read_text(encoding="utf-8").replace("\r\n", "\n").encode("utf-8"))
    kept = path.read_bytes()
    stages.export(job, prof, "E", "walk")
    stages.pixel(job, prof, "E", "walk")
    assert path.read_bytes() == kept
    assert stages.export_status(job, prof, "E", "walk")["formats"]["png"]["status"] == "current"
