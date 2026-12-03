"""3D mannequin driving clips (core/mannequin.py) and their motion-library entry."""
import numpy as np
import pytest

from spritewaffle.core import mannequin, motion
from spritewaffle.frames import video


def _joint_z(body, action, t, part):
    pos, _, _ = mannequin.mesh(body, action, t)
    return pos


def test_every_action_and_body_builds_a_closed_figure_on_the_floor():
    for body in mannequin.BODIES:
        for action in mannequin.ACTIONS:
            pos, col, faces = mannequin.mesh(body, action, 0.3)
            assert faces.max() < len(pos) and col.shape == pos.shape
            if action != "jump":
                assert abs(pos[:, 1].min()) < 1e-9                   # a foot on the floor
    with pytest.raises(ValueError):
        mannequin.pose("dance", 0)


def test_chibi_has_a_bigger_head_and_the_jump_leaves_the_floor():
    a, _, _ = mannequin.mesh("adult", "idle", 0)
    c, _, _ = mannequin.mesh("chibi", "idle", 0)
    head = lambda body, pos: 2 * mannequin._skeleton(body)["head"][2][1] / np.ptp(pos[:, 1])
    assert head("chibi", c) > 0.3 > head("adult", a)                   # about 3 heads tall vs about 7
    air, _, _ = mannequin.mesh("adult", "jump", 0.55)
    assert air[:, 1].min() > 0.1


def test_knees_bend_backward_in_the_walk():
    """Side view: a bent shin sits behind (−z) the line of its thigh, never in front."""
    j, _ = mannequin.pose("walk", 0.0)
    assert j["l_shin"][0] > 0 and j["r_shin"][0] > 0                  # + pitch = a hanging bone swings back


def test_clip_and_library(tmp_path):
    p = mannequin.render_clip(tmp_path / "w.mp4", "walk", "SE", "chibi", elevation=20, frames=12, size=128)
    fr = video.read_frames(p)
    assert len(fr) == 12 and fr[0].shape[:2] == (128, 128)
    assert (fr[0][..., 1] > 200).mean() > 0.6                         # mostly green
    m = motion.add_clip("walk_SE_3d", p, "walk", "SE", tmp_path, method="tara")
    assert m["status"] == "review" and m["method"] == "tara" and m["frames"] == 12
