"""BS3 one-hop captures. Join final visibility to 17A stores and 17B draws."""
from dataclasses import dataclass, replace
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_gpu_traffic as traffic
    from . import test_m7_thermal_views as views
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_gpu_traffic as traffic
    import test_m7_thermal_views as views


@dataclass(frozen=True)
class Opening:
    owner: int
    area: int
    # Synthetic revision tokens stand for whole immutable records.
    incarnation: int = 1
    destination: int = 9
    endpoints: int = 1
    clip: int = 1
    attempt: int = 1
    pose: int = 1
    p03: int = 1
    c6: int = 1
    # Frozen writer binding, inactive descriptor and lease fences. Read
    # ordinals may differ between entries inside this one generation.
    lease: tuple = (b"M0", b"neutral", 10, 12)

    def upstream(self):
        # Equal tokens here certify the complete producer AND its bindings.
        return (self.attempt, self.destination, self.pose, self.p03, self.c6)


def check_openings(visible):
    if not 1 <= len(visible) <= 8:
        raise ValueError("invalid MC fixture")
    for v in visible:
        if (type(v) is not Opening or type(v.lease) is not tuple or len(v.lease) != 4
                or any(type(b) is not bytes or not b for b in v.lease[:2])
                or v.lease[0] == v.lease[1]
                or any(type(n) is not int for n in v.lease[2:])
                or not 0 <= v.lease[2] < v.lease[3]-1
                or any(type(n) is not int or n < 0 for k, n in vars(v).items()
                       if k != 'lease') or not v.area
                or v.lease != visible[0].lease):
            raise ValueError("invalid capture identity or lease")
    if len({v.owner for v in visible}) != len(visible):
        raise ValueError("duplicate entry")


