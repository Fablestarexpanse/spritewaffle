from base64 import b64encode
from io import BytesIO
from pathlib import Path

import numpy as np
import pytest
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core.job import Job
from spritewaffle.ui.server import create_app
from synth import draw_sprite, render


@pytest.fixture
def client(tmp_path):
    job = Job.create("hero", "j1", base=tmp_path)
    Image.fromarray(render(draw_sprite(), canvas=(256, 256))).save(job.root / "01_anchor" / "anchor.png")
    job.set_stage("anchor", "review")
    with TestClient(create_app(tmp_path, worker=False)) as c:
        yield c, tmp_path


def test_page_and_job_listing(client):
    c, _ = client
    assert "SpriteWaffle" in c.get("/").text
    jobs = c.get("/api/jobs").json()
    assert [(x["character"], x["job_id"], x["stages"], x["asset_type"]) for x in jobs] == [("hero", "j1", {"anchor": "review"}, "character")]
    assert jobs[0]["thumb"].startswith("/files/hero/j1/01_anchor/.anchor.crop128.png")
    j = c.get("/api/jobs/hero/j1").json()
    assert j["anchor_full"].startswith("/files/hero/j1/01_anchor/anchor.png?t=") and j["anchor"]
    assert [f["facing"] for f in j["facings"]] == ["S", "E", "N", "W", "SE", "NE", "NW", "SW"]
    assert c.get(j["anchor"]).status_code == 200


def test_appearance_assets_are_served_by_the_app(client):
    c, _ = client
    page = c.get("/").text
    assert 'id="appearanceSettings"' in page
    assert 'src="/static/appearance.js?v=' in page                     # versioned so updates reach the browser
    script = c.get("/static/appearance.js")
    assert script.status_code == 200
    assert "javascript" in script.headers["content-type"]
    assert "sw.appearance.v1" in script.text
    assert c.get("/static/..%2Fserver.py").status_code == 404


def test_project_tools_and_new_asset_have_header_entry_points(client):
    c, _ = client
    page = c.get("/").text
    header = page.split("<header>", 1)[1].split("</header>", 1)[0]
    project = header.split('<details class="project-menu" id="projectMenu">', 1)[1].split("</details>", 1)[0]
    for button in ("btnProjectStyle", "btnProjectPalette", "btnProjectReferences", "btnLib"):
        assert f'id="{button}"' in project
        assert page.count(f'id="{button}"') == 1
    assert 'aria-label="SpriteWaffle home"' in header
    assert 'id="btnNew"' in header
    assert 'id="btnSettings"' in header
    assert 'id="qClose"' in page


def test_keyboard_shortcuts_stay_out_of_fields_dialogs_and_key_repeat(client):
    c, _ = client
    page = c.get("/").text
    handler = page.split("// Keyboard shortcuts for review.", 1)[1].split('$("#btnLib").onclick', 1)[0]
    assert "/^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName)" in handler      # never while typing
    assert '$("dialog[open]")' in handler and "event.ctrlKey" in handler
    assert "event.repeat" in handler                                      # a held R queues one re-roll, not many
    assert "This anchor is approved" in handler                           # R never resets an approval
    for key in ('"?"', '"a"', '"e"', '"r"', '"ArrowLeft"'):
        assert f"key === {key}" in handler


def test_use_seed_on_an_anchor_take_only_fills_the_seed_field(client):
    c, _ = client
    page = c.get("/").text
    assert 't.seed != null && file === "01_anchor/anchor.png"' in page          # anchor takes only: Facings has no Seed field
    handler = page.split('// "Use seed" on an earlier anchor take', 1)[1].split("});", 1)[0]
    assert "field.value = b.dataset.takeSeed" in handler
    assert "api(" not in handler and "run(" not in handler                     # nothing queued, nothing replaced


