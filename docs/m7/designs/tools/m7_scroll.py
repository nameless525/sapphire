"""D39 GI1 scroll witness. The independent world map and device are test storage.

Run with python3 -B designs/tools/m7_scroll.py. The synthetic words test routing
and frozen-neighbor dependencies only. No rendering or timing claims.
"""
from itertools import islice, product
from math import isfinite, sqrt
from struct import pack, unpack_from

DIMS = (16, 6, 16)
ANCHOR = (7, 2, 7)
COUNT, BUDGET = 3072, 192
SHAPES = {"native": (16, 12, 16), "packed": (64, 12, 4),
          "trans": (12, 16, 16), "padded": (64, 8, 8)}
LOCAL = [(c, x, y, z) for c, z, x, y in product(range(2), range(16), range(16), range(6))]


def priority(key):
    c, x, y, z = key
    return max(abs(2*x-15), abs(2*y-5), abs(2*z-15)), -c, z, x, y


ORDER = sorted(range(COUNT), key=lambda i: priority(LOCAL[i]))


def slot(c, x, y, z):
    return ((c * 16 + z % 16) * 16 + x % 16) * 6 + y % 6


def address(layout, c, x, y, z):
    if layout == "native":
        return x, 6*c+y, z
    if layout == "packed":
        return x+16*(z//4), 6*c+y, z%4
    if layout == "trans":
        return 6*c+y, x, z
    if layout == "padded":
        return 8*(4*c+2*(z//8)+x//8)+y, x%8, z%8
    raise ValueError(layout)


def flat(layout, key):
    u, v, w = address(layout, *key)
    width, height, depth = SHAPES[layout]
    assert 0 <= u < width and 0 <= v < height and 0 <= w < depth
    return (w * height + v) * width + u


MAP = {name: [flat(name, key) for key in LOCAL] for name in SHAPES}


def words(key, light, prior=(0, 0)):
    c, x, y, z = key
    tag = (x*2654435761 ^ y*716062847 ^ z*1936289377 ^ c*259 ^ light*997
           ^ (prior[0]*11 + prior[1]*313))
    return 0x84000000 | (tag & 0x03ffffff), ((tag * 511 + 131) & 0x7f3f3f3f)


def core(valid, c):
    """Check the anchor, then just each new face, in the specified order."""
    if type(c) is not int or c not in (0, 1) or len(valid) != COUNT:
        raise ValueError("invalid cascade or validity extent")
    lo, hi = list(ANCHOR), [9, 4, 9]

    def full(xs, ys, zs):
        return all(valid[((c*16+z)*16+x)*6+y]
                   for z in zs for x in xs for y in ys)

    spans = [range(a, b) for a, b in zip(lo, hi)]
    if not full(*spans):
        return None
    # Other faces can only grow. Once a face contains a hole it cannot
    # become valid later in this frame, even if the opposite face moves.
    faces = [(axis, edge, step, limit) for axis in (2, 0, 1)
             for edge, step, limit in ((lo, -1, 0), (hi, 1, DIMS[axis]))]
    while faces:
        remaining = []
        for axis, edge, step, limit in faces:
            layer = edge[axis] - 1 if step < 0 else edge[axis]
            spans[axis] = (layer,)
            if full(*spans):
                edge[axis] += step
                if edge[axis] != limit:
                    remaining.append((axis, edge, step, limit))
            spans[axis] = range(lo[axis], hi[axis])
        faces = remaining
    return tuple(lo), tuple(hi)


def volume(box):
    if not box:
        return 0
    (x, y, z), (a, b, d) = box
    return (a-x)*(b-y)*(d-z)


def origins(position):
    # Snapshot even a one-shot camera iterator once for both cascades.
    xyz = tuple(islice(position, 4))
    if len(xyz) != 3 or any(type(p) not in (int, float) or
                            (type(p) is float and not isfinite(p)) for p in xyz):
        raise ValueError("expected three finite camera coordinates")
    ratios = [p.as_integer_ratio() for p in xyz]
    return [tuple(n // (d * scale) - a for (n, d), a in zip(ratios, ANCHOR)) for scale in (4, 16)]


def cells(origin):
    for c, x, y, z in LOCAL:
        a, b, d = origin[c]
        yield c, x+a, y+b, z+d


def upload(layout, device, changes):
    """Tight records at 4 B offsets. Each command has height=depth=1, pitch=256."""
    width, height, depth = SHAPES[layout]
    if len(changes) != 2:
        raise ValueError("expected two probe planes")
    touched = set()
    runs = []
    source = bytearray()
    for plane in (0, 1):
        writes = []
        for i, word in changes[plane]:
            if (type(i) is not int or not 0 <= i < COUNT or type(word) is not int
                    or not 0 <= word < 1 << 32):
                raise ValueError("invalid probe update")
            touched.add(i)
            if len(touched) > BUDGET or len(writes) == BUDGET:
                raise ValueError("probe budget")
            writes.append((MAP[layout][i], word))
        writes.sort()
        previous = -2
        for index, word in writes:
            if index == previous:
                raise ValueError("duplicate probe update")
            if index != previous+1 or index % width == 0:
                runs.append([plane, index, len(source), 0])
            runs[-1][3] += 1
            source.extend(pack("<I", word))
            previous = index
    assert len(runs) <= 384 and len(source) <= 1536
    if device is not None:
        if (type(device) not in (tuple, list) or len(device) != 2 or device[0] is device[1]
                or any(type(p) is not list or len(p) != width * height * depth for p in device)):
            raise ValueError("invalid probe backing")
        for plane, index, offset, length in runs:
            assert offset % 4 == 0 and index % width + length <= width
            device[plane][index:index+length] = unpack_from(f"<{length}I", source, offset)
    return len(runs)


class Scroll:
    def __init__(self, layout="trans"):
        self.layout = layout
        self.origin = origins((0, 0, 0))
        self.epoch, self.clock, self.cursor = 1, 0, 0
        self.history = [None] * COUNT
        self.age = [0] * COUNT
        self.oracle = {}
        w, h, d = SHAPES[layout]
        self.device = [[None] * (w*h*d) for _ in range(2)]
        for key in cells(self.origin):
            i = slot(*key)
            self.history[i] = pair = words(key, 0)
            self.oracle[key] = pair, 0
            for plane in (0, 1):
                self.device[plane][MAP[layout][i]] = pair[plane]

    def invalidate(self):
        self.epoch = self.epoch + 1 if self.epoch is not None and self.epoch < (1 << 64) - 1 else None
        self.age = [None] * COUNT
        self.oracle.clear()

    def frame(self, position, light=0, *, bounce=False, suppress=True, deadline=True,
              recertify=True, abort=None):
        origin = origins(position)
        if self.epoch is None:
            raise ValueError("device generation exhausted")
        if (type(light) is not int or any(type(flag) is not bool for flag in
                                        (bounce, suppress, deadline, recertify))
                or abort not in (None, "before", "after")):
            raise ValueError("invalid scroll parameters")
        world = list(cells(origin))
        slots = [slot(*key) for key in world]
        local = [None] * COUNT
        age = [None] * COUNT
        retained = [False] * COUNT
        reference = {}
        tick = self.clock + 1
        for j, (c, x, y, z) in enumerate(world):
            i = slots[j]
            local[i] = j
            a, b, d = self.origin[c]
            retained[i] = (a <= x < a+16 and b <= y < b+6 and d <= z < d+16
                           and self.age[i] is not None)
            if retained[i] and (not deadline or self.age[i] < 15):
                age[i] = self.age[i]+1
            # The no-wrap oracle retains only exact world keys.
            old = self.oracle.get(world[j])
            if old and (not deadline or tick - old[1] < 16):
                reference[world[j]] = old
            assert (age[i] is not None) == (world[j] in reference)

        missing = [j for j in ORDER if age[slots[j]] is None]
        chosen = missing[:BUDGET]
        cursor = self.cursor
        while len(chosen) < BUDGET:
            if age[cursor] is not None:
                chosen.append(local[cursor])
            cursor = (cursor+1) % COUNT
        assert len(set(chosen)) == BUDGET
        staged = {}
        changes = [[], []]
        for j in chosen:
            c, x, y, z = key = world[j]
            i = slots[j]
            neighbor = slot(c, x+1, y, z)
            prior = (0, 0)
            if bounce and x < origin[c][0]+15 and age[neighbor] is not None:
                prior = self.history[neighbor]
            pair = staged[i] = words(key, light, prior)
            other = reference.get((c, x+1, y, z)) if bounce else None
            assert pair == words(key, light, other[0] if other else (0, 0))
            # Expiry removes bounce and sampling eligibility. Only after new
            # evaluation may an identical word in an unchanged mapping survive.
            comparable = retained[i] if recertify else age[i] is not None
            for plane, value in enumerate(pair):
                if not suppress or not comparable or value != self.history[i][plane]:
                    changes[plane].append((i, value))

        if abort == "before":
            return
        stats = {"pending": max(0, len(missing)-BUDGET), "bytes": 4*sum(map(len, changes))}
        for name in SHAPES:
            stats[name] = upload(name, self.device if name == self.layout else None, changes)
        if abort == "after":
            self.invalidate()
            return

        self.clock, self.cursor, self.origin = tick, cursor, origin
        for j in chosen:
            i = slots[j]
            age[i] = 0
            self.history[i] = staged[i]
            reference[world[j]] = staged[i], tick
        self.age, self.oracle = age, reference
        valid = [age[i] is not None for i in slots]
        assert COUNT - sum(valid) == stats["pending"]
        for key, (pair, when) in reference.items():
            i = slot(*key)
            k = MAP[self.layout][i]
            assert self.history[i] == (self.device[0][k], self.device[1][k]) == pair
            assert age[i] == tick - when
        stats["age"] = max(a for a in age if a is not None)
        stats["fine"], stats["coarse"] = (volume(core(valid, c)) for c in range(2))
        return stats


def flight(axes, frames=160, **options):
    model = Scroll()
    direction = [int(axis in axes) / sqrt(len(axes)) for axis in "xyz"]
    return [model.frame([5*t*d for d in direction], **options) for t in range(1, frames+1)]


if __name__ == "__main__":
    print("warm shift in metres, bytes and commands per pair")
    for shift in [(4, 0, 0), (0, 0, 4), (0, 4, 0), (4, 0, 4), (800, -90, 655)]:
        print(shift, Scroll().frame(shift))
    print("160 frames, 150 m/s at 30 Hz. Max pending/age, min core, mean bytes, mean/max commands")
    for route in ("x", "z", "y", "xz", "xyz"):
        for mode, opts in (("uncapped", {"deadline": False}), ("expire", {"recertify": False}),
                           ("expire+compare", {})):
            rows = flight(route, **opts)
            columns = {k: [r[k] for r in rows] for k in rows[0]}
            print(route, mode,
                  max(columns["pending"]), max(columns["age"]), min(columns["fine"]),
                  min(columns["coarse"]), sum(columns["bytes"])/len(rows),
                  {k: (round(sum(columns[k])/len(rows), 2), max(columns[k])) for k in SHAPES})
