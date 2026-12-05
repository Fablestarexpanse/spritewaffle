"""A procedural 3D mannequin for driving clips (borrowed idea: SpriteCast animates a rigged 3D mannequin
and redraws every frame; ours is built in code and only makes the DRIVING clip, which the existing motion
transfer (TARA / optical flow) carries onto the character).

The body is rounded parts (ellipsoids) on a small skeleton; each action is a set of joint-angle curves over
one cycle. Rendered with stack.mesh3d's viewer at any facing and camera elevation, plain grey on flat
#00FF00 like the H3 mannequin clips, so every facing and action gets an exact, repeatable driver with no
download and no GPU.
Body plans: 'adult' (about 7 heads tall) and 'chibi' (about 3 heads, like the pixel knight).
"""
from __future__ import annotations

import math
from pathlib import Path

import numpy as np

ACTIONS = ("idle", "walk", "run", "jump", "attack")
BODIES = ("adult", "chibi")
CYCLIC = {"idle": True, "walk": True, "run": True, "jump": False, "attack": False}
FACING_YAW = {"S": 0.0, "SW": 45.0, "W": 90.0, "NW": 135.0, "N": 180.0, "NE": 225.0, "E": 270.0, "SE": 315.0}

# bone: (parent, offset from parent joint (x right, y up, z forward), part radii (rx, ry, rz) or None,
#        part centre offset from the joint)
def _skeleton(body: str) -> dict:
    if body == "chibi":
        H, head, leg, arm, torso = 1.0, 0.36, 0.30, 0.22, 0.28
    else:
        H, head, leg, arm, torso = 1.0, 0.13, 0.47, 0.34, 0.30
    hip_h = leg + 0.02
    th, sh = leg * 0.52, leg * 0.48
    ua, fa = arm * 0.52, arm * 0.48
    w = 0.11 if body == "adult" else 0.13
    return {
        "pelvis": (None, (0, hip_h, 0), (w, 0.06, 0.07), (0, 0.02, 0)),
        "chest": ("pelvis", (0, torso * 0.35, 0), (w * 1.1, torso * 0.42, 0.075), (0, torso * 0.3, 0)),
        "head": ("chest", (0, torso * 0.68, 0), (head * 0.42, head * 0.5, head * 0.45), (0, head * 0.5, 0.01)),
        "l_upper": ("chest", (w * 1.25, torso * 0.58, 0), (0.035, ua / 2, 0.035), (0, -ua / 2, 0)),
        "l_fore": ("l_upper", (0, -ua, 0), (0.03, fa / 2, 0.03), (0, -fa / 2, 0)),
        "r_upper": ("chest", (-w * 1.25, torso * 0.58, 0), (0.035, ua / 2, 0.035), (0, -ua / 2, 0)),
        "r_fore": ("r_upper", (0, -ua, 0), (0.03, fa / 2, 0.03), (0, -fa / 2, 0)),
        "l_thigh": ("pelvis", (w * 0.55, -0.02, 0), (0.05, th / 2, 0.05), (0, -th / 2, 0)),
        "l_shin": ("l_thigh", (0, -th, 0), (0.04, sh / 2, 0.04), (0, -sh / 2, 0)),
        "l_foot": ("l_shin", (0, -sh, 0), (0.035, 0.022, 0.06), (0, -0.0, 0.03)),
        "r_thigh": ("pelvis", (-w * 0.55, -0.02, 0), (0.05, th / 2, 0.05), (0, -th / 2, 0)),
        "r_shin": ("r_thigh", (0, -th, 0), (0.04, sh / 2, 0.04), (0, -sh / 2, 0)),
        "r_foot": ("r_shin", (0, -sh, 0), (0.035, 0.022, 0.06), (0, -0.0, 0.03)),
    }


def _rot(x: float = 0, y: float = 0, z: float = 0) -> np.ndarray:
    """Rotation from degrees about x, y, z. For a bone hanging down (limbs) + x swings it BACKWARD; for an
    upright bone (chest, head) + x tilts it FORWARD. pose() uses those signs."""
    x, y, z = (math.radians(v) for v in (x, y, z))
    rx = np.array([[1, 0, 0], [0, math.cos(x), -math.sin(x)], [0, math.sin(x), math.cos(x)]])
    ry = np.array([[math.cos(y), 0, math.sin(y)], [0, 1, 0], [-math.sin(y), 0, math.cos(y)]])
    rz = np.array([[math.cos(z), -math.sin(z), 0], [math.sin(z), math.cos(z), 0], [0, 0, 1]])
    return ry @ rx @ rz