def test_compare_takes_only_looks_and_restores_through_the_existing_prompt(client):
    c, _ = client
    page = c.get("/").text
    assert "const stills = current && list.every(t => t.thumb);" in page        # clips (no thumbnail) get no Compare button
    block = page.split("// Compare the current still with its earlier takes", 1)[1].split('// "Use seed"', 1)[0]
    assert "api(" not in block and "run(" not in block                          # looking never changes the job
    assert '$("#cmpUse").dataset.restore' in block                              # Use this take = the list's restore, which asks first
    assert "Math.floor(z)" in block and "clearInterval(timer)" in block


def test_progress_shows_on_the_open_job_from_the_status_poll(client):
    c, _ = client
    page = c.get("/").text
    assert page.count('id="jobProgress"') == 1 and "data-progress=" in page
    block = page.split("// Progress where you are looking", 1)[1].split("function fmtDuration", 1)[0]
    assert "t.job === here" in block                                # another job's render is not shown on this one
    assert "Math.min(secs / usual, 0.97)" in block                  # never claims to be finished
    assert "taking longer than usual" in block
    assert "api(" not in block                                      # reads the poll that already runs
    typical = c.get("/api/status").json()["queue"]["typical"]
    assert typical["action"] > 0 and typical["anchor"] > 0          # the estimate the bar is drawn from


def test_dropped_or_pasted_pictures_go_through_the_existing_import_controls(client):
    c, _ = client
    page = c.get("/").text
    block = page.split("// Drop or paste a picture.", 1)[1].split("// Keyboard shortcuts for review.", 1)[0]
    assert "image\\/(png|jpeg|webp)" in block and "16 * 1024 ** 2" in block      # same limits as the Import button
    assert 'hand(anchor)' in block and '"#anchorFile"' in block                   # Anchor: the file input, so its replace prompt still asks
    assert "projectReferenceDialog" in block and "Close this panel first" in block
    assert "if (!file) return;" in block                                          # text pastes are left alone
    # New asset imports the picture only for types that start with an anchor, as a queued import (review gate kept).
    assert 'if (droppedImage && (STEPS[t] || STEPS.character)[0] === "anchor")' in page
    assert '{stage: "anchor", args: {asset_type: t, image_data: await fileBase64(droppedImage)}}' in page


def test_official_brand_assets_are_served_by_the_app(client):
    c, _ = client
    page = c.get("/").text
    assert 'href="/static/brand/favicon.ico?v=' in page                     # versioned so updates reach the browser
    assert 'src="/static/brand/app-icon-64.png?v=' in page                     # versioned so updates reach the browser
    assert 'src="/static/brand/badge.png?v=' in page                     # versioned so updates reach the browser
    assert 'src="/static/brand/horizontal-logo.png?v=' in page                     # versioned so updates reach the browser
    for filename, size in (("badge.png", (512, 512)), ("horizontal-logo.png", (650, 220)),
                           ("app-icon-64.png", (64, 64)), ("app-icon-128.png", (128, 128))):
        result = c.get(f"/static/brand/{filename}")
        assert result.status_code == 200 and result.headers["content-type"] == "image/png"
        with Image.open(BytesIO(result.content)) as image:
            assert image.size == size and image.mode == "RGBA"
    for filename in ("favicon.ico", "SpriteWaffle.ico"):
        with Image.open(BytesIO(c.get(f"/static/brand/{filename}").content)) as icon:
            assert icon.format == "ICO" and {(16, 16), (32, 32), (256, 256)} <= icon.ico.sizes()


