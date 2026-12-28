"""D43 verified plant rows through D11 admission. One pinned, ordered producer.

Stream fixture with one mono unity cue per foot, fixed clip length, no steals
and no overlay. Other voices and DSP tails consume externally reserved slots.
"""
from copy import deepcopy
import sys
from pathlib import Path
from struct import Struct
from typing import NamedTuple
import unittest

if __package__:
    from .test_m7_creature_gaits import cook, stage_plants
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_creature_gaits import cook, stage_plants


SCOPE = Struct("<10Q")
ROW = Struct("<qHHHBB")
FULL = Struct("<10QqQHHHBB")
MAX = 2**64 - 1
BASE = 100 * 3600 * 48000
PAGE = 16384


class Scope(NamedTuple):
    run: int
    roster: int
    control: int
    actor: int
    generation: int
    clip: int
    interval: int
    denominator: int
    origin: int
    binding: int


class Landing(NamedTuple):
    loop: int
    numerator: int
    sample: int
    marker: int
    foot: int
    surface: int


def align(n, unit=128):
    return (n + unit-1) // unit * unit


def extent(n, contexts, shared):
    # Header and cursors, 12 limb/cue pairs, 12 deadlines, 6 (end, origin ID)
    # slots, one status per landing. All streams in a single page allocation.
    common = 128 + align(12 * 16) + align(12 * 8) + align(6 * 16) + align(n)
    if shared:
        return common + align(n * ROW.size) + align(contexts * SCOPE.size)
    return common + align(n * FULL.size)


def validate(scope, plant):
    if (type(scope) is not Scope or type(plant) is not Landing
            or any(type(x) is not int or not 0 <= x <= MAX for x in scope)
            or scope.origin > MAX - 800 or not scope.denominator
            or any(type(x) is not int for x in plant)
            or not -(2**63) <= plant.loop < 2**63
            or not 0 <= plant.numerator <= min(65535, scope.denominator)
            or not 0 <= 800 * plant.numerator - plant.sample * scope.denominator < scope.denominator
            or not 0 <= plant.marker <= 65535
            or not 0 <= plant.foot < 12 or not 0 <= plant.surface < 16):
        raise ValueError("plant outside profile")


def pack(rows, count, contexts, available):
    """Private wave built only from validated gait output. Never rebind a live index."""
    if (type(count) is not int or not 0 <= count < 2**32 or type(contexts) is not int
            or not 0 <= contexts <= 256 or type(available) is not int
            or available < align(extent(count, contexts, True), PAGE)):
        raise BufferError("plant reservation")
    scopes, body = bytearray(), bytearray()
    previous = None
    for i, (scope, plant) in enumerate(rows):
        if i >= count:
            raise BufferError("plant count")
        validate(scope, plant)
        if scope != previous:
            index = len(scopes) // SCOPE.size
            if index == contexts:
                raise BufferError("interval reservation")
            scopes.extend(SCOPE.pack(*scope))
            previous = scope
        body.extend(ROW.pack(*plant[:4], index, plant.foot | plant.surface << 4))
    return bytes(scopes), bytes(body)


def walk(scopes, body):
    if len(scopes) % SCOPE.size or len(scopes) > 256 * SCOPE.size or len(body) % ROW.size:
        raise ValueError("plant extent")
    previous, scope = -1, None
    for loop, numerator, sample, marker, index, pair in ROW.iter_unpack(body):
        if index != previous:
            if index != previous + 1 or index >= len(scopes) // SCOPE.size:
                raise ValueError("interval index")
            scope = Scope(*SCOPE.unpack_from(scopes, index * SCOPE.size))
            previous = index
        yield scope, Landing(loop, numerator, sample, marker, pair & 15, pair >> 4)
    if (previous + 1) * SCOPE.size != len(scopes):
        raise ValueError("unused intervals")


def verified(reader, table, body, window=None):
    """Preflight the complete immutable producer before yielding its first row."""
    if type(table) is not bytes or type(body) is not bytes:
        raise ValueError("mutable wave")
    previous = None
    for s, p in reader(table, body):
        validate(s, p)
        if window is not None:
            at = s.origin + p.sample
            if not window[0] <= at < window[1]:
                raise ValueError("outside wave")
            remainder = 800 * p.numerator - p.sample * s.denominator
            if previous is not None:
                tick, num, den = previous
                if at < tick or (at == tick and remainder * den < num * s.denominator):
                    raise ValueError("reversed crossing")
            previous = at, remainder, s.denominator
    yield from reader(table, body)


def unpack(scopes, body):
    return verified(walk, scopes, body)


