"""AN3/FM4. Unit-rate shot segments with frozen Step 8 body rows, in 60 Hz ticks."""
from fractions import Fraction
from math import ceil
from typing import NamedTuple
import unittest


FILM = (24000, 1001)
SEGMENT = ("take", 7, "actor", 12)  # occurrence, generation and cut side in this fixture


def shutter(frame, count, project):
    """Common denominator, followed by tap numerators and the separate center."""
    p, q = project
    if not 1 <= count <= 16 or min(p, q) <= 0:
        raise ValueError("shutter")
    times = [(4*count*frame+count+2*i+1)*60*q for i in range(count)]
    times.append((4*count*frame+2*count)*60*q)
    return 4*count*p, times


class Row(NamedTuple):
    segment: tuple
    cel: int
    tick: int
    silhouette: int


class Checkpoint(NamedTuple):
    """A single silent lookahead receipt. Only the producer integrates tick 6."""
    published: int = 5
    pending: tuple = ()
    events: tuple = ()

    def prepare(self):
        if self.published != 5 or self.pending:
            raise ValueError("duplicate execution")
        return self._replace(pending=(Row(SEGMENT, 1, 6, 1), "blink"))

    def accept(self, tick):
        if not self.pending or self.pending[0].tick != tick or tick != self.published+1:
            raise ValueError("out of order")
        return Checkpoint(tick, (), self.events+(self.pending[1],))