def test_export_freshness_agrees_across_http_cli_and_mcp(tmp_path, monkeypatch, capsys):
    from spritewaffle.cli import main
    from spritewaffle.mcp_server import build
    from test_character_export import _anim
    from test_mcp import call, text

    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(tmp_path))
    job = Job.create("hero", "j", base=tmp_path)
    _anim(job, "S", "walk", [(100, 20, 30)])
    route = "/api/jobs/hero/j/export_character"
    with TestClient(create_app(tmp_path, worker=False)) as c:
        assert c.get(route).json()["status"] == "missing"
        assert c.post(route, json={"set": "../12f"}).status_code == 400
        result = c.post(route, json={})
        assert result.status_code == 200
        assert c.get(route).json()["status"] == "current"
        (job.root / "04_pixel/S/walk/12f/frames/000.png").unlink()
        changed = c.get(route).json()
        assert changed["status"] == "stale"
        assert changed["changed_inputs"] == ["04_pixel/S/walk/12f/frames/000.png"]

    assert main(["export-character-status", "--job", "hero/j"]) == 0
    import json
    assert json.loads(capsys.readouterr().out) == changed
    mcp, _ = build(tmp_path)
    assert text(call(mcp, "character_export_status", character="hero", job_id="j")) == changed


def test_files_refuse_paths_outside_jobs(client):
    c, base = client
    (base.parent / "secret.txt").write_text("nope")
    assert c.get("/files/../secret.txt").status_code == 404
    assert c.get("/files/..%2Fsecret.txt").status_code == 404
    assert c.get("/api/jobs/..%2F..%2F/x").status_code == 404


def test_approve_and_queue_runs(client):
    c, base = client
    assert c.post("/api/jobs/hero/j1/approve", json={"stage": "anchor"}).json() == {"ok": True}
    assert c.get("/api/jobs/hero/j1").json()["stages"]["anchor"]["status"] == "approved"
    assert c.post("/api/jobs/hero/j1/approve", json={"stage": "facings"}).status_code == 400
    ids = c.post("/api/jobs/hero/j1/run", json={"stage": "pipeline", "args": {"facing": "S", "action": "walk"}}).json()
    assert len(ids) == 5
    q = c.get("/api/queue").json()
    assert [t["stage"] for t in q][::-1] == ["action", "select", "pixelize", "qa", "export"]
    assert c.post(f"/api/queue/{ids[0]}/cancel").json()["status"] == "cancelled"
    assert c.post("/api/jobs/hero/j1/run", json={"stage": "nope"}).status_code == 400


def test_anchor_upload_uses_review_flow_and_keeps_original(client):
    from spritewaffle.core.queue import Queue, Worker

    c, base = client
    route = "/api/jobs/hero/j1/run"
    body = {"stage": "anchor", "args": {"image_data": b64encode(b"not an image").decode()}}
    assert c.post(route, json=body).status_code == 400
    assert Queue(base).list() == []

    source = BytesIO()
    Image.new("RGB", (24, 32), "red").save(source, format="PNG")
    body["args"]["image_data"] = b64encode(source.getvalue()).decode()
    body["args"]["image"] = "other.png"
    assert c.post(route, json=body).status_code == 400
    del body["args"]["image"]
    result = c.post(route, json=body)
    assert result.status_code == 200
    queue = Queue(base)
    task = queue.get(result.json()[0])
    assert "image_data" not in task["args"]
    path = Path(task["args"]["image"])
    assert path.is_relative_to(base / "hero" / "j1") and path.read_bytes() == source.getvalue()
    Worker(queue, lock=False).run_until_idle()
    assert queue.get(task["id"])["status"] == "done"
    assert path.read_bytes() == source.getvalue()
    assert c.get("/api/jobs/hero/j1").json()["stages"]["anchor"]["status"] == "review"


def test_create_job_validates_names(client):
    c, base = client
    assert c.post("/api/jobs", json={"character": "elf"}).status_code == 200
    assert c.post("/api/jobs", json={"character": "../evil"}).status_code == 400
    assert (base / "elf").is_dir()


def test_stack_fields_and_pipeline(client):
    c, base = client
    j = c.get("/api/jobs/hero/j1").json()
    assert set(j["stack"]["views"]) == {"front", "back", "right", "top"} and j["stack"]["turntable"] is None
    ids = c.post("/api/jobs/hero/j1/run", json={"stage": "stack_pipeline", "args": {"views": False, "height": 12}}).json()
    assert len(ids) == 1 and c.get("/api/queue").json()[0]["stage"] == "stack"


