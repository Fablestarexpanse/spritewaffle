"""Write the golden file the Rust tests compare against.

Run from the repo root:  .venv\Scripts\python rust/parity/make_golden.py
The Python code is the reference; re-run this only when the Python behaviour is meant to change.
"""
from pathlib import Path

import numpy as np

from spritewaffle.pixel import color, quantize

OUT = Path(__file__).resolve().parents[1] / "crates" / "sw-pixel" / "tests" / "golden" / "pixel.txt"


def row(values) -> str:
    return " ".join(repr(float(v)) for v in np.asarray(values, float).ravel())


def main() -> None:
    rng = np.random.default_rng(20261207)
    lines = []

    rgb = np.concatenate([np.array([[0, 0, 0], [255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255], [10, 10, 10]]),
                          rng.integers(0, 256, (58, 3))]).astype(float)
    lab = color.srgb_to_oklab(rgb)
    back = color.oklab_to_srgb(lab)
    lines.append(f"colors {len(rgb)}")
    for a, b, c in zip(rgb, lab, back):
        lines.append(f"{row(a)} {row(b)} {row(c)}")

    for frames, cells, k, threshold, loop in [(6, 48, 8, 0.03, False), (6, 48, 8, 0.03, True), (4, 30, 5, 0.0, True),
                                              (1, 20, 3, 0.03, True), (5, 40, 12, 0.08, True)]:
        pal = color.srgb_to_oklab(rng.integers(0, 256, (k, 3)).astype(float))
        base = rng.integers(0, 256, (1, cells, 3)).astype(float)
        wobble = rng.normal(0, 14, (frames, cells, 3))                 # frames differ a little: hysteresis matters
        frame_lab = color.srgb_to_oklab(np.clip(base + wobble, 0, 255))
        alpha = rng.random((frames, cells)) > 0.2
        got = quantize.assign(frame_lab[:, None], alpha[:, None], pal, threshold, loop)[:, 0]
        lines.append(f"assign {frames} {cells} {k} {threshold!r} {int(loop)}")
        lines.append(row(pal))
        for f in range(frames):
            lines.append(row(frame_lab[f]))
            lines.append(" ".join(str(int(v)) for v in alpha[f]))
            lines.append(" ".join(str(int(v)) for v in got[f]))

    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT}: {len(lines)} lines")


if __name__ == "__main__":
    main()
