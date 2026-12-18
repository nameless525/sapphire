"""Signed distance to the rigid guard for the offline right-arm pose solver."""
import json
from functools import lru_cache
from pathlib import Path

try:
    import numpy as np
except ModuleNotFoundError as error:
    if error.name != "numpy":
        raise
    raise SystemExit(
        "Warrior motion generation requires NumPy. Install it with "
        "python3 -m pip install -r tools/motion/requirements.txt."
    ) from None


def rest_frames(nodes):
    """Rest positions and orientations in the same model space as the arm solver."""
    from pose import QI, add, qmul, qnorm, qrot
    parents = {child: i for i, node in enumerate(nodes) for child in node.get('children', [])}

    def place(i):
        node = nodes[i]
        pos, rot = tuple(node.get('translation', (0, 0, 0))), tuple(node.get('rotation', QI))
        if i not in parents:
            return pos, rot
        parent, parent_rot = place(parents[i])
        return add(parent, qrot(parent_rot, pos)), qnorm(qmul(parent_rot, rot))

    return {node['name']: place(i) for i, node in enumerate(nodes)}


@lru_cache(maxsize=1)
def _geometry():
    with np.load(Path(__file__).with_name("guard-cuff-sdf.npz"),allow_pickle=False) as packed:
        return {k:packed[k] for k in packed.files}

def _rotation(q):
    x,y,z,w=q
    return np.array(((1-2*(y*y+z*z),2*(x*y-w*z),2*(x*z+w*y)),
                     (2*(x*y+w*z),1-2*(x*x+z*z),2*(y*z-w*x)),
                     (2*(x*z-w*y),2*(y*z+w*x),1-2*(x*x+y*y))))

def distances(shoulder,upper,elbow,forearm,grip,blade):
    g=_geometry()
    # Sample the actual skinned cuff triangles, expressed in the rigid guard frame.
    model=(g["offset5"]@_rotation(upper).T+g["weight5"][:,None]*shoulder+
           g["offset6"]@_rotation(forearm).T+g["weight6"][:,None]*elbow)
    local=(model-grip)@_rotation(blade)
    if not np.isfinite(local).all():
        raise ValueError("nonfinite cuff position in guard frame")
    x=(local-g["origin"])/g["step"]
    table=g["table"]
    valid=((x>=0)&(x<np.array(table.shape)-1)).all(axis=1)
    x=x[valid]
    if len(x)==0:
        return np.array([.024])
    i=x.astype(np.int32)
    u=x-i
    s=np.zeros(len(x))
    for a in (0,1):
        for b in (0,1):
            for c in (0,1):
                corner=(a,b,c)
                factor=np.prod(np.where(corner,u,1-u),axis=1)
                s+=factor*table[tuple((i+corner).T)]
    return s

def penalty(shoulder,upper,elbow,forearm,grip,blade):
    d=distances(shoulder,upper,elbow,forearm,grip,blade)
    shortage=np.maximum(.002-d,0)
    # Give the deepest sample priority and prefer margin across the cuff patch.
    return float(shortage.max()**2+4*np.mean(shortage**2))

def floor_penalty(grip,blade,wrist,hand):
    g=_geometry()
    blade_y=grip[1]+(np.einsum("ij,j->i",g["blade"],_rotation(blade)[1])).min()
    hand_y=wrist[1]+(np.einsum("ij,j->i",g["hand"],_rotation(hand)[1])).min()
    if not np.isfinite(blade_y) or not np.isfinite(hand_y):
        raise ValueError("nonfinite blade or hand floor height")
    # Keep a small margin for the native renderer's interpolated pose.
    return float(max(0,.015-blade_y)**2+max(0,.009-hand_y)**2)

@lru_cache(maxsize=1)
def _defeat_track():
    return json.loads(Path(__file__).with_name("defeat-cuff-approach.json").read_text())

def defeat_approach(tick):
    return _defeat_track().get(str(min(tick,68)))


@lru_cache(maxsize=1)
def _swipe_track():
    return json.loads(Path(__file__).with_name("swipe-cuff-approach.json").read_text())

def swipe_approach(tick):
    return _swipe_track()[str(tick)]


def check_coverage(name, track, first, last):
    if not isinstance(track, dict):
        raise ValueError(f"{name} must map integer tick names to samples")
    ticks = {str(tick) for tick in range(first, last + 1)}
    if set(track) != ticks:
        tick = min(set(track) ^ ticks, key=lambda key: (len(key), key))
        raise ValueError(f"{name} is stale at tick {tick}, expected ticks {first}..{last}. "
                         "See tools/motion/README.md for the warrior inputs.")


def _sample(name, tick, row, widths, unit):
    valid = isinstance(row, list) and len(row) == len(widths)
    for index, width in enumerate(widths):
        if not valid:
            break
        vector = row[index]
        if not width:
            valid = type(vector) in (int, float) and 0 <= vector <= 1
            continue
        valid = (isinstance(vector, list) and len(vector) == width and
                 all(type(value) in (int, float) and np.isfinite(value) for value in vector))
        if valid and index in unit:
            valid = abs(np.linalg.norm(vector) - 1) < 1e-5
    if not valid:
        raise ValueError(f"{name} invalid sample at tick {tick}. Check vector sizes, finite values "
                         "and normalized rotations and directions per tools/motion/README.md.")


def arm_track(name, first, last):
    track = json.loads(Path(__file__).with_name(name).read_text(encoding='utf-8'))
    if first == 0:
        if not isinstance(track, list) or len(track) != last + 1:
            raise ValueError(f"{name} is stale, expected ticks 0..{last}")
    else:
        check_coverage(name, track, first, last)
    for tick in range(first, last + 1):
        row = track[tick] if first == 0 else track[str(tick)]
        _sample(name, tick, row, (4, 4, 4), (0, 1, 2))
    return track


def check_approach(name, ticks):
    if name == "swipe":
        file = "swipe-cuff-approach.json"
        track = _swipe_track()
        check_coverage(file, track, 40, ticks)
        for tick, row in track.items():
            _sample(file, tick, row, (0, 3, 4, 3, 3), (2, 3))
    elif name == "death":
        file = "defeat-cuff-approach.json"
        track = _defeat_track()
        if ticks < 68:
            raise ValueError(f"{file} expects at least 68 ticks before the held pose")
        check_coverage(file, track, 1, 68)
        for tick, row in track.items():
            _sample(file, tick, row, (3, 3), (0,))