def test_sources_are_valid_utf8():
    """Patch scripts on Windows default to cp1252; a stray byte once broke the page's badges."""
    from pathlib import Path
    root = Path(__file__).parent.parent
    for p in list((root / "spritewaffle").rglob("*")) + list((root / "skill").rglob("*.md")):
        if p.is_file() and p.suffix in (".py", ".html", ".md", ".json"):
            p.read_bytes().decode("utf-8")


def test_status_settings_animate_export_and_queue_controls(client):
    c, base = client
    st = c.get("/api/status").json()
    assert st["version"] and "walk" in st["actions"] and "prop" in st["asset_types"] and "comfy" in st
    assert c.post("/api/jobs/hero/j1/settings", json={"profile": "nope"}).status_code == 400
    assert c.post("/api/jobs/hero/j1/settings", json={"asset_type": "prop"}).json() == {"ok": True}
    assert c.get("/api/jobs/hero/j1").json()["asset_type"] == "prop"
    assert c.post("/api/jobs/hero/j1/run", json={"stage": "animate", "args": {"facings": [], "actions": ["walk"]}}).status_code == 400
    ids = c.post("/api/jobs/hero/j1/run", json={"stage": "animate", "args": {"facings": ["E", "W"], "actions": ["walk"]}}).json()
    stages = [t["stage"] for t in c.get("/api/queue").json()]
    assert "mirror" in stages and len(ids) == 8
    r = c.post("/api/jobs/hero/j1/export_character", json={})
    assert r.status_code == 400 and "nothing to export" in r.json()["detail"]
    c.post(f"/api/queue/{ids[0]}/cancel")
    assert c.post(f"/api/queue/{ids[0]}/retry").json()["stage"] == "action"
    assert c.post("/api/queue/clear", json={}).json()["removed"] == 1


def test_downloads_listed_and_archive(client):
    c, base = client
    out = base / "hero" / "j1" / "06_export" / "character"
    out.mkdir(parents=True)
    (out / "hero.aseprite").write_bytes(b"x" * 10)
    (out / "frames").mkdir()
    (out / "frames" / "f.png").write_bytes(b"x")
    ex = c.get("/api/jobs/hero/j1").json()["exports"]
    assert [(e["group"], e["name"]) for e in ex] == [("character", "hero.aseprite")]
    r = c.get(ex[0]["url"])
    assert r.status_code == 200 and "attachment" in r.headers["content-disposition"]
    assert c.post("/api/jobs/hero/j1/archive").status_code == 200
    assert c.get("/api/jobs").json() == [] and (base / "_archive" / "hero" / "j1" / "job.json").exists()


def test_status_lists_queued_tasks_for_the_panes(tmp_path):
    """The Animations tab shows queued clips as 'Queued' cards: status carries the queued tasks."""
    from fastapi.testclient import TestClient

    from spritewaffle.core.job import Job
    from spritewaffle.core.queue import Queue
    from spritewaffle.ui.server import create_app
    j = Job.create("hero", "h1", base=tmp_path)
    Queue(tmp_path).submit(j.root, "action", {"facing": "E", "action": "walk"})
    with TestClient(create_app(tmp_path, worker=False)) as c:
        q = c.get("/api/status").json()["queued"]
    assert [(t["job"], t["stage"], t["facing"], t["action"]) for t in q] == [("hero/h1", "action", "E", "walk")]


