"""The rest of the 2026-12-06 UI audit: what the page must keep offering."""
from fastapi.testclient import TestClient
from PIL import Image

from spritewaffle.core import help as guide
from spritewaffle.core import tileset
from spritewaffle.ui.server import create_app


def test_page_keeps_the_audit_fixes(tmp_path):
    with TestClient(create_app(tmp_path, worker=False)) as client:
        page = client.get("/").text
        static = {name: client.get(f"/static/{name}.js").text for name in ("timeline", "tileset", "appearance")}
    header = page.split("<header>", 1)[1].split("</header>", 1)[0]
    tools = header.split('id="toolsMenu"', 1)[1].split("</details>", 1)[0]
    assert 'id="btnSettings"' in tools and page.count('id="btnSettings"') == 1     # Appearance is in the Tools menu
    assert "btnSettingsMenu" not in page and "btnSettingsMenu" not in static["appearance"]
    assert 'id="homeNew"' in page and "data-new=" not in page                       # one way to start, not nine buttons
    assert 'class="recent"' in page                                                 # recent work on home
    assert 'id="jfTag"' in page and 'class="chip tag"' in page                      # tags can be picked, and look like tags
    assert 'id="nDesc"' in page and "dialog-foot" in page                           # New asset: description, sticky Create
    assert 'id="anchorReplace"' in page and "Draw from the description alone" in page
    assert 'aria-label="Options"' in page and 'id="jSummary"' in page
    assert 'id="atlasPreview"' in page
    assert 'class="tl-group"' in static["timeline"] and "Rendering after" in static["timeline"]
    assert "IntersectionObserver" in static["tileset"] and '<h2 id="tileSheetHeading">Tileset</h2>' in static["tileset"]


def test_help_search_falls_back_to_any_word(tmp_path):
    (tmp_path / "A.md").write_text("# Feet\nfoot planting keeps boots still\n# Other\nsliding doors\n", encoding="utf-8")
    (tmp_path / "B.md").write_text("# Both\nfoot sliding is fixed by align feet\n", encoding="utf-8")
    both = guide.search("foot sliding", wiki=tmp_path)
    assert [hit["heading"] for hit in both] == ["Both"]                             # every word wins when a section has them
    (tmp_path / "B.md").unlink()
    either = guide.search("foot sliding", wiki=tmp_path)
    assert {hit["heading"] for hit in either} == {"Feet", "Other"}                  # otherwise any word, not nothing
    assert guide.search("zebra", wiki=tmp_path) == []


def test_a_tileset_job_has_a_thumbnail(tmp_path):
    job = tileset.create(tmp_path, "tiles", "one", None)
    sources = job.root / tileset.DIRECTORY / "sources"
    sources.mkdir(parents=True, exist_ok=True)
    Image.new("RGBA", (32, 32), (200, 40, 40, 255)).save(sources / "sheet.png")
    with TestClient(create_app(tmp_path, worker=False)) as client:
        row = next(j for j in client.get("/api/jobs").json() if j["character"] == "tiles")
        assert row["thumb"] and client.get(row["thumb"]).status_code == 200
        again = next(j for j in client.get("/api/jobs").json() if j["character"] == "tiles")
        assert again["thumb"] == row["thumb"] and len(list(sources.iterdir())) == 2     # the cached thumbnail is not thumbnailed again


def test_every_asset_type_export_has_the_folder_row_and_pictures(tmp_path):
    with TestClient(create_app(tmp_path, worker=False)) as client:
        page = client.get("/").text
        texture, tiles = (client.get(f"/static/{name}.js").text for name in ("texture", "tileset"))
    assert "function exportFolderRow" in page and "function bindExportFolder" in page and "function exportPictures" in page
    assert page.count("exportFolderRow(j)") >= 4                    # the helper, then item, character, effect
    assert "exportPictures(j.exports)" in page                      # the item's front and back
    assert "exportPictures(tx.exports)" in texture and "exportFolderRow(j)" in texture
    assert "exportFolderRow(current)" in tiles and "bindExportFolder()" in tiles


def test_the_palette_lives_in_job_settings_not_on_animations(tmp_path):
    with TestClient(create_app(tmp_path, worker=False)) as client:
        page = client.get("/").text
    settings = page.split('<details id="jobSettings"', 1)[1].split("</details>", 1)[0]
    assert "paletteSettings(j)" in settings and "function bindPalette" in page
    animations = page.split("function paneAnimations", 1)[1].split("\nfunction hasPalette", 1)[0]
    assert "palRebuild" not in animations and 'id="palGo"' in animations     # Animations keeps only the warning and a way there
    for control in ("palRebuild", "palPreset", "palFile", "palLoad", "palUnlock", "palApply"):
        assert page.count(f'id="{control}"') == 1
