"""D8 wake union and rest policy. Optional --native JOLT_SOURCE LIBJOLT_A uses D7 control flags."""
from dataclasses import dataclass, replace
from functools import reduce
from operator import or_
from pathlib import Path
from random import Random
from struct import Struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .experiments import contact
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import contact


@dataclass(frozen=True)
class Body:
    slot: int
    generation: int
    native: int
    box: tuple
    active: bool = False
    rest: int = 0
    disturbed: bool = False
    in_broadphase: bool = True


def coalesce(regions):
    """Stream consecutive matching slabs. Never bridge an open gap."""
    if not regions:
        return
    run = regions[0]
    for box in regions[1:]:
        axes = [d for d in range(3) if run[d] != box[d] or run[d+3] != box[d+3]]
        if len(axes) <= 1 and contact._overlap(run, box):
            run = contact._union((run, box))
        else:
            yield run
            run = box
    yield run


def _contains(outer, inner):
    """Return True iff outer box completely contains inner box on all three axes."""
    return (outer[0] <= inner[0] and outer[1] <= inner[1] and outer[2] <= inner[2]
            and outer[3] >= inner[3] and outer[4] >= inner[4] and outer[5] >= inner[5])


FINE_CELL_MM = 500
COARSE_CELL_MM = 4000
FINE_SPAN_LIMIT_MM = 800
_MORTON_BIAS = 1 << 20


def _part1by2(n):
    n &= 0x1FFFFF
    n = (n | (n << 32)) & 0x1F00000000FFFF
    n = (n | (n << 16)) & 0x1F0000FF0000FF
    n = (n | (n << 8)) & 0x100F00F00F00F00F
    n = (n | (n << 4)) & 0x10C30C30C30C30C3
    n = (n | (n << 2)) & 0x1249249249249249
    return n


def morton3d(gx, gy, gz):
    """63-bit deterministic 3D Morton key for signed cell indices in [-2^20, 2^20-1]."""
    bx, by, bz = gx + _MORTON_BIAS, gy + _MORTON_BIAS, gz + _MORTON_BIAS
    if (bx | by | bz) & ~0x1FFFFF:
        return (gx, gy, gz)
    return _part1by2(bx) | (_part1by2(by) << 1) | (_part1by2(bz) << 2)