def test_unapprove_returns_a_stage_to_review_on_every_surface(client, capsys, monkeypatch):
    import asyncio
    from spritewaffle import cli
    from spritewaffle.core.job import Job
    from spritewaffle.mcp_server import build
    c, base = client
    route = "/api/jobs/hero/j1"
    assert c.post(route + "/unapprove", json={"stage": "anchor"}).status_code == 400        # not approved yet
    c.post(route + "/approve", json={"stage": "anchor"}).raise_for_status()
    before = sorted(p.relative_to(base).as_posix() for p in (base / "hero" / "j1").rglob("*") if p.is_file())
    out = c.post(route + "/unapprove", json={"stage": "anchor"}).raise_for_status().json()
    assert out["stage"] == "anchor" and out["status"] == "review" and isinstance(out["built_from_it"], list)
    assert c.get(route).json()["stages"]["anchor"]["status"] == "review"
    assert set(before) <= {p.relative_to(base).as_posix() for p in (base / "hero" / "j1").rglob("*") if p.is_file()}   # nothing deleted
    assert c.post(route + "/unapprove", json={"stage": "anchor"}).status_code == 400        # twice is refused
    assert c.post(route + "/unapprove", json={"stage": "nope"}).status_code == 400

    job = Job(base / "hero" / "j1")
    c.post(route + "/approve", json={"stage": "anchor"}).raise_for_status()
    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(base))
    assert cli.main(["unapprove", "anchor", "--job", "hero/j1"]) == 0
    assert "back to review" in capsys.readouterr().out
    assert job.read_meta()["stages"]["anchor"]["status"] == "review"

    c.post(route + "/approve", json={"stage": "anchor"}).raise_for_status()
    mcp, _ = build(base)
    res = asyncio.run(mcp.call_tool("unapprove", {"character": "hero", "job_id": "j1", "stage": "anchor"}))
    assert job.read_meta()["stages"]["anchor"]["status"] == "review"
    page = c.get("/").text
    assert 'data-unapprove="${esc(stage)}"' in page and "Nothing is deleted" in page


def test_tags_on_a_job_reach_the_list_the_search_and_every_surface(client, capsys, monkeypatch):
    import asyncio
    from spritewaffle import cli
    from spritewaffle.core.job import Job
    from spritewaffle.mcp_server import build
    c, base = client
    route = "/api/jobs/hero/j1/tags"
    assert c.post(route, json={"tags": [" Boss ", "boss", "Needs  Work"]}).raise_for_status().json() == {"tags": ["boss", "needs work"]}
    assert next(j for j in c.get("/api/jobs").json() if j["job_id"] == "j1")["tags"] == ["boss", "needs work"]
    for bad in ("boss", ["a,b"], ["x" * 33], [1], [f"t{i}" for i in range(13)]):
        assert c.post(route, json={"tags": bad}).status_code == 400
    assert Job(base / "hero" / "j1").read_meta()["tags"] == ["boss", "needs work"]             # refused writes change nothing

    monkeypatch.setenv("SPRITEWAFFLE_JOBS", str(base))
    assert cli.main(["tags", "hero/j1"]) == 0 and "needs work" in capsys.readouterr().out
    assert cli.main(["tags", "hero/j1", "done"]) == 0
    mcp, _ = build(base)
    asyncio.run(mcp.call_tool("tags", {"character": "hero", "job_id": "j1"}))
    assert Job(base / "hero" / "j1").read_meta()["tags"] == ["done"]                           # reading does not clear
    asyncio.run(mcp.call_tool("tags", {"character": "hero", "job_id": "j1", "tags": []}))
    assert "tags" not in Job(base / "hero" / "j1").read_meta()

    page = c.get("/").text
    assert '(j.tags || []).join(" ")' in page and 'id="jTags"' in page and 'jobPath() + "/tags"' in page