def wave(size):
    # Same phase and surface over a pinned four-release trial. Include the
    # previous control's right edge and retain the last edge for the next pump.
    if size == 384:
        limbs, start = 12, 2**60
        spans = ((start, 0, 1, 5), (start + 64, 1, 5, 5))
    elif size == 3202:
        limbs, start = 2, -2
        spans = ((0, 0, 1, 3), (3200, 1, 3, 3))
    else:
        raise ValueError("unknown fixture")
    gait = cook(2, [(i, i-6 if limbs == 12 else 0, [(0, True), (1, False)])
                    for i in range(limbs)])
    plants, _ = stage_plants(gait, start, spans, lambda *args: None)
    for control in range(5):
        for sample, interval, foot, marker, loop, num, den in plants:
            if not control and sample != 800:
                continue
            scope = Scope(1, 2, control, 3, 4, control + 7, interval, den,
                          BASE + (control-1) * 800, 99)
            yield scope, Landing(loop, num, sample, marker, foot, 0)


class Ledger:
    """Single owner. Explicit pauses hold its local time. No-carry does not."""
    def __init__(self, scope):
        self.owner = scope.run, scope.roster, scope.actor, scope.generation
        self.binding = scope.binding
        self.ready = [0] * 12
        self.end = [0] * 6
        self.now = 0
        self.next = BASE

    def release(self, rows, paused=False, room=lambda sample: (24, 32, 16)):
        # rows have already passed D11's unique occurrence merge. External
        # headroom excludes this ledger's six possible mono unity voices.
        rows = tuple(rows)
        cursor = self.next
        for s, p in rows:
            validate(s, p)
            at = s.origin + p.sample
            if not cursor <= at < self.next + 800:
                raise ValueError("outside release")
            cursor = at
        return self.release_verified(rows, paused, room)

    def release_verified(self, rows, paused=False, room=lambda sample: (24, 32, 16)):
        """Consume a preflighted span. Output tuples are the test oracle's trace."""
        output = []
        for s, p in rows:
            at = s.origin + p.sample
            t = self.now + at - self.next
            if (s.run, s.roster, s.actor, s.generation) != self.owner or s.binding != self.binding:
                result = "stale"
            elif paused:
                result = "paused"
            elif self.ready[p.foot] > t:
                result = "cooldown"
            else:
                held = sum(end > t for end in self.end)
                if held >= min(6, *room(at)):
                    result = "capacity"
                else:
                    slot = next(i for i, end in enumerate(self.end) if end <= t)
                    self.end[slot] = t + 960
                    self.ready[p.foot] = t + 3840
                    result = "start"
            output.append((at, s, p, result))
        self.next += 800
        if not paused:
            self.now += 800
        return output