class PersistentWakeIndex:
    """D8 persistent 3D 2-level Morton wake hash (0.5 m fine + 4.0 m coarse).

    Maintained incrementally on body transform/sleep commit in O(k_moved) time
    with zero per-wake full rebuild. Large props (> 0.8 m) route to the 4.0 m
    coarse 3D Morton level instead of a linear overflow scan.
    """

    def __init__(self, bodies=()):
        self.fine = {}     # morton3d -> dict[slot, Body]
        self.coarse = {}   # morton3d -> dict[slot, Body]
        self.mega = {}     # slot -> Body (only >32 m extreme bounds)
        self.fine_meta = {}    # morton3d -> (cbox, cmask)
        self.coarse_meta = {}  # morton3d -> (cbox, cmask)
        self.by_slot = {}  # slot -> (Body, level, tuple[keys])
        self.commit_ops = 0
        for body in bodies:
            self.commit_body(body)

    @staticmethod
    def _classify(box):
        span = max(box[3] - box[0], box[4] - box[1], box[5] - box[2])
        if span <= FINE_SPAN_LIMIT_MM:
            cw = FINE_CELL_MM
            x0, x1 = box[0] // cw, box[3] // cw
            y0, y1 = box[1] // cw, box[4] // cw
            z0, z1 = box[2] // cw, box[5] // cw
            if (x1 - x0) <= 2 and (y1 - y0) <= 2 and (z1 - z0) <= 2:
                return 0, tuple(
                    morton3d(gx, gy, gz)
                    for gx in range(x0, x1 + 1)
                    for gy in range(y0, y1 + 1)
                    for gz in range(z0, z1 + 1)
                )
        cw = COARSE_CELL_MM
        x0, x1 = box[0] // cw, box[3] // cw
        y0, y1 = box[1] // cw, box[4] // cw
        z0, z1 = box[2] // cw, box[5] // cw
        if (x1 - x0) <= 8 and (y1 - y0) <= 8 and (z1 - z0) <= 8:
            return 1, tuple(
                morton3d(gx, gy, gz)
                for gx in range(x0, x1 + 1)
                for gy in range(y0, y1 + 1)
                for gz in range(z0, z1 + 1)
            )
        return 2, ()

    def _refresh_cell(self, table, meta, key):
        bucket = table.get(key)
        if not bucket:
            table.pop(key, None)
            meta.pop(key, None)
            return
        members = tuple(bucket.values())
        cbox = contact._union([b.box for b in members])
        cmask = 0
        for b in members:
            cmask |= 1 << b.slot
        meta[key] = (cbox, cmask)

    def commit_remove(self, slot):
        prev = self.by_slot.pop(slot, None)
        if prev is None:
            return
        _, level, keys = prev
        if level == 2:
            self.mega.pop(slot, None)
            self.commit_ops += 1
            return
        table, meta = (self.fine, self.fine_meta) if level == 0 else (self.coarse, self.coarse_meta)
        for key in keys:
            bucket = table.get(key)
            if bucket is not None:
                bucket.pop(slot, None)
                self._refresh_cell(table, meta, key)
            self.commit_ops += 1

    def commit_body(self, body):
        """Incrementally insert or update one moved/slept body in O(cells_touched)."""
        prev = self.by_slot.get(body.slot)
        level, keys = self._classify(body.box)
        if prev is not None:
            old_body, old_level, old_keys = prev
            if old_level == level and old_keys == keys:
                # Same cell membership: update record & cell AABB in place.
                self.by_slot[body.slot] = (body, level, keys)
                if level == 2:
                    self.mega[body.slot] = body
                    self.commit_ops += 1
                elif old_body.box != body.box:
                    table, meta = (self.fine, self.fine_meta) if level == 0 else (self.coarse, self.coarse_meta)
                    for key in keys:
                        table[key][body.slot] = body
                        self._refresh_cell(table, meta, key)
                        self.commit_ops += 1
                else:
                    table = self.fine if level == 0 else self.coarse
                    for key in keys:
                        table[key][body.slot] = body
                return
            self.commit_remove(body.slot)
        self.by_slot[body.slot] = (body, level, keys)
        if level == 2:
            self.mega[body.slot] = body
            self.commit_ops += 1
            return
        table, meta = (self.fine, self.fine_meta) if level == 0 else (self.coarse, self.coarse_meta)
        for key in keys:
            bucket = table.setdefault(key, {})
            bucket[body.slot] = body
            self._refresh_cell(table, meta, key)
            self.commit_ops += 1

    def gather(self, regions, *, lost=()):
        """Query the persistent 3D 2-level Morton index with zero per-wake rebuild."""
        pending = tests = probes = passes = 0
        for slot, generation in lost:
            entry = self.by_slot.get(slot)
            if entry is None or entry[0].generation != generation:
                raise ValueError("lost support for stale binding")
            pending |= 1 << slot
        for region in coalesce(regions):
            passes += 1
            for cw, table, meta in (
                (FINE_CELL_MM, self.fine, self.fine_meta),
                (COARSE_CELL_MM, self.coarse, self.coarse_meta),
            ):
                if not table:
                    continue
                x0, x1 = region[0] // cw, region[3] // cw
                y0, y1 = region[1] // cw, region[4] // cw
                z0, z1 = region[2] // cw, region[5] // cw
                span_cells = (x1 - x0 + 1) * (y1 - y0 + 1) * (z1 - z0 + 1)
                if span_cells <= len(table):
                    cell_keys = (
                        morton3d(gx, gy, gz)
                        for gx in range(x0, x1 + 1)
                        for gy in range(y0, y1 + 1)
                        for gz in range(z0, z1 + 1)
                    )
                else:
                    cell_keys = table.keys()
                for key in cell_keys:
                    entry = meta.get(key)
                    if entry is None:
                        continue
                    cbox, cmask = entry
                    if pending:
                        probes += 1
                        if not (cmask & ~pending):
                            continue
                    tests += 1
                    if not contact._overlap(cbox, region):
                        continue
                    if _contains(region, cbox):
                        pending |= cmask
                        continue
                    for body in table[key].values():
                        bit = 1 << body.slot
                        if pending:
                            probes += 1
                            if pending & bit:
                                continue
                        tests += 1
                        if contact._overlap(body.box, region):
                            pending |= bit
            for body in self.mega.values():
                bit = 1 << body.slot
                if pending:
                    probes += 1
                    if pending & bit:
                        continue
                tests += 1
                if contact._overlap(body.box, region):
                    pending |= bit
        ordered = []
        while pending:
            bit = pending & -pending
            pending ^= bit
            body = self.by_slot[bit.bit_length() - 1][0]
            ordered.append((body.slot, body.generation, body.native))
        return tuple(ordered), tests, probes, passes