def test_help_reads_and_searches_the_wiki_on_every_surface(client, capsys):
    import asyncio
    from spritewaffle import cli
    from spritewaffle.mcp_server import build
    c, base = client
    listing = c.get("/api/help").raise_for_status().json()
    assert "Guide" in listing["pages"] and listing["results"] == []
    assert c.get("/api/help/Guide").raise_for_status().json()["text"].startswith("# Guide")
    assert c.get("/api/help/..%2FREADME").status_code == 404 and c.get("/api/help/Nope").status_code == 404
    hits = c.get("/api/help", params={"q": "seamless tiles"}).json()["results"]
    assert hits and all({"page", "heading", "text"} <= set(h) for h in hits)
    assert c.get("/api/help", params={"q": "zzzqqqxxx"}).json()["results"] == []

    assert cli.main(["docs"]) == 0 and "Guide" in capsys.readouterr().out
    assert cli.main(["docs", "--search", "seamless", "tiles"]) == 0 and "## " in capsys.readouterr().out
    mcp, _ = build(base)
    asyncio.run(mcp.call_tool("help", {"query": "seamless tiles"}))
    asyncio.run(mcp.call_tool("help", {"page": "Guide"}))

    page = c.get("/").text
    assert 'id="btnHelp"' in page and 'id="jHelp"' in page and "function mdHtml" in page
    assert "Workflows" in page.split("const HELP_FOR")[1].split("function mdHtml")[0]


def test_export_shows_its_result_and_opens_only_the_jobs_own_folder(client, monkeypatch):
    from spritewaffle.ui import server
    c, base = client
    opened = []
    monkeypatch.setattr(server, "reveal", opened.append)
    out = c.post("/api/jobs/hero/j1/open_folder").raise_for_status().json()
    assert opened == [base / "hero" / "j1" / "06_export"] and out["path"] == str(opened[0])
    c.post("/api/jobs/hero/j1/open_folder", json={"path": "C:/"}).raise_for_status()
    assert opened[-1] == base / "hero" / "j1" / "06_export"                                  # a path in the request is ignored
    assert c.post("/api/jobs/hero/nope/open_folder").status_code == 404 and len(opened) == 2
    page = c.get("/").text
    assert "function exportPreview" in page and 'id="exportOpen"' in page and 'id="exportCopy"' in page


def test_dragging_the_facing_stage_turns_through_the_facings(client):
    c, _ = client
    block = c.get("/").text.split("// Drag to spin")[1].split("// Keyboard shortcuts for review.")[0]
    assert '.compass a[data-facing="${next}"]' in block and "e.stopPropagation()" in block and '"dragstart"' in block
    assert "api(" not in block                     # it only selects; nothing is generated or approved


def test_audit_top_five_keep_their_entry_points_and_only_change_the_view(client):
    c, _ = client
    page = c.get("/").text
    header = page.split("<header>", 1)[1].split("</header>", 1)[0]
    assert ">Job list</button>" in header and 'id="btnHelp"' in header
    tools = header.split('id="toolsMenu">', 1)[1].split("</details>", 1)[0]
    assert 'id="btnDisk"' in tools and 'id="btnComfyNodes"' in tools and 'id="btnHelp"' not in tools
    queue = page.split("// Queue rows in plain words.", 1)[1].split("async function loadQueue", 1)[0]
    assert "function plainError" in queue and "STAGE_WORDS" in queue
    assert '<pre>${esc(t.error)}</pre>' in page                      # the raw error is still there, behind Details
    assert "Remove the failed tasks from the list?" in page          # clearing failures asks first
    pane = page.split("function paneAnimations", 1)[1].split("function clipStage", 1)[0]
    assert pane.index("${generation}") < pane.index("${grid ? studio : clips}")      # Generate comes before the clips (grid or cards)
    assert 'id="animWarnOnly"' in pane and 'id="animFold"' in pane and 'id="animFit"' in pane
    fit = page.split("// Fit to sprite:", 1)[1].split("document.addEventListener", 1)[0]
    assert "objectViewBox" in fit and "api(" not in fit              # a view only: nothing is written