class Plants(unittest.TestCase):
    def test_four_controls_complete_rows_and_decisions(self):
        self.assertEqual((SCOPE.size, ROW.size, FULL.size), (80, 16, 104))
        for size, n, edges, grants, pages in ((384, 1542, 6, 12, (10, 2)),
                                              (3202, 12810, 2, 2, (83, 14))):
            rows = list(wave(size))
            self.assertEqual(len(rows), n)
            self.assertEqual(tuple(align(extent(n, 9, shared), PAGE)//PAGE
                                   for shared in (False, True)), pages)
            available = pages[1] * PAGE
            for limit, space in ((n-1, available), (n, available-1)):
                self.assertRaises(BufferError, pack, rows, limit, 9, space)
            image = pack(rows, n, 9, available)
            restored = list(unpack(*image))
            self.assertEqual(restored, rows)
            # The compact stream reconstructs the complete image, including
            # the interval dictionary ordinal in the reference record.
            def full(items):
                index, previous, data = -1, None, bytearray()
                for scope, plant in items:
                    if scope != previous:
                        index += 1
                        previous = scope
                    data.extend(FULL.pack(*scope, *plant[:4], index, *plant[4:]))
                return data
            self.assertEqual(full(restored), full(rows))
            self.assertEqual(sum(s.origin + p.sample == BASE+3200 for s, p in rows), edges)
            def consume(items):
                ledger = Ledger(items[0][0])
                result = []
                for _ in range(5):  # include a no-crossing control to drain the final edge
                    span = [(s, p) for s, p in items
                            if ledger.next <= s.origin + p.sample < ledger.next + 800]
                    result.extend(ledger.release(span))
                return result
            result = consume(restored)
            self.assertEqual(result, consume(rows))
            self.assertEqual(len(result), n)
            self.assertEqual(sum(r[-1] == "start" for r in result), grants)
            expected = ([(0, i) for i in range(0, 12, 2)] + [(970, i) for i in range(1, 12, 2)]
                        if size == 384 else [(0, 0), (0, 1)])
            self.assertEqual([(t-BASE, p.foot) for t, _, p, why in result if why == "start"],
                             expected)
            self.assertEqual(sum(r[-1] == "capacity" for r in result), 192 if size == 384 else 0)
            self.assertEqual([r[0] for r in result[-edges:]], [BASE+3200] * edges)

    def test_repeated_clip_pause_restart_and_right_edge(self):
        s, p = next(wave(384))
        for pause in (False, True):
            ledger = Ledger(s)
            self.assertEqual(ledger.release([(s, p)])[0][-1], "start")
            ledger.release([], paused=pause)
            for _ in range(2 + pause):
                ledger.release([])
            # New clip, same owner, emitter and cue. Device restart preserves
            # logical clocks, grants and leases. Stale edges cannot steal.
            ledger = deepcopy(ledger)  # restore logical state without any device cursor
            again = s._replace(clip=100, control=5 + pause, origin=ledger.next, denominator=800)
            at = p._replace(numerator=640, sample=640)
            before = p._replace(numerator=639, sample=639)
            saved = deepcopy(vars(ledger))
            self.assertRaises(ValueError, ledger.release, [(again, at), (again, before)])
            self.assertEqual(vars(ledger), saved)
            result = ledger.release([(again, before), (again._replace(binding=100), at),
                                     (again._replace(generation=5), at), (again, at)])
            self.assertEqual([r[-1] for r in result], ["cooldown", "stale", "stale", "start"])
            self.assertRaises(ValueError, ledger.release, [(again, at)])

    def test_paused_slot_holds_until_exact_local_end(self):
        s, p = next(wave(3202))
        ledger = Ledger(s)
        self.assertEqual(ledger.release([(s, p)])[0][-1], "start")
        other = p._replace(foot=1)
        # A paused edge cannot become a start on resume. 160 active samples
        # remain on the incumbent, even after a full silent control.
        self.assertEqual(ledger.release([(s._replace(control=1, origin=BASE), other)], paused=True)[0][-1],
                         "paused")
        resumed = s._replace(control=3, origin=BASE+1600, denominator=800)
        result = ledger.release([(resumed, other._replace(numerator=t, sample=t))
                                 for t in (159, 160)], room=lambda _: (1, 1, 1))
        self.assertEqual([r[-1] for r in result], ["capacity", "start"])

    def test_external_leases_and_denial_without_retry(self):
        s, p = next(wave(3202))
        # Independent shortages with 24 voices, paired stereo slabs or all
        # unity paths in use. A retiring speech tail frees the last slot at +384.
        for room in ((0, 8, 2), (1, 0, 2), (1, 1, 0)):
            ledger = Ledger(s)
            later = s._replace(control=1, origin=BASE, denominator=800)
            rows = [(s, p)] + [(later, p._replace(numerator=t, sample=t)) for t in (383, 384)]
            result = ledger.release(rows, room=lambda t: room if t < BASE+384 else (1, 1, 1))
            self.assertEqual([r[-1] for r in result], ["capacity", "capacity", "start"])
            self.assertEqual(ledger.ready[p.foot], 4224)

    def test_sparse_and_out_of_profile(self):
        s, p = next(wave(3202))
        self.assertEqual([extent(1, 1, shared) for shared in (False, True)], [896, 1024])
        self.assertRaises(BufferError, pack, [(s, p)], 1, 0, PAGE)
        for row in ((s._replace(denominator=0), p), (s._replace(origin=MAX-799), p),
                    (s._replace(clip=True), p), (s, p._replace(loop=2**63)),
                    (s, p._replace(sample=799)), (s, p._replace(foot=12)),
                    (s, p._replace(surface=16)), (s, p._replace(marker=65536))):
            self.assertRaises(ValueError, pack, [row], 1, 1, PAGE)

    def test_last_interval_and_full_fields(self):
        s, p = next(wave(3202))
        p = p._replace(numerator=65535, marker=65535, loop=-(2**63), surface=15, foot=11)
        rows = [(s._replace(interval=i, denominator=65535), p) for i in range(256)]
        image = pack(rows, 256, 256, PAGE*2)
        self.assertEqual(list(unpack(*image)), rows)
        self.assertRaises(BufferError, pack, rows, 256, 255, PAGE*2)
        self.assertRaises(BufferError, pack, rows, 256, 257, PAGE*2)
        wide = [(s._replace(denominator=65536), p._replace(numerator=65536))]
        self.assertRaises(ValueError, pack, wide, 1, 1, PAGE)


if __name__ == "__main__":
    unittest.main()