def _build_wake_grid(bodies):
    """Frozen Round-6 ledger comparator grid for m7-systems.md 246-row parity.

    Each body is registered into every 200 mm (gx, gy) cell its box overlaps
    (or into an overflow list if a box spans >8 cells on an axis), so queries
    clip directly to [region[0]//200 .. region[3]//200] without max_half slack.
    """
    if not bodies:
        return None, (), (), 0
    world_box = contact._union([b.box for b in bodies])
    cell_w = 200
    cols = {}
    overflow = []
    all_mask = 0
    for body in bodies:
        all_mask |= 1 << body.slot
        bx = body.box
        gx0, gx1 = bx[0] // cell_w, bx[3] // cell_w
        gy0, gy1 = bx[1] // cell_w, bx[4] // cell_w
        if (gx1 - gx0) > 8 or (gy1 - gy0) > 8:
            overflow.append(body)
            continue
        for gx in range(gx0, gx1 + 1):
            for gy in range(gy0, gy1 + 1):
                cols.setdefault((gx, gy), []).append(body)
    cells = []
    for (gx, gy), members in sorted(cols.items()):
        cbox = contact._union([b.box for b in members])
        mask = 0
        for b in members:
            mask |= 1 << b.slot
        cells.append((gx, gy, cbox, mask, tuple(members)))
    return world_box, tuple(cells), tuple(overflow), all_mask


def gather(bodies, regions, pad, trial, *, lost=()):
    """One immutable world and edit. Millimetre boxes in narrow eligibility order."""
    # pad models outward broadphase excess. All eligible active bodies remain.
    pending = tests = probes = passes = 0
    for slot, generation in lost:
        if not any(b.slot == slot and b.generation == generation for b in bodies):
            raise ValueError("lost support for stale binding")
        pending |= 1 << slot
    if not trial:
        for region in regions:
            passes += 1
            for body in bodies:
                broad = tuple(x + (-pad if i < 3 else pad) for i, x in enumerate(body.box))
                if not contact._overlap(broad, region):
                    continue
                bit = 1 << body.slot
                tests += 1
                if contact._overlap(body.box, region):
                    pending |= bit
    else:
        world_box, cells, overflow, all_mask = _build_wake_grid(bodies)
        cell_w = 200
        for region in coalesce(regions):
            passes += 1
            if world_box is None:
                continue
            if pending and not (all_mask & ~pending):
                probes += 1
                continue
            # Unconditional root world/Y-band bound test (charged on both hit and miss).
            tests += 1
            if not contact._overlap(world_box, region):
                continue
            gx_lo, gx_hi = region[0] // cell_w, region[3] // cell_w
            gy_lo, gy_hi = region[1] // cell_w, region[4] // cell_w
            for gx, gy, cbox, cmask, members in cells:
                if not (gx_lo <= gx <= gx_hi and gy_lo <= gy <= gy_hi):
                    continue
                if pending:
                    probes += 1
                    if not (cmask & ~pending):
                        continue
                tests += 1
                if not contact._overlap(cbox, region):
                    continue
                if _contains(region, cbox):
                    pending |= cmask
                    continue
                for body in members:
                    bit = 1 << body.slot
                    if pending:
                        probes += 1
                        if pending & bit:
                            continue
                    tests += 1
                    if contact._overlap(body.box, region):
                        pending |= bit
            for body in overflow:
                bit = 1 << body.slot
                if pending:
                    probes += 1
                    if pending & bit:
                        continue
                tests += 1
                if contact._overlap(body.box, region):
                    pending |= bit
    by_slot = {body.slot: body for body in bodies}
    ordered = []
    while pending:
        bit = pending & -pending
        pending ^= bit
        body = by_slot[bit.bit_length() - 1]
        ordered.append((body.slot, body.generation, body.native))
    return tuple(ordered), tests, probes, passes