def test_animations_open_as_a_grid_with_a_stage_and_an_inspector(client):
    """Layout phase 1 (docs/PLAN_STUDIO_CLEANUP.md A1-A4): nothing removed, only moved."""
    c, _ = client
    page = c.get("/").text
    pane = page.split("function paneAnimations", 1)[1].split("function hasPalette", 1)[0]
    assert 'class="studio"' in pane and 'class="clipgrid"' in pane and 'class="inspector"' in pane
    assert 'data-layout="cards"' in pane and "${grid ? studio : clips}" in pane      # the card wall is the second view
    tools = pane.split('id="jobTools"', 1)[1].split("</details>", 1)[0]               # whole-job tools: one menu
    assert all(f'id="{name}"' in tools for name in ("ttAnims", "alignFeet", "floorShadows", "lightMaps"))
    assert all(f'"{mode}"' in pane for mode in ("play", "onion", "turntable", "shadow"))
    assert 'id="insRender"' in pane and 'id="insProcess"' in pane and "data-timeline" in pane and "data-detail" in pane
    stage = page.split("function runStage", 1)[1].split("const clipSet", 1)[0]
    assert "_shadow.png" in stage and "api(" not in stage                             # a view only: nothing is written
    assert 'id="railPin"' in page and "sw.railPinned" in page and 'data-rail="true"' in page
    assert '<aside class="inspector"' not in page          # "aside" is the job list's element: its CSS would take the panel


def test_layout_phase_two_context_line_action_bar_export_summary_and_library(client):
    """docs/PLAN_STUDIO_CLEANUP.md A5-A8: moved, not removed; the panes keep their own buttons and ids."""
    c, _ = client
    page = c.get("/").text
    head = page.split("function renderJob", 1)[1].split("function barState", 1)[0]
    assert 'class="ctx"' in head and all(f'data-ctx="{k}"' in head for k in ("jProfile", "jobPalette", "jStyle"))
    assert 'class="actionbar"' in head and "fillBar(j)" in head
    bar = page.split("function fillBar", 1)[1].split("function paneAnchor", 1)[0]
    assert all(q in bar for q in ("#apAnchor", "#nextStep", "#apFacings", "#facingsNext", "#eGo", "#apViews"))
    assert '[data-unapprove="${tab}"]' in bar                # only this step's Un-approve: Facings has a second one for 3D views
    assert "api(" not in bar and "approve(" not in bar       # the bar moves buttons; it approves nothing itself
    export = page.split("function exportPreview", 1)[1].split("function paneExport", 1)[0]
    assert 'class="export-sum"' in export and "data-view=" in export and 'id="atlasPreview"' in export
    assert 'id="clipFiles"' in page                          # per-clip working files are folded (80 folders were 16,000 px)
    home = page.split("function renderHome", 1)[1].split("// --- queue + library", 1)[0]
    assert "data-lib-type" in home and "data-lib-state" in home and 'id="libSearch"' in home and 'id="libTag"' in home
    assert 'id="homeNew"' in home and 'id="quickChar"' in home and 'id="openSample"' in home


def test_gaps_and_corners_use_the_one_scale(client):
    """A9: a literal px gap or corner in the stylesheet is drift; the scale is --s1..--s5 and --radius-xs..-lg."""
    import re
    c, _ = client
    css = c.get("/").text.split("<style>", 1)[1].split("</style>", 1)[0]
    assert "--s1: 4px; --s2: 8px; --s3: 12px; --s4: 16px; --s5: 24px" in css
    gaps = set(re.findall(r"(?<![-\w])gap: ([^;}]+)", css))
    assert all(re.fullmatch(r"(var\(--(s[1-5]|space)\) ?)+|2px", gap) for gap in gaps), sorted(gaps)
    radii = set(re.findall(r"border-radius: ([^;}]+)", css))
    assert radii <= {"var(--radius)", "var(--radius-sm)", "var(--radius-xs)", "var(--radius-lg)", "50%", "99px", "999px", "0"}, sorted(radii)