def layout(visible):
    """Fixed 4 by 2 tile fixture. Visibility is supplied by the final view."""
    check_openings(visible)
    ranked = sorted(visible, key=lambda v: (-v.area, v.owner))
    for i, v in enumerate(ranked):
        y = (i//4)*295//2
        yield v, (160*(i%4), y, 160, (i//4+1)*295//2-y)


def record(visible):
    atlas = tuple(layout(visible))
    captures = []
    active = None
    for v, tile in atlas:
        new = active != v.upstream()
        load = "load" if captures else "clear"
        captures.append((v, tile, new, load if new else "continue"))
        active = v.upstream()
    draws = []
    # In this fixture all entry depths tie. Preserve the independent ID order.
    for v, tile in sorted(atlas, key=lambda item: item[0].owner):
        atlas_id, inactive, done, reuse = v.lease
        event = (atlas_id, inactive, (done, done+1, reuse), tile, (tile[0]+.5, tile[1]+.5, 0.))
        draws.append((v, event))
    return tuple(captures), tuple(draws)


def verify(visible, captures, draws):
    """Price full cold M0 load/store events. No charge for a memoryless D32 store."""
    slots = tuple(layout(visible))
    # Validate identity types on both sides before equality. True == 1
    # otherwise lets a malformed revision stand for a live generation.
    for stream in (captures, draws):
        check_openings(tuple(row[0] for row in stream))
    tiles = tuple((v.area, v.owner, rect) for v, rect in slots)
    views.check_generation(tiles, tuple(event for _, event in draws))
    if (len(captures) != len(slots) or
            tuple(v for v, _ in draws) != tuple(sorted(visible, key=lambda v: v.owner))):
        raise ValueError("missing capture, stale entry or reordered draw")
    placed = dict(slots)
    if any(placed[v] != e[3] for v, e in draws):
        raise ValueError("sample belongs to another entry")
    for v, (atlas, inactive, (done, _, reuse), _, _) in draws:
        if (atlas, inactive, done, reuse) != v.lease:
            raise ValueError("draw outside captured atlas lease")
    passes = 0
    prior = None
    for (v, tile, start, load), (expected, rect) in zip(captures, slots):
        if (v != expected or type(tile) is not tuple or tile != rect
                or any(type(n) is not int for n in tile) or type(start) is not bool):
            raise ValueError("wrong capture")
        if start:
            if load != ("load" if passes else "clear"):
                raise ValueError("lost previous tile or stale initial color")
            passes += 1
        elif prior != v.upstream() or load != "continue":
            raise ValueError("incompatible pass")
        prior = v.upstream()
    payload = traffic.thermal_payloads(views.programs(4, aperture=True))
    return passes, (2*passes-1)*payload["portal_write"]


class MovingPortal(unittest.TestCase):
    def test_readers_agree_but_none_read_the_writer_generation(self):
        visible = (Opening(1, 40), Opening(2, 80))
        captures, draws = record(visible)
        for prefix in ((b"old", b"neutral", (10, 11, 12)),
                       (b"M0", b"other", (10, 11, 12)),
                       (b"M0", b"neutral", (9, 11, 12)),
                       (b"M0", b"neutral", (10, 11, 13))):
            stale = tuple((v, prefix + e[3:]) for v, e in draws)
            with self.assertRaisesRegex(ValueError, "captured atlas lease"):
                verify(visible, captures, stale)
        later = tuple(replace(v, lease=(b"M0", b"neutral", 10, 15)) for v in visible)
        writes, reads = record(later)
        v, event = reads[-1]
        reads = reads[:1] + ((v, (*event[:2], (10, 14, 15), *event[3:])),)
        self.assertEqual(verify(later, writes, reads), (1, 1_510_400))
        self.assertRaises(ValueError, verify, visible, writes, draws)
        self.assertRaises(ValueError, record, visible[:1]+later[1:])
        for bad in (True, 1.0):
            self.assertRaises(ValueError, verify, visible, captures,
                              tuple((replace(v, attempt=bad), e) for v, e in draws))
            first = captures[0]
            self.assertRaises(ValueError, verify, visible,
                              ((replace(first[0], c6=bad), *first[1:]), *captures[1:]), draws)

    def test_center_and_previous_bounds_drop_the_moving_edge(self):
        # Axis-aligned aperture in an XZ strip, Y spans the camera.
        # Integer millimetres, side-on movement. Endpoints are inclusive.
        def outside(left, right, depth):
            gap = max(0, left, -right)
            return gap*gap+depth*depth > 64000**2

        self.assertTrue(outside(1000, 3000, 64000))
        self.assertTrue(outside(1000, 1000, 64000))  # current center
        self.assertFalse(outside(0, 2000, 64000))
        self.assertFalse(outside(-2000, 0, 64000))
        self.assertTrue(outside(-1000, 1000, 64001))

    def test_legal_inventory_wrong_binding_after_move(self):
        old = (Opening(7, 81, pose=2), Opening(3, 80))
        final = (replace(old[0], area=80, endpoints=2), old[1])
        captures, draws = record(final)
        self.assertEqual(verify(final, captures, draws), (2, 4_531_200))
        # Reuse yesterday's tile indices with current owners and a fresh lease.
        stale = tuple((v, e) for (v, _), (_, e) in zip(draws, record(old)[1]))
        tiles = tuple((v.area, v.owner, rect) for v, rect in layout(final))
        views.check_generation(tiles, tuple(e for _, e in stale))
        self.assertRaisesRegex(ValueError, "another entry", verify, final, captures, stale)
        self.assertRaises(ValueError, verify, final, captures, draws[::-1])

    def test_unchanged_area_and_destination_cannot_certify_reuse(self):
        visible = (Opening(1, 55), Opening(3, 44, c6=3))
        captures, draws = record(visible)
        for key in ("incarnation", "endpoints", "clip", "attempt", "pose", "p03", "c6"):
            other = (replace(visible[0], **{key: 2}), visible[1])
            writes, reads = record(other)
            self.assertRaises(ValueError, verify, visible, writes, draws)
            self.assertRaises(ValueError, verify, visible, captures, reads)
        a, b = captures
        for bad in ((*b[:2], False, "continue"), (*b[:2], True, "clear")):
            self.assertRaises(ValueError, verify, visible, (a, bad), draws)

    def test_one_destination_one_or_eight_capture_passes(self):
        # Prices the one-hop portal color of D28, Rgba16Float on every tier: 8 B/px = 1,510,400 B a pass,
        # twice the 755,200 B Depth32Float atlas that goes with it.
        self.assertEqual(640 * 295 * 8, 2 * (640 * 295 * 4))
        for groups in (1, 2, 4, 8):
            visible = tuple(Opening(i, 80-i, clip=i, pose=i*groups//8) for i in range(8))
            captures, draws = record(visible)
            passes, moved = verify(visible, captures, draws)
            self.assertEqual(passes, groups)
            self.assertEqual(moved, (groups + groups-1)*640*295*8)
            # Replay the owner labels stored and sampled for every entry.
            image = {}
            for v, tile, start, load in captures:
                if start and load == "clear":
                    image.clear()
                image[tile] = (v.owner, v.clip)
            self.assertEqual([image[e[3]] for _, e in draws], [(i, i) for i in range(8)])
        self.assertEqual(moved, 22_656_000)
        self.assertEqual(traffic.thermal_cases()["cold_bloom"]+moved, 84_034_560)


if __name__ == "__main__":
    unittest.main()
