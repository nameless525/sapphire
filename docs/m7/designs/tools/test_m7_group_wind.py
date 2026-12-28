"""I5/R1 crossing oracle. Scalar Y1 draughts and an illustrative held response."""
from dataclasses import dataclass, replace
from fractions import Fraction as F
from itertools import product
from math import sin, sqrt, tau
from pathlib import Path
from random import Random
from struct import pack, unpack
import sys
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


def f32(value):
    return unpack("<f", pack("<f", value))[0]


def length(x):
    return f32(sqrt(f32(x*x)))


@dataclass(frozen=True)
class Draught:
    center: int
    radius: int
    velocity: int

    def reach(self):
        return length(f32(self.velocity))

    def priority(self, root, reach=None):
        # Finite axis-aligned M1 inputs, subtract the root before narrowing.
        distance = length(f32(self.center-root))
        radius = max(f32(.01), f32(self.radius))
        speed = self.reach() if reach is None else reach
        return f32(speed / f32(1 + f32(distance/radius)))

    def air(self, x):
        # WindVolume::directional on the X axis, default half-radius falloff.
        edge = min(1, max(0, 2 * (1 - abs(x - self.center) / self.radius)))
        return self.velocity * edge**2 * (3 - 2 * edge)


# Three broad draughts cancel. At root zero the last CPU slot is a tie.
WEST, EAST = Draught(-1, 4, 1), Draught(1, 4, -1)
BROAD = (Draught(0, 32, 2), Draught(0, 32, -5), Draught(0, 32, 3))


@dataclass(frozen=True)
class Weather:
    zone_generation: int = 1
    volume_generation: int = 1
    strength: int = 1
    candidates: tuple = BROAD + (WEST, EAST)


OLD = Weather()
NEW = Weather(2, 2, 3, BROAD + (EAST, WEST))


@dataclass(frozen=True)
class Receipt:
    """One affine segment of the accepted group-to-world map, in 60 Hz ticks."""
    group_start: F = F(0)
    world_start: F = F(0)
    rate: F = F(1)
    epoch: int = 1
    sources: tuple = ((F(0), OLD), (F(3, 4), NEW))

    def pin(self, tick, **actor):
        phase = self.world_start + (tick - self.group_start) / self.rate
        source = next(s for start, s in reversed(self.sources) if start <= phase)
        return Crossing(self.epoch, tick, phase, source, **actor)


@dataclass(frozen=True)
class Crossing:
    epoch: int
    tick: int
    phase: F
    source: Weather
    actor: int = 7
    binding: int = 1
    root: int = 0
    cap: int = 4


@dataclass(frozen=True)
class Field:
    crossing: Crossing
    cohort: tuple

    def air(self, x):
        # +X, unit gustiness, no turbulence. Wrap before the float conversion.
        seconds = (self.crossing.phase / 60) % 1024
        cycles = round(.09 * 1024) * seconds / 1024
        gust = 1 + sin(tau * ((float(cycles) - x / 36) % 1))
        return self.crossing.source.strength * gust + sum(v.air(x) for v in self.cohort)


def resolve(pin, cache):
    if pin not in cache:
        scores = [(v.priority(pin.root), v) for v in pin.source.candidates]
        ranked = sorted(scores, key=lambda row: -row[0])
        cohort = tuple(v for score, v in ranked if score > 0)[:min(8, pin.cap)]
        cache[pin] = Field(pin, cohort)
    return cache[pin]


def envelopes(source):
    """Summarize each consecutive eight volumes of the immutable publication."""
    boxes = []
    for start in range(0, len(source.candidates), 8):
        group = source.candidates[start:start+8]
        boxes.append((min(v.center for v in group), max(v.center for v in group),
                      max(v.radius for v in group), max(v.reach() for v in group)))
    return source, tuple(boxes)


