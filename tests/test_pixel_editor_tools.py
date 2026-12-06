from fastapi.testclient import TestClient

from spritewaffle.ui.server import create_app


def test_editor_has_shape_mirror_move_flip_and_ghost_tools(tmp_path):
    with TestClient(create_app(tmp_path, worker=False)) as client:
        page = client.get("/").text
        editor = client.get("/static/pixel_editor.js").raise_for_status().text
        timeline = client.get("/static/timeline.js").raise_for_status().text
    for needle in ('data-tool="line"', 'data-tool="rect"', 'id="pxMirror"', 'id="pxNudge"', 'id="pxFlip"',
                   'id="pxGhostPick"', "function nudge", "function flip", "function cancelGesture"):
        assert needle in editor, needle
    assert "entry.after.get(index)" in editor                  # redo replays each pixel's own value
    assert "ghosts = {}" in editor and "clip.frames[selected - 1]?.url" in timeline
    assert "#pxGhost" in page