def test_critique_findings_stay_fixed(client):
    """2026-12-07 critique: each open finding, as something the page must keep."""
    c, _ = client
    page = c.get("/").text
    facings = page.split("function paneFacings", 1)[1].split("function promptButton", 1)[0]
    assert 'class="studio facings"' in facings and 'class="compass cells"' in facings and 'class="inspector"' in facings
    assert facings.count("<button data-reroll=") + facings.count('<button type="button" data-reroll=') == 2   # the item's back and the inspector's: not one per view
    assert 'dataset.rail = railPinned ? "false" : current ? "true" : "home"' in page
    assert ':root[data-rail="home"] aside' in page             # home: the library is the list
    render = page.split('$("#insRender").onclick', 1)[1][:260]
    assert "confirm(" in render and render.index("confirm(") < render.index("run(")    # a GPU render from the grid asks first
    assert 'if ($("#gGo")) $$("button.primary", box)' in page  # a guided job: one yellow button
    assert '"Spin"' in page and '"Turn"' not in page           # the stage mode is not the Turntable tool
    body = page.split("</style>", 1)[1]
    assert not any(glyph in page for glyph in ("\u2713", "\u26a0", "\u25be")) and "? Help" not in body   # drawn icons, not glyphs


def test_anchor_tab_offers_an_agent_pixel_redraw(client):
    page = client[0].get("/").text
    pane = page.split("function paneAnchor", 1)[1].split("function paneFacings", 1)[0]
    assert 'id="anchorRedraw"' in pane and "Redraw as pixel art with your agent" in pane
    assert 'jobPath() + "/anchor_redraw"' in pane and "/anchor`, {})" in pane
    use = pane.split('$("[data-ar-use]", box).onclick', 1)[1][:400]
    assert "confirm(" in use and use.index("confirm(") < use.index("api(")       # replacing the anchor asks first
    assert 'data-ar-use ${r.passes ? "" : "disabled"}' in pane                     # nothing drawn: nothing to use
    assert "approve(" not in pane.split('$$(".anchor-redraw")', 1)[1].split('if ($("#apAnchor"))', 1)[0]   # the person approves
    assert 'value="${j.profile_sprite?.height || 32}"' in pane and "data-ar-size" in pane          # the size is chosen up front
    assert pane.index("Choose the height of the drawing first") < pane.index('jobPath() + "/anchor_redraw"')
    assert client[0].get("/api/jobs/hero/j1").json()["profile_sprite"] == {"height": 48, "colours": 16}


def test_status_survives_a_comfyui_that_does_not_answer(client, monkeypatch):
    """2026-12-07: a busy ComfyUI accepted the connection and said nothing; every status poll was a 500."""
    from spritewaffle.comfy.client import ComfyClient

    def silent(self):
        raise TimeoutError("timed out")
    monkeypatch.setattr(ComfyClient, "system_stats", silent)
    reply = client[0].get("/api/status")
    assert reply.status_code == 200 and reply.json()["comfy"]["ok"] is False and "did not answer" in reply.json()["comfy"]["detail"]


def test_the_top_of_a_job_page_stays_short(client):
    """2026-12-07, beside Game Asset Studio at 1024 px: the first facing sat 510 px down. Now 355."""
    page = client[0].get("/").text
    head = page.split("function renderJob", 1)[1].split("function barState", 1)[0]
    title = head.split('<div class="jobhead">', 1)[1].split('<nav class="tabs"', 1)[0]
    assert '<nav class="ctx"' in title and 'id="jSettingsBtn"' in title and 'id="jHelp"' in title   # one row: name, where you are, settings, help
    tabs = head.split('<nav class="tabs"', 1)[1].split("</nav>", 1)[0]
    assert 'class="ctx chips"' in tabs and "data-ctx=" in tabs and "data-ctx=" not in title          # size, palette, style ride the tabs row
    assert ".jobsettings:not([open]) { display: none; }" in page                                    # closed settings take no row
    assert 'aria-controls="jobSettings"' in head and '$("#jobSettings").ontoggle' in head
    narrow = page.split("@media (max-width: 1180px)", 1)[1].split("}\n  @media", 1)[0].replace("\r", "")
    assert "header .ver { display: none; }" in narrow                                               # the header keeps one row at 1024 px
