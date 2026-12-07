"""Size cards: the mascot at an exact sprite height, or the grey mannequin without its cut-out."""
import numpy as np
import pytest

from spritewaffle.core import size_preview


@pytest.mark.parametrize("height,cell", [(16, 24), (48, 64), (128, 160), (40, 56)])
def test_mascot_is_drawn_at_the_exact_height(height, cell):
    assert size_preview.MASCOT.exists()                       # the cut-out ships with the app
    image = np.array(size_preview.render(height, cell))
    assert image.shape == (cell, cell, 4) and set(np.unique(image[..., 3])) <= {0, 255}      # hard pixel edges
    rows = np.nonzero(image[..., 3].any(1))[0]
    assert rows.max() - rows.min() + 1 == height and rows.max() == cell - 2                  # feet 1 px above the bottom
    assert len(np.unique(image[image[..., 3] > 0][:, :3], axis=0)) <= 24                     # a real small palette


def test_falls_back_to_the_mannequin_and_refuses_a_bad_size(tmp_path):
    image = np.array(size_preview.render(32, 48, mascot=tmp_path / "missing.png"))
    assert image.shape == (48, 48, 4) and image[..., 3].any()
    with pytest.raises(ValueError, match="does not fit"):
        size_preview.render(60, 60)