def pose(action: str, t: float) -> tuple[dict, tuple[float, float, float]]:
    """Joint angles (degrees: x forward swing, y twist, z sideways) and the root offset at phase t in [0, 1)."""
    s, c = math.sin(2 * math.pi * t), math.cos(2 * math.pi * t)
    j: dict[str, tuple[float, float, float]] = {}
    root = (0.0, 0.0, 0.0)
    if action == "idle":
        j = {"chest": (2 * s, 0, 0), "head": (-1 * s, 0, 0), "l_upper": (2 * s, 0, -6), "r_upper": (2 * s, 0, 6),
             "l_fore": (-8, 0, 0), "r_fore": (-8, 0, 0)}
        root = (0, 0.004 * s, 0)
    elif action in ("walk", "run"):
        k = 1.0 if action == "walk" else 1.7
        knee = lambda ph: (12 if action == "walk" else 25) + (45 if action == "walk" else 75) * max(0.0, math.sin(2 * math.pi * ph))
        j = {"l_thigh": (-26 * k * s, 0, 0), "r_thigh": (26 * k * s, 0, 0),
             "l_shin": (knee(t + 0.25), 0, 0), "r_shin": (knee(t + 0.75), 0, 0),
             "l_foot": (10 * s, 0, 0), "r_foot": (-10 * s, 0, 0),
             "l_upper": (22 * k * s, 0, -8), "r_upper": (-22 * k * s, 0, 8),
             "l_fore": (-(15 if action == "walk" else 70), 0, 0), "r_fore": (-(15 if action == "walk" else 70), 0, 0),
             "chest": ((4 if action == "walk" else 12), 6 * s, 0), "head": (-(2 if action == "walk" else 8), -4 * s, 0)}
        root = (0, 0.012 * k * abs(c), 0)
    elif action == "jump":
        # crouch 0-0.25, push 0.25-0.35, air 0.35-0.75, land 0.75-1
        crouch = max(0.0, 1 - abs(t - 0.2) / 0.2) if t < 0.4 else max(0.0, 1 - abs(t - 0.85) / 0.15)
        air = max(0.0, math.sin(math.pi * (t - 0.32) / 0.45)) if 0.32 <= t <= 0.77 else 0.0
        j = {"l_thigh": (-40 * crouch - 25 * air, 0, 0), "r_thigh": (-40 * crouch - 25 * air, 0, 0),
             "l_shin": (75 * crouch + 50 * air, 0, 0), "r_shin": (75 * crouch + 50 * air, 0, 0),
             "chest": (20 * crouch, 0, 0),
             "l_upper": (30 * crouch - 150 * air, 0, -10), "r_upper": (30 * crouch - 150 * air, 0, 10),
             "l_fore": (-20, 0, 0), "r_fore": (-20, 0, 0)}
        root = (0, -0.12 * crouch + 0.32 * air, 0)
    elif action == "attack":
        # wind up 0-0.35, strike 0.35-0.55, recover 0.55-1 (right hand)
        if t < 0.35:
            u = t / 0.35; wind, strike = u, 0.0
        elif t < 0.55:
            u = (t - 0.35) / 0.2; wind, strike = 1 - u, u
        else:
            u = (t - 0.55) / 0.45; wind, strike = 0.0, 1 - u
        j = {"r_upper": (60 * wind - 95 * strike, 0, -25 * wind), "r_fore": (-80 * wind - 10 * strike, 0, 0),
             "l_upper": (-15 * wind + 10 * strike, 0, -10), "l_fore": (-40, 0, 0),
             "chest": (6 * strike, -25 * wind + 20 * strike, 0), "head": (0, 10 * wind - 8 * strike, 0),
             "l_thigh": (-12 * strike, 0, 0), "r_thigh": (8 * strike, 0, 0), "l_shin": (10 * strike, 0, 0)}
    else:
        raise ValueError(f"action must be one of {ACTIONS}")
    return j, root


def _ellipsoid(rx: float, ry: float, rz: float, nu: int = 14, nv: int = 9) -> tuple[np.ndarray, np.ndarray]:
    u = np.linspace(0, 2 * np.pi, nu, endpoint=False)
    v = np.linspace(0, np.pi, nv)
    vv, uu = np.meshgrid(v, u, indexing="ij")
    pts = np.stack([rx * np.sin(vv) * np.cos(uu), ry * np.cos(vv), rz * np.sin(vv) * np.sin(uu)], -1).reshape(-1, 3)
    faces = []
    for i in range(nv - 1):
        for k in range(nu):
            a, b = i * nu + k, i * nu + (k + 1) % nu
            c, d = a + nu, b + nu
            faces += [(a, c, b), (b, c, d)]
    return pts, np.array(faces)