def select(grid, rate, hold, bank, *, segment=SEGMENT, limits=(-100, 2000), reuse=True):
    """Resolve one uninterrupted cadence segment without touching playback."""
    den, samples = grid
    a, b = rate
    span = 60*b*hold
    selected, reads = [], 0
    prior = None
    for stamp in samples:
        if not limits[0]*den <= stamp < limits[1]*den:
            raise ValueError("split occurrence")
        cel = stamp*a // (den*span)
        if not reuse or prior is None or prior.cel != cel:
            tick = -((-cel*span)//a)
            # Reject missing, skipped or foreign rows. This control has no
            # certified fractional boundary sample or extra source handles.
            if not limits[0] <= tick < limits[1] or tick*a//span != cel:
                raise ValueError("no eligible tick")
            prior = bank.get(tick)
            reads += 1
            if prior is None or prior[:3] != (segment, cel, tick):
                raise ValueError("missing latch")
        selected.append(prior)
    return selected, reads


def compose(t, row, second_support=None):
    """Fixed torso and camera. One grip follows a translating common carrier."""
    grip = 8*t
    if second_support is not None and abs(grip-second_support) > 2:
        raise ValueError("veto coupled hold")
    return row.silhouette, t-5, grip


class ShutterCelTests(unittest.TestCase):
    def test_exact_cadence_and_tick_floor_across_720_frames(self):
        counts = {(8, 2): 118, (8, 3): 79, (16, 2): 134, (16, 3): 88}
        for rate in (FILM, (24, 1), (30, 1), (60, 1)):
            p, q = rate
            for (n, h), expected in counts.items():
                # Independent bank from chronological 60 Hz Step 8 crossings.
                bank = {}
                for tick in range(2000):
                    cel = tick*p//(60*q*h)
                    if tick == 0 or cel != (tick-1)*p//(60*q*h):
                        bank[tick] = Row(SEGMENT, cel, tick, cel % 2)
                affected = direct = grouped = 0
                for frame in range(720):
                    grid = shutter(frame, n, rate)
                    den, samples = grid
                    rows, reads = select(grid, rate, h, bank)
                    independent, full = select(grid, rate, h, bank, reuse=False)
                    self.assertEqual(rows, independent)
                    self.assertTrue(all(r.cel == frame//h for r in rows))
                    grouped += reads
                    direct += full
                    affected += any((s//den)*p//(60*q*h) != frame//h for s in samples[:-1])
                self.assertEqual(affected, expected if rate == FILM else 0)
                self.assertEqual((direct, grouped), (720*(n+1), 720))

    def test_turn_at_tick_5_005_keeps_facial_and_carrier_time(self):
        bank = {0: Row(SEGMENT, 0, 0, 0), 6: Row(SEGMENT, 1, 6, 1)}
        for n, early in ((8, 2), (16, 5)):
            grid = shutter(2, n, FILM)
            den, samples = grid
            times = [Fraction(s, den) for s in samples]
            self.assertEqual(sum(t < 6 for t in times[:-1]), early)
            rows, _ = select(grid, FILM, 2, bank)
            self.assertEqual([r.silhouette for r in rows], [1]*(n+1))
            self.assertEqual(sum(int(t >= 6) for t in times[:-1]), n-early)
            # Stationary torso, eye pans 1 px/tick, grip on an 8 mm/tick rail.
            _, eye, grip = zip(*(compose(t, r) for t, r in zip(times, rows)))
            self.assertEqual(len(set(eye)), n+1)
            self.assertGreater(8*rows[0].tick-grip[0], 2)
            self.assertEqual(eye[-1], Fraction(201, 160))
            self.assertEqual(grip[-1], Fraction(1001, 20))
            self.assertRaisesRegex(ValueError, "veto", compose, times[0], rows[0], 48)

    def test_override_crosses_inside_exposure_and_negative_preroll(self):
        # At 32 Hz On2s the exact center of frame 1 at 24 fps is a new cel.
        rate = (32, 1)
        bank = {ceil(Fraction(15*c, 4)): Row(SEGMENT, c, ceil(Fraction(15*c, 4)), c)
                for c in (-1, 0, 1)}
        for n in (8, 16):
            rows, reads = select(shutter(1, n, (24, 1)), rate, 2, bank)
            self.assertEqual([x.cel for x in rows], [0]*(n//2)+[1]*(n//2+1))
            self.assertEqual(reads, 2)
            before, _ = select(shutter(-1, n, (24, 1)), rate, 2, bank)
            self.assertEqual([x.tick for x in before], [-3]*(n+1))

    def test_shard_resume_and_cut_refuse_foreign_or_missing_latch(self):
        den, times = shutter(2, 16, FILM)
        first, rest = (den, times[:5]), (den, times[5:])
        bank = {6: Row(SEGMENT, 1, 6, 1)}
        full, _ = select((den, times), FILM, 2, bank)
        early, _ = select(first, FILM, 2, bank)
        late, _ = select(rest, FILM, 2, dict(bank))
        self.assertEqual(early+late, full)
        self.assertEqual(select((den, times), FILM, 2, dict(bank))[0], full)
        for invalid in ({}, {6: bank[6]._replace(segment=("take", 8, "actor", 12))},
                        {6: bank[6]._replace(cel=0)}, {6: bank[6]._replace(tick=5)}):
            self.assertRaisesRegex(ValueError, "missing latch", select, first, FILM, 2, invalid)
        # A cut at 6 excludes the future latch even though every early tap is in range.
        self.assertRaisesRegex(ValueError, "no eligible tick", select, first, FILM, 2, bank,
                               limits=(0, 6))
        self.assertRaisesRegex(ValueError, "split occurrence", select, (den, times), FILM, 2,
                               bank, limits=(0, Fraction(13, 2)))
        # More than one cel per tick. [1/2,1) has no eligible tick.
        self.assertRaisesRegex(ValueError, "no eligible tick", select, (4, [3]), (240, 1), 2, {})

    def test_failed_export_keeps_lookahead_and_event_separate(self):
        live = Checkpoint()
        staged = live.prepare()
        self.assertRaises(ValueError, staged.prepare)
        self.assertRaises(ValueError, staged.accept, 7)
        grid = shutter(2, 16, FILM)
        attempts = []
        for state in (staged, Checkpoint(*staged), Checkpoint().prepare()):
            # Retry from the pinned checkpoint or seek silently from the reset.
            row, _ = state.pending
            rows, _ = select(grid, FILM, 2, {row.tick: row})
            samples = tuple(compose(Fraction(t, grid[0]), r) for t, r in zip(grid[1], rows))
            attempts.append(samples)
            self.assertEqual((state.published, state.events), (5, ()))
        self.assertEqual(attempts, [attempts[0]]*3)
        accepted = staged.accept(6)
        self.assertEqual(accepted.events, ("blink",))
        self.assertRaises(ValueError, accepted.accept, 6)
        self.assertEqual(live, Checkpoint())


if __name__ == "__main__":
    unittest.main()