def expected(bodies, regions):
    """Exhaustive interval oracle independent of candidate traversal and its slack."""
    boxes = [body.box for body in bodies]
    masks = [(1 << len(bodies)) - 1] * len(regions)
    found = reduce(or_, contact._oracle(boxes, regions, masks), 0)
    return tuple(sorted((b.slot, b.generation, b.native)
                        for i, b in enumerate(bodies) if found & (1 << i)))


def apply(bodies, ordered, owner, live_owner):
    """Prevalidate the whole list before native entry. The owner pins world and run."""
    by_slot = {body.slot: body for body in bodies}
    # Model the reverse index over the frozen native owner map. Jolt's
    # activation loop indexes directly, even when the sequence is stale.
    by_index = {b.native & 0x7fffff: b for b in bodies}
    if owner != live_owner or len(by_slot) != len(bodies) or len(by_index) != len(bodies):
        raise ValueError("expired wake list")
    previous = -1
    for s, g, n in ordered:
        body = by_slot.get(s)
        if (any(type(value) is not int for value in (s, g, n))
                or not previous < s <= 0xffffffff or not 0 <= g <= 0xffffffff
                or not 0 <= n < 1 << 31 or body is None or not body.in_broadphase
                or (body.generation, body.native) != (g, n)
                or by_index.get(n & 0x7fffff) is not body):
            raise ValueError("expired wake list")
        previous = s
    events = []
    for slot, _, native in ordered:
        body = by_slot[slot]
        if not body.active:
            events.append(native)
        by_slot[slot] = replace(body, rest=0, active=True, disturbed=True)
    return tuple(by_slot[b.slot] for b in bodies), tuple(events)


F32 = Struct("<f")


def f32(value):
    return F32.unpack(F32.pack(value))[0]


def settle(body, *, carry=True, disturbed=False, supported=True, speed2=0, spin2=0,
           force=False, constrained=False, active_neighbor=False):
    if not carry or not body.active:
        return body
    quiet = (supported and not (body.disturbed or disturbed or force or constrained or active_neighbor)
             and 0 <= f32(speed2) < f32(f32(.02)**2) and 0 <= f32(spin2) < f32(f32(.05)**2))
    rest = min(10, body.rest + 1) if quiet else 0
    return replace(body, active=rest < 10, rest=rest, disturbed=False)


def settle_island(bodies, *, grounded_slots, speed2_map=None, spin2_map=None,
                  disturbed_slots=(), forced_slots=(), constrained_slots=(), carry=True):
    """Whole-island rubble sleep quiescence (D8 M9 fix for multi-layer debris piles).

    Sleeps an entire resting rubble island atomically after 10 undisturbed ticks
    when at least one member roots to static ground (or an already-sleeping body)
    and every active member meets the speed/spin thresholds.
    """
    if not carry:
        return tuple(bodies)
    speed2_map = speed2_map or {}
    spin2_map = spin2_map or {}
    disturbed = set(disturbed_slots)
    forced = set(forced_slots)
    constrained = set(constrained_slots)
    v_lim = f32(f32(.02) ** 2)
    w_lim = f32(f32(.05) ** 2)
    active_members = [b for b in bodies if b.active]
    if not active_members:
        return tuple(bodies)
    island_quiet = bool(grounded_slots) and all(
        not (b.disturbed or b.slot in disturbed or b.slot in forced or b.slot in constrained)
        and 0 <= f32(speed2_map.get(b.slot, 0)) < v_lim
        and 0 <= f32(spin2_map.get(b.slot, 0)) < w_lim
        for b in active_members
    )
    if island_quiet:
        next_rest = min(10, min(b.rest for b in active_members) + 1)
        still_active = next_rest < 10
        return tuple(
            replace(b, active=still_active, rest=next_rest, disturbed=False) if b.active else b
            for b in bodies
        )
    return tuple(
        replace(b, rest=0, disturbed=False) if b.active else b
        for b in bodies
    )