def mesh(body: str, action: str, t: float) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """(positions, colours, faces) of the posed mannequin, y up, facing +z, feet near y = 0."""
    sk = _skeleton(body)
    angles, root = pose(action, t)
    world: dict[str, tuple[np.ndarray, np.ndarray]] = {}
    P, F = [], []
    base = 0
    for name, (parent, off, radii, centre) in sk.items():
        R_local = _rot(*angles.get(name, (0, 0, 0)))
        if parent is None:
            R, T = R_local, np.array(off, float) + np.array(root)
        else:
            pR, pT = world[parent]
            R, T = pR @ R_local, pT + pR @ np.array(off, float)
        world[name] = (R, T)
        if radii:
            pts, faces = _ellipsoid(*radii)
            P.append((pts + np.array(centre)) @ R.T + T)
            F.append(faces + base)
            base += len(pts)
    pos = np.concatenate(P)
    if action != "jump":                                    # keep the lowest foot on the floor
        pos[:, 1] -= pos[:, 1].min()
    col = np.full((len(pos), 3), 168.0)
    return pos, col, np.concatenate(F)


def still(height_px: int, cell_px: int, facing: str = "S", body: str = "adult"):
    """The grey mannequin standing in a cell, `height_px` tall: a size preview (RGBA PIL image, 1 px per
    sprite pixel, feet 1 px above the cell's bottom, centred)."""
    from PIL import Image

    from ..stack import mesh3d
    if body not in BODIES or facing not in FACING_YAW or not 4 <= height_px <= cell_px - 2:
        raise ValueError("unknown body or facing, or the height does not fit the cell")
    pos, col, faces = mesh(body, "idle", 0.0)
    rgb = mesh3d.view(pos, col, faces, FACING_YAW[facing], 0.0, size=512, frac=0.45, foot=0.5 + 0.45 / 2,
                      samples=250_000, work=512)
    keyed = (rgb[..., 1] > 200) & (rgb[..., 0] < 80) & (rgb[..., 2] < 80)        # flat #00FF00 behind it
    ys, xs = np.nonzero(~keyed)
    rgba = np.dstack([rgb, np.where(keyed, 0, 255).astype(np.uint8)])[ys.min():ys.max() + 1, xs.min():xs.max() + 1]
    figure = Image.fromarray(rgba, "RGBA")
    width = max(1, round(figure.width * height_px / figure.height))
    small = np.array(figure.resize((width, height_px), Image.Resampling.BOX))
    small[..., 3] = np.where(small[..., 3] >= 128, 255, 0)                     # hard pixel edges
    cell = Image.new("RGBA", (cell_px, cell_px))
    cell.paste(Image.fromarray(small, "RGBA"), ((cell_px - width) // 2, cell_px - 1 - height_px))
    return cell


def render_clip(dest: str | Path, action: str, facing: str = "S", body: str = "adult", elevation: float = 0.0,
                frames: int = 56, fps: int = 24, size: int = 512, frac: float = 0.45) -> Path:
    """Write the driving clip (mp4, grey mannequin on #00FF00). The root and scale are fixed from the
    standing pose (viewer origin/height), so a jump rises in the frame instead of being re-fitted."""
    import cv2
    from ..stack import mesh3d
    if action not in ACTIONS or body not in BODIES or facing not in FACING_YAW:
        raise ValueError("unknown action, body or facing")
    stand, _, _ = mesh(body, "idle", 0.0)
    height = stand[:, 1].max() - stand[:, 1].min()
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    vw = cv2.VideoWriter(str(dest), cv2.VideoWriter_fourcc(*"mp4v"), fps, (size, size))
    for i in range(frames):
        t = i / frames if CYCLIC[action] else i / max(1, frames - 1)
        pos, col, faces = mesh(body, action, t)
        img = mesh3d.view(pos, col, faces, FACING_YAW[facing], elevation, size=size, frac=frac,
                          foot=0.5 + frac / 2, samples=250_000, work=256, origin=(0, 0, 0), height=height)
        vw.write(cv2.cvtColor(img, cv2.COLOR_RGB2BGR))
    vw.release()
    return dest