def bounded(pin, packets=None):
    """Ordered insertion. Count both candidate and optional envelope distances."""
    if packets is not None and packets[0] is not pin.source:
        raise ValueError("different weather publication")
    cap = min(pin.cap, 8)
    kept = []
    evaluations = index = 0
    while cap and index < len(pin.source.candidates):
        if packets is not None and index % 8 == 0 and len(kept) == cap:
            lo, hi, radius, peak = packets[1][index//8]
            if peak <= kept[-1][0]:
                index += 8
                continue
            nearest = max(lo, min(pin.root, hi))
            evaluations += 1
            if Draught(nearest, radius, 0).priority(pin.root, peak) <= kept[-1][0]:
                index += 8
                continue
        v = pin.source.candidates[index]
        index += 1
        reach = v.reach()
        if len(kept) == cap and reach <= kept[-1][0]:
            continue
        evaluations += 1
        score = v.priority(pin.root, reach)
        if score > 0:
            slot = next((i for i, (priority, _) in enumerate(kept) if score > priority),
                        len(kept))
            kept.insert(slot, (score, v))
            del kept[cap:]
    return Field(pin, tuple(v for score, v in kept)), evaluations


def reach_index(source):
    """Sort directional wind volumes once at zone load by descending reach.

    Original authored indices are stored alongside each volume so ties in
    effective priority preserve the exact stable order of `resolve()`.
    """
    ordered = tuple(sorted(enumerate(source.candidates),
                           key=lambda row: (-row[1].reach(), row[0])))
    return source, ordered


def bounded_sorted(pin, index):
    """Descending-reach early-exit selection with exact authored tie-breaking."""
    if index[0] is not pin.source:
        raise ValueError("different weather publication")
    cap = min(pin.cap, 8)
    kept = []  # sorted by (-score, orig_idx)
    evaluations = 0
    if not cap:
        return Field(pin, ()), 0
    for orig_idx, v in index[1]:
        reach = v.reach()
        if len(kept) == cap:
            worst_score, worst_idx, _ = kept[-1]
            if reach < worst_score:
                break
            if reach == worst_score and orig_idx > worst_idx:
                break
        evaluations += 1
        score = v.priority(pin.root, reach)
        if score > 0:
            slot = next(
                (i for i, (p, idx, _) in enumerate(kept)
                 if score > p or (score == p and orig_idx < idx)),
                len(kept),
            )
            if slot < cap:
                kept.insert(slot, (score, orig_idx, v))
                del kept[cap:]
    return Field(pin, tuple(v for _, _, v in kept)), evaluations


def step(field, previous):
    anchor, particle = field.air(-1), field.air(2)
    return anchor, particle, previous * .75 + particle - anchor


def play(receipt, pumps, *, camera=0, alpha=F(1), use_packet=False):
    """Pumps count accepted crossings. A redraw only changes presentation."""
    trace, cache = [], {}
    packet = receipt.pin(0, root=camera)
    held = 0
    for owed in pumps:
        for _ in range(owed):
            pin = receipt.pin(len(trace) + 1)
            field = resolve(packet if use_packet else pin, cache)
            anchor, particle, held = step(field, held)
            trace.append((field, anchor, particle, held))
        if trace:
            # Present between the previous and latest endpoints, even on redraw.
            packet = receipt.pin(len(trace) - 1 + alpha, root=camera)
    return trace


class GroupWind(unittest.TestCase):
    def test_packet_nearest_center_precision_and_invalidation(self):
        for origin in (-50000, 50000):
            source = replace(OLD, candidates=tuple(replace(v, center=v.center+origin)
                                                    for v in (WEST,)*8+(EAST,)*8))
            boxes = envelopes(source)
            for offset, winner in ((.001, 8), (2**-25, 0)):
                pin = replace(Receipt().pin(1, root=origin+offset), source=source)
                field, _ = bounded(pin, boxes)
                self.assertEqual(field, resolve(pin, {}))
                self.assertIs(field.cohort[0], source.candidates[winner])
            changed = replace(source, candidates=source.candidates[::-1])
            self.assertRaises(ValueError, bounded, replace(pin, source=changed), boxes)

    def test_packet_bound_can_lose(self):
        for rising, cost in ((False, 15), (True, 71)):
            group = tuple(Draught(0, 1, i+1) if rising else
                          Draught(0, 1, 2) if i < 4 else Draught(i, 1, 4)
                          for i in range(64))
            pin = replace(Receipt().pin(1), source=replace(OLD, candidates=group))
            self.assertEqual(bounded(pin)[1], 64)
            selected, distances = bounded(pin, envelopes(pin.source))
            self.assertEqual((selected, distances), (resolve(pin, {}), cost))

    def test_rounded_score_and_rebase_change_the_last_kept_source(self):
        base = Receipt(sources=((F(0), OLD),))
        root = 2**-25
        west, east = (1/(1 + abs(v.center-root)/4) for v in (WEST, EAST))
        self.assertLess(west, east)
        self.assertEqual(WEST.priority(root), EAST.priority(root))
        self.assertEqual(resolve(base.pin(1, root=root), {}).cohort[-1], WEST)
        for origin in (-50000, 50000):
            volumes = tuple(replace(v, center=v.center+origin) for v in OLD.candidates)
            pin = replace(base.pin(1, root=origin+.001),
                          source=replace(OLD, candidates=volumes))
            self.assertEqual(bounded(pin)[0], resolve(pin, {}))
            self.assertEqual(resolve(pin, {}).cohort[-1], volumes[-1])
            rounded = resolve(replace(pin, root=f32(pin.root)), {})
            self.assertEqual(rounded.cohort[-1], volumes[-2])
            self.assertEqual(abs(rounded.air(origin)-resolve(pin, {}).air(origin)), 2)

    def test_reach_bound_exact_ties_and_dense_adversary(self):
        rng = Random(910)
        for cap in (0, 4, 8):
            for i in range(66):
                candidates = tuple(Draught(0, 1, 1 if i == 0 else j+1) if i < 2 else
                                   Draught(rng.randrange(-5, 6), rng.randrange(1, 5),
                                           rng.randrange(-3, 4)) for j in range(64 if i < 2 else i))
                pin = replace(Receipt().pin(1, cap=cap),
                              source=replace(OLD, candidates=candidates))
                actual, evaluations = bounded(pin)
                expected = resolve(pin, {})
                self.assertEqual(actual, expected)
                packet, _ = bounded(pin, envelopes(pin.source))
                self.assertEqual(tuple(map(id, packet.cohort)), tuple(map(id, expected.cohort)))
                self.assertEqual(tuple(map(id, actual.cohort)), tuple(map(id, expected.cohort)))
                if i < 2:
                    self.assertEqual(evaluations, cap if i == 0 or not cap else 64)

    def test_partition_redraw_and_two_crossings_per_control(self):
        for rate in (1, 2):
            receipt = Receipt(rate=F(rate))
            expected = play(receipt, [1] * 4)
            pins = [row[0].crossing for row in expected]
            self.assertEqual([p.phase for p in pins], [F(i, rate) for i in range(1, 5)])
            self.assertEqual([p.source for p in pins], [NEW] * 4 if rate == 1 else [OLD, NEW, NEW, NEW])
            for pumps in product(range(5), repeat=4):
                if sum(pumps) == 4:
                    self.assertEqual(play(receipt, pumps, camera=2, alpha=F(1, 4)), expected)
            # Replay each checkpoint with the original pins after the display has moved on.
            for i, (_, _, _, held) in enumerate(expected):
                for field, anchor, particle, after in expected[i + 1:]:
                    self.assertEqual(step(field, held), (anchor, particle, after))
                    held = after

    def test_camera_and_last_packet_change_the_held_result(self):
        receipt = Receipt(sources=((F(0), OLD),))

        def held(pumps, camera=0, alpha=F(1), packet=False):
            return play(receipt, pumps, camera=camera, alpha=alpha, use_packet=packet)[-1][-1]

        self.assertEqual(held([4]), held([1, 0, 1, 2], camera=2))
        self.assertNotEqual(held([4], packet=True), held([1] * 4, packet=True))
        self.assertNotEqual(held([4], packet=True), held([4], camera=2, packet=True))
        self.assertNotEqual(held([2, 2], packet=True), held([2, 2], alpha=F(1, 3), packet=True))
        self.assertNotEqual(held([4]), held([4], packet=True))

    def test_exact_phase_survives_period_wrap_and_subsample_source_change(self):
        # Both endpoints round to the same 48 kHz sample. The change lies
        # between them and a wrapped oscillator phase cannot identify its owner.
        edge = 1024 * 60
        epsilon = F(1, 10000)
        receipt = Receipt(world_start=F(edge - 1), sources=((F(0), OLD), (F(edge), NEW)))
        early, late = (replace(receipt, world_start=receipt.world_start + d).pin(1)
                       for d in (-epsilon, epsilon))
        self.assertEqual(round(800 * early.phase), round(800 * late.phase))
        self.assertEqual((early.source, late.source), (OLD, NEW))
        self.assertEqual(late.phase - early.phase, 2 * epsilon)
        cache = {}
        wrapped = resolve(late, cache)
        first = resolve(replace(late, phase=epsilon), cache)
        self.assertEqual(wrapped.air(2), first.air(2))
        self.assertIsNot(wrapped, first)

    def test_reach_in_radii_and_authored_order_at_the_cut(self):
        # The first two tie despite different strengths. The narrow nearby
        # draught is stronger in isolation but ranks below both at this root.
        candidates = (Draught(0, 10, 1), Draught(30, 10, 4), Draught(6, 1, 5),
                      Draught(10, 10, 9), Draught(5, 10, 2), Draught(0, 10, 0))
        source = replace(OLD, candidates=candidates)
        pin = Receipt(sources=((F(0), source),)).pin(1)
        for cap, indices in ((3, [3, 4, 0]), (8, [3, 4, 0, 1, 2])):
            ranked = resolve(replace(pin, cap=cap), {}).cohort
            self.assertEqual(ranked, tuple(candidates[i] for i in indices))

    def test_choose_once_per_actor_then_sample_at_each_position(self):
        pin = Receipt(rate=F(2)).pin(1)
        cache = {}
        field = resolve(pin, cache)
        self.assertEqual(field.cohort, (BROAD[1], BROAD[2], BROAD[0], WEST))
        other = resolve(replace(pin, actor=8, root=2), cache)
        self.assertEqual(other.cohort[-1], EAST)
        # At x=2 the kept west draught has half strength. Reselecting at
        # the particle instead gives the full east draught of the other actor.
        self.assertAlmostEqual(field.air(2) - other.air(2), 1.5)
        self.assertNotEqual(field.air(2), field.air(pin.root))
        self.assertAlmostEqual(field.air(-1), 2 + sin(tau * (92 / (120 * 1024) + 1 / 36)))
        self.assertIs(resolve(pin, cache), field)

    def test_remap_rebind_and_rollback_cannot_hit_stale_field(self):
        receipt = Receipt(rate=F(2))
        pin = receipt.pin(1)
        cache = {}
        retained = resolve(pin, cache)
        before = step(retained, 0)
        remap = replace(receipt, epoch=2, group_start=F(1, 3), world_start=F(1, 2))
        mapped = remap.pin(1)
        self.assertEqual((mapped.phase, mapped.source), (F(5, 6), NEW))
        for changed in (mapped, replace(pin, epoch=2), replace(pin, binding=2),
                        replace(pin, actor=8), replace(pin, root=2), replace(pin, cap=8),
                        replace(pin, phase=pin.phase + F(1, 10000)),
                        replace(pin, source=replace(OLD, zone_generation=2)),
                        replace(pin, source=replace(OLD, volume_generation=2))):
            fresh = resolve(changed, cache)
            self.assertIsNot(fresh, retained)
            self.assertEqual(fresh, resolve(changed, {}))
        self.assertNotEqual(step(resolve(mapped, cache), 0), before)
        cache.clear()
        self.assertEqual(step(retained, 0), before)
        self.assertEqual(step(resolve(pin, cache), 0), before)


    def test_zone_load_sorted_reach_pruning_parity(self):
        rng = Random(911)
        for cap in (0, 4, 8):
            for i in range(66):
                candidates = tuple(Draught(0, 4, 1 if i == 0 else j + 1) if i < 2 else
                                   Draught(rng.randrange(-5, 6), rng.randrange(1, 5),
                                           rng.randrange(-3, 4)) for j in range(64 if i < 2 else i))
                source = replace(OLD, candidates=candidates)
                pin = replace(Receipt().pin(1, cap=cap), source=source)
                idx = reach_index(source)
                actual, evals = bounded_sorted(pin, idx)
                expected = resolve(pin, {})
                self.assertEqual(actual, expected)
                self.assertEqual(tuple(map(id, actual.cohort)), tuple(map(id, expected.cohort)))
                if i < 2:
                    self.assertEqual(evals, cap)
        # Mismatched publication raises ValueError.
        src = replace(OLD, candidates=(WEST, EAST))
        idx = reach_index(src)
        other = replace(OLD, candidates=(EAST, WEST))
        self.assertRaises(ValueError, bounded_sorted, replace(Receipt().pin(1), source=other), idx)


def comparison_rows():
    for name, rising in (("tied reach", False), ("rising reach", True)):
        candidates = tuple(Draught(0, 4, i+1 if rising else 1) for i in range(64))
        source = replace(OLD, candidates=candidates)
        pin = Receipt(sources=((F(0), source),)).pin(1, cap=4)
        expected = resolve(pin, {})
        actual, distances = bounded_sorted(pin, reach_index(source))
        if (actual != expected or step(actual, 0) != step(expected, 0)
                or any(a is not b for a, b in zip(actual.cohort, expected.cohort))):
            raise AssertionError("wind selection or held response")
        yield ("D15 Y1 " + name, "distance evaluations", len(candidates), distances,
               "One actor at the center of 64 directional volumes, four slots. Compare full ranking with zone-load descending-reach pruning. Charge every distance evaluation.")


if __name__ == "__main__":
    unittest.main()