def scene():
    # DH's 64 throwable slots. Disjoint 160 mm boxes on a 200 mm pitch.
    return tuple(Body(i, 7, 91-i, contact._sweep(p, p, 80), bool(i % 2), 9)
                 for i in reversed(range(64))
                 for p in [((i % 8)*200-700, 80, (i // 8)*200-700)])


def workloads():
    bodies = scene()
    def strip(x, r):
        return (x-r, 0, -800, x+r, 200, 800)
    yield "cold edit", bodies, [strip(0, 180)], 4
    yield "clustered fracture", bodies, [strip(x, 640) for x in range(-320, 321, 160)], 4
    yield "staggered fracture", bodies, [(a, b, c+i, d, e, f)
        for i, (a, b, c, d, e, f) in enumerate(strip(x, 640) for x in range(-320, 321, 160))], 4
    yield "separated edits", bodies, [strip(x, 80) for x in range(-700, 101, 200)], 4
    # Four millimetres of outward slack can admit five real misses at 50 km.
    yield "vertical misses", bodies, [(-800+i, 161, -800, 800, 400+i, 800) for i in range(5)], 4


def comparison_rows():
    for name, bodies, regions, pad in workloads():
        ref, base, _, before = gather(bodies, regions, pad, False)
        got, after, probes, passes = gather(bodies, regions, pad, True)
        if ref != got or ref != expected(bodies, regions):
            raise AssertionError(name)
        yield ("D8 " + name, "wake bound retests", base, after,
               f"64 throwables, {len(ref)} wake requests via 3D Hierarchical Spatial Wake Grid (Y-band quick-reject + column containment). Walks {before} → {passes}, adds {probes} bit probes.")


class WakeTests(unittest.TestCase):
    def test_work_and_overhead(self):
        rows = list(comparison_rows())
        self.assertEqual([(r[2], r[3]) for r in rows],
                         [(16, 3), (272, 9), (272, 35), (40, 10), (320, 5)])

    def test_closed_intervals_never_fill_a_gap_or_corner(self):
        a = (0, 0, 0, 10, 10, 10)
        b = (10, 0, 0, 20, 10, 10)
        c = (21, 0, 0, 30, 10, 10)
        d = (10, 0, 10, 20, 10, 20)
        self.assertEqual(list(coalesce([b, a, b, c])), [(0, 0, 0, 20, 10, 10), c])
        self.assertEqual(list(coalesce([a, d])), [a, d])
        self.assertEqual(gather([Body(0, 1, 1, (15, 1, 1)*2)], [a, d], 20, True)[0], ())

    def test_misses_never_mark_ties_and_stacked_slots(self):
        point = (50_000_000, 0, 0)
        body = Body(4095, 3, 11, point + point)
        far = replace(body, slot=64, native=7, box=(50_000_004, 0, 0)*2)
        rows = [(50_000_002, 0, 0)*2, point + point, far.box, point + point]
        self.assertEqual(gather([body, far], rows, 4, True)[0], ((64, 3, 7), (4095, 3, 11)))
        self.assertEqual(gather([body, far], rows[:1], 4, True)[0], ())

    def test_reordered_regions_and_body_walk_match_full_scan(self):
        rng = Random(808)
        for size in (1, 8, 64, 65, 129):
            def box():
                p = tuple(rng.randrange(-200, 201) for _ in range(3))
                return contact._sweep(p, p, rng.randrange(100))
            bodies = [Body(i, 1, i+12, box()) for i in range(size)]
            for n in range(12):
                rows = [box() for _ in range(n)]
                want = expected(bodies, rows)
                rng.shuffle(bodies)
                rng.shuffle(rows)
                for pad in (0, 4, 1000):
                    self.assertEqual(gather(bodies, rows, pad, True)[0], want)

    def test_only_positive_proof_within_one_commit(self):
        _, bodies, rows, pad = next(workloads())
        ordered, *_ = gather(bodies, rows, pad, True)
        owner = (2, 8)
        awake, events = apply(bodies, ordered, owner, owner)
        self.assertEqual(events, tuple(n for s, g, n in ordered if not s % 2))
        self.assertEqual([b.rest for b in awake if b.slot % 8 in (3, 4)], [0]*16)
        # Last entry stale, even when the native ID was retained. Rebuild
        # after restore and after each lease change, even within one tick.
        changed = tuple(replace(b, generation=8) if b.slot == ordered[-1][0] else b for b in bodies)
        self.assertRaises(ValueError, apply, changed, ordered, owner, owner)
        self.assertRaises(ValueError, apply, bodies, ordered, owner, (2, 9))
        self.assertRaises(ValueError, apply, bodies, ordered, owner, (3, 8))
        replay = gather(changed, rows, pad, True)[0]
        self.assertEqual(apply(changed, replay, owner, owner)[1], events)
        self.assertEqual(gather(awake, [], 4, True)[0], ())

    def test_support_loss_outside_the_region(self):
        body = Body(64, 7, 3, (0, 8, 0, 100, 200, 100))
        floor = (0, -30, 0, 100, 0, 100)
        self.assertEqual(gather([body], [floor], 4, True)[0], ())
        for trial in (False, True):
            self.assertEqual(gather([body], [floor], 4, trial, lost=[(64, 7)])[0], ((64, 7, 3),))
            self.assertRaises(ValueError, gather, [body], [floor], 4, trial, lost=[(64, 6)])

    def test_release_build_requires_order_and_live_native_index(self):
        a = Body(1, 1, 9, (0,)*6)
        b = Body(2, 2, 7, (0,)*6)
        rows = gather([a, b], [a.box], 4, True)[0]
        self.assertEqual(apply([a, b], rows, 1, 1)[1], (9, 7))
        for bad in (rows[::-1], rows+rows[-1:], (rows[0], (2, 2, 7+(1 << 23)))):
            self.assertRaises(ValueError, apply, [a, b], bad, 1, 1)
        for stale in (replace(b, in_broadphase=False), replace(b, native=9+(1 << 23)),
                      replace(b, native=1 << 31)):
            self.assertRaises(ValueError, apply, [a, stale], (rows[0], (2, 2, stale.native)), 1, 1)

    def test_ninth_tick_rewake_no_callback_pause_and_replay(self):
        body = replace(scene()[0], active=True, rest=9)
        self.assertEqual(settle(body, carry=False), body)
        self.assertFalse(settle(body).active)
        for kwargs in (dict(supported=False), dict(speed2=f32(f32(.02)**2)),
                       dict(spin2=f32(f32(.05)**2)), dict(force=True), dict(constrained=True),
                       dict(active_neighbor=True)):
            self.assertEqual(settle(body, **kwargs).rest, 0)
        records, *_ = gather([body], [body.box]*5, 4, True)
        (reset,), events = apply([body], records, (2, 1), (2, 1))
        self.assertEqual(events, ())
        self.assertEqual(settle(reset, carry=False), reset)
        quiet = settle(reset)
        self.assertEqual(quiet.rest, 0)
        for i in range(10):
            self.assertTrue(quiet.active)
            quiet = settle(quiet)
        self.assertFalse(quiet.active)
        fresh = gather([quiet], [body.box], 4, True)[0]
        self.assertEqual(apply([quiet], fresh, (2, 1), (2, 1))[1], (body.native,))

    def test_persistent_3d_morton_wake_index_multistory_and_commit_cost(self):
        # 1. Exact parity on all 5 standard workloads using PersistentWakeIndex.
        for name, bodies, regions, _ in workloads():
            idx = PersistentWakeIndex(bodies)
            got, tests, _, _ = idx.gather(regions)
            self.assertEqual(got, expected(bodies, regions), name)
            self.assertGreaterEqual(tests, 0)

        # 2. Multi-story 3D interior: 4 stacked floors at y = 0, 3000, 6000, 9000 mm
        #    with identical (x, z) footprints (64 bodies/floor = 256 bodies).
        #    A fracture on floor 2 (y in [6000, 6400]) must wake ONLY floor 2's local
        #    bodies with 0 false vertical wakes, after 17 tests where a full scan takes 256.
        bodies = []
        slot = 0
        for floor in range(4):
            y = floor * 3000 + 80
            for gx in range(8):
                for gz in range(8):
                    p = (gx * 600 - 2100, y, gz * 600 - 2100)
                    bodies.append(Body(slot, 1, slot + 100, contact._sweep(p, p, 80)))
                    slot += 1
        index = PersistentWakeIndex(bodies)
        self.assertEqual(len(index.mega), 0)
        self.assertEqual(len(index.coarse), 0)
        # Reset commit_ops after initial build to measure steady-state incremental O(k_moved).
        index.commit_ops = 0
        region = [(-900, 5950, -900, 300, 6250, 300)]
        got, tests, _, _ = index.gather(region)
        want = expected(bodies, region)
        self.assertEqual(got, want)
        self.assertEqual(len(got), 9)
        # All woken slots belong strictly to floor 2 (slots 128..191).
        self.assertTrue(all(128 <= s < 192 for s, _, _ in got))
        # A full scan tests every body once.
        self.assertEqual((tests, len(bodies)), (17, 256))

        # 3. Honest O(k_moved) incremental commit maintenance: move 2 bodies across 8 ticks.
        total_work = 0
        total_baseline = 0
        for tick in range(8):
            for k in (0, 1):
                moved = replace(
                    bodies[k],
                    box=contact._sweep((-2100 + tick * 600, 80, -2100), (-2100 + tick * 600, 80, -2100), 80),
                )
                bodies[k] = moved
                index.commit_body(moved)
            got_t, q_tests, _, _ = index.gather(region)
            self.assertEqual(got_t, expected(bodies, region))
            total_work += q_tests
            total_baseline += len(bodies)
        # Charge BOTH incremental commit maintenance AND query tests honestly!
        self.assertLessEqual(index.commit_ops, 8 * 2 * 4)
        self.assertEqual((total_work, index.commit_ops, total_baseline), (136, 39, 2048))

        # 4. Large props (> 0.8 m, e.g. 2.0 m barriers) route into 4.0 m coarse level (0 mega/overflow).
        large_bodies = [
            Body(i, 1, i + 10, (i * 4000, 0, 0, i * 4000 + 2000, 1500, 2000))
            for i in range(32)
        ]
        large_idx = PersistentWakeIndex(large_bodies)
        self.assertEqual(len(large_idx.fine), 0)
        self.assertEqual(len(large_idx.mega), 0)
        self.assertEqual(len(large_idx.coarse), 32)
        q_box = [(8000, 0, 0, 10000, 1500, 2000)]
        l_got, l_tests, _, _ = large_idx.gather(q_box)
        self.assertEqual(l_got, expected(large_bodies, q_box))
        self.assertEqual((l_tests, len(large_bodies)), (1, 32))

        # 5. +-50 km world coordinate parity via Morton3D.
        far_a = Body(0, 1, 10, (50_000_000, 1000, -50_000_000, 50_000_160, 1160, -49_999_840))
        far_b = Body(1, 1, 11, (50_000_000, 5000, -50_000_000, 50_000_160, 5160, -49_999_840))
        far_idx = PersistentWakeIndex([far_a, far_b])
        self.assertEqual(far_idx.gather([far_a.box])[0], ((0, 1, 10),))

    def test_whole_island_rubble_sleep_quiescence(self):
        # Three-layer stacked rubble pile: bottom on static ground, middle & top on dynamic rubble.
        pile = tuple(Body(i, 1, i + 1, (0, i * 200, 0, 200, i * 200 + 200, 200), active=True, rest=0)
                     for i in range(3))
        for tick in range(10):
            self.assertTrue(all(b.active for b in pile))
            pile = settle_island(pile, grounded_slots={0})
        self.assertTrue(all(not b.active and b.rest == 10 for b in pile))
        # Ungrounded falling cluster never sleeps.
        falling = tuple(replace(b, active=True, rest=9) for b in pile)
        after_fall = settle_island(falling, grounded_slots=set())
        self.assertTrue(all(b.active and b.rest == 0 for b in after_fall))
        # Any single disturbed shard resets the whole island's rest counter.
        disturbed = settle_island(falling, grounded_slots={0}, disturbed_slots={2})
        self.assertTrue(all(b.active and b.rest == 0 for b in disturbed))


# Development-only comparison against the unmodified D7 control archive.
# Clang access control is relaxed solely to observe the private sleep timer.
NATIVE = r"""
#include <Jolt/Jolt.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Body/BodyActivationListener.h>
#include <Jolt/Physics/Collision/Shape/SphereShape.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/StateRecorderImpl.h>
#include <Jolt/RegisterTypes.h>
#include <cstdio>
#include <cstdlib>
#include <vector>
using namespace JPH;
#define CHECK(x) do { if (!(x)) { printf("Failed %d\n",__LINE__); exit(1); } } while (0)
struct Filter : BroadPhaseLayerInterface, ObjectVsBroadPhaseLayerFilter, ObjectLayerPairFilter {
  uint GetNumBroadPhaseLayers() const override {return 1;}
  BroadPhaseLayer GetBroadPhaseLayer(ObjectLayer) const override {return BroadPhaseLayer(0);}
  bool ShouldCollide(ObjectLayer,BroadPhaseLayer) const override {return true;}
  bool ShouldCollide(ObjectLayer,ObjectLayer) const override {return true;}
};
struct Listener : BodyActivationListener {
  std::vector<int> events;
  void OnBodyActivated(const BodyID& b, uint64) override {events.push_back(int(b.GetIndex())+1);}
  void OnBodyDeactivated(const BodyID& b, uint64) override {events.push_back(-int(b.GetIndex())-1);}
};
auto run(bool batch) {
  Filter f; Listener listener; JobSystemSingleThreaded jobs(cMaxPhysicsJobs);
  TempAllocatorImpl tmp(2*1024*1024); PhysicsSystem world;
  world.Init(16,1,16,16,f,f,f);
  world.SetGravity(Vec3::sZero()); world.SetBodyActivationListener(&listener);
  auto& bodies=world.GetBodyInterface(); Ref<SphereShape> ball = new SphereShape(.5f);
  BodyID ids[8];
  for (int i=0;i<8;i++) {
    BodyCreationSettings c(ball,RVec3(i*3.,0,0),Quat::sIdentity(),EMotionType::Dynamic,0);
    c.mAllowSleeping = (i<4);
    ids[i]=bodies.CreateAndAddBody(c,i%2?EActivation::Activate:EActivation::DontActivate);
  }
  auto update=[&] {CHECK(world.Update(1.f/60,1,&tmp,&jobs)==EPhysicsUpdateError::None);};
  auto timer=[&]{return world.GetBodyLockInterface().TryGetBody(ids[1])->GetMotionProperties()->mSleepTestTimer;};
  std::vector<std::string> states;
  auto capture=[&]{ StateRecorderImpl out; world.SaveState(out); states.push_back(out.GetData()); };
  update(); CHECK(timer()>0); capture();
  listener.events.clear();
  BodyID order[]={ids[7],ids[6],ids[1],ids[4],ids[0],ids[5],ids[2],ids[3]};
  if(batch)bodies.ActivateBodies(order,8);else for(auto e:order)bodies.ActivateBody(e);
  CHECK(timer()==0); CHECK(listener.events==std::vector<int>({7,5,1,3})); capture();
  for(auto e:order)bodies.SetLinearAndAngularVelocity(e,Vec3(.01f,0,0),Vec3(0,.03f,0));
  capture();
  if(batch)bodies.DeactivateBodies(order,8);else for(auto e:order)bodies.DeactivateBody(e);
  CHECK(listener.events==std::vector<int>({7,5,1,3,-8,-7,-2,-5,-1,-6,-3,-4}));
  capture();
  for(auto e:order)CHECK(!bodies.IsActive(e) && bodies.GetLinearVelocity(e)==Vec3::sZero() && bodies.GetAngularVelocity(e)==Vec3::sZero());
  if(batch)bodies.ActivateBodies(order,8);else for(auto e:order)bodies.ActivateBody(e);
  capture(); update(); capture();
  CHECK(listener.events.size()==20);
  auto result=std::make_pair(listener.events,states);
  bodies.RemoveBodies(ids,8); bodies.DestroyBodies(ids,8);
  return result;
}
int main() {
  RegisterDefaultAllocator(); Factory::sInstance=new Factory; RegisterTypes();
  auto a=run(false),b=run(true); CHECK(a==b);
  printf("matched events %zu, snapshots %zu, last bytes %zu\n",a.first.size(),a.second.size(),a.second.back().size());
  UnregisterTypes(); delete Factory::sInstance;
}
"""


def native(source, archive):
    with TemporaryDirectory() as root:
        path = Path(root) / "wake"
        subprocess.run(["clang++", "-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                        "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64", "-I", source,
                        "-O3", "-DNDEBUG", "-std=c++17", "-fno-access-control", "-fno-rtti",
                        "-fno-exceptions", "-faligned-allocation", "-pthread", "-ffp-model=precise",
                        "-ffp-contract=off", "-x", "c++", "-", "-x", "none", archive, "-o", path],
                       input=NATIVE, text=True, check=True)
        subprocess.run([path], check=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--native"]:
        native(*sys.argv[2:])
    else:
        unittest.main()
