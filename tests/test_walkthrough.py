"""Walk-through prop layers: back + front per rotation from the stack (stack/carve.render_split)."""
import numpy as np
import pytest

from spritewaffle.stack import carve, stage


def _arch():
    """Two posts and a lintel, 8 deep: a character stands in the middle."""
    sl = np.zeros((10, 8, 12, 4), np.uint8)
    sl[:, :, 1:3, 3] = 255
    sl[:, :, 9:11, 3] = 255
    sl[8:, :, :, 3] = 255
    sl[..., 0] = 180
    return sl


def test_back_and_front_add_up_to_the_full_stack():
    sl = _arch()
    for a in (0, 45, 90, 180):
        full = carve.render(sl, a)
        back, front = carve.render_split(sl, a)
        assert ((back[..., 3] > 0) | (front[..., 3] > 0)).sum() == (full[..., 3] > 0).sum()
        assert (front[..., 3] > 0).any() and (back[..., 3] > 0).any()


def test_standing_further_forward_moves_voxels_to_the_back_layer():
    sl = _arch()
    _, f_mid = carve.render_split(sl, 0, (0.5, 0.5))
    _, f_front = carve.render_split(sl, 0, (0.5, 0.95))
    assert (f_front[..., 3] > 0).sum() < (f_mid[..., 3] > 0).sum()


def test_stand_point_is_checked(tmp_path):
    from spritewaffle.core.job import Job
    j = Job.create("arch", "a", base=tmp_path, asset_type="prop")
    assert stage.set_front(j, 0.5, 0.7) == {"x": 0.5, "z": 0.7}
    with pytest.raises(ValueError):
        stage.set_front(j, 2, 0.5)
    assert stage.set_front(j, None, None) is None and "stack_front" not in j.read_meta()["inputs"]


def test_feet_point_sits_on_the_floor_inside_the_prop():
    sl = _arch()
    full = carve.render(sl, 0)
    for a in (0, 90):
        x, y = carve.stand_px(sl, a)
        floor = np.nonzero(carve.render(sl, a)[..., 3].any(1))[0].max()
        assert abs(y - floor) <= sl.shape[1] and 0 <= x < full.shape[1]
    x0, _ = carve.stand_px(sl, 0, (0.2, 0.5))
    x1, _ = carve.stand_px(sl, 0, (0.8, 0.5))
    assert x1 > x0                                           # across the prop moves the feet across the screen


def test_top_view_shows_the_highest_voxel_and_matches_the_stand_axes():
    sl = _arch()
    top = carve.top_view(sl)
    assert top.shape == (sl.shape[1], sl.shape[2], 4)        # rows = depth (z), columns = across (x)
    assert (top[..., 3] > 0).all()                            # the lintel shows from above...
    solid = np.nonzero((top[..., 3] == 255).any(0))[0]
    assert set(solid) == {1, 2, 9, 10}                        # ...faded; only the posts stand on the ground
    assert top[0, 6, 3] < 255                                 # x = 0.5 is in the opening
