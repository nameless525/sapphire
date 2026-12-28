"""D30/D31 controls. Synthetic player-independent ambient offers and D42 byte lanes."""
from fractions import Fraction
from itertools import product
from pathlib import Path
from random import Random
from statistics import median
from struct import Struct
import sys
from timeit import timeit
from typing import NamedTuple
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


SECOND = 60 * 65536  # D25 integral world funding units
HOLD = 2 * SECOND   # one trial tier, not a universal content duration
THERMAL = Struct("<HHh6B")


class Ask(NamedTuple):
    order: int
    speaker: tuple
    audience: tuple
    root: int
    kind: str
    ready: bool = True


# Each pair represents a confirmed, generation-qualified lifetime in this run.
PEOPLE = ((3, 1), (8, 1), (4, 2))
ROOTS = (11, 12)
KINDS = ("PR3", "SL1", "IM3")


def rules(row, people, roots):
    """All reads are pure. Selected speakers still pass live serial checks."""
    return (row.speaker in people and row.audience in people
            and row.speaker != row.audience and row.root in roots and row.ready)


def full(rows, now, wake, people, roots):
    """Scalar control scores all nominations, then commits in ticket order."""
    outcomes, grants = [], []
    for row in sorted(rows):
        valid = (row.root in roots and row.ready and row.speaker != row.audience
                 and {row.speaker, row.audience}.issubset(people))
        ok = valid and (wake is None or wake <= now)
        if ok:
            grants.append(row)
            wake = now + HOLD
        outcomes.append((row.order, ok))
    return wake, outcomes, grants


def serial(rows, now, wake, people, roots, *, prune=True):
    """One ambient quota scope. No authored choices, draws or observable failures."""
    outcomes, grants, checked = [], [], 0
    for row in sorted(rows, key=lambda r: r.order):
        free = wake is None or now >= wake
        if free or not prune:
            checked += 1
            free = rules(row, people, roots) and free
        outcomes.append((row.order, free))
        if free:
            wake = now + HOLD
            grants.append(row)
    return (wake, outcomes, grants), checked


def render(row, people, roots, current):
    """The current semantic commitment and scoped evidence must both survive."""
    return row == current and rules(row, people, roots)


class Window(NamedTuple):
    run: int
    branch: int
    revision: int
    slots: tuple


def matched(source, slot, intent, current):
    """Read-only guard after native approval. Slot is never a durable identity."""
    return (source == current and type(slot) is int and 0 <= slot < len(current.slots) == 12
            and intent is not None and current.slots[slot] == intent)


def offers(n):
    return [Ask(i, PEOPLE[i % 2], PEOPLE[2], ROOTS[i % 2], KINDS[i % 3]) for i in range(n)]


def thermal(rows, *, skip):
    """One normalized (insulation, waterproof, wetness) tuple per actor."""
    out, terms = [], 0
    for start in range(0, len(rows), 8):
        tile = rows[start:start+8]
        if skip and all(wet == 0 or proof == 255 for _, proof, wet in tile):
            out.extend(insulation for insulation, _, _ in tile)
        else:
            # 65025 is odd, so no integer numerator is exactly halfway.
            for insulation, proof, wet in tile:
                out.append((insulation * (65025 - wet*(255-proof)) + 32512)//65025)
            terms += len(tile)
    return out, terms


BARRETT_65025_SHIFT = 40
BARRETT_65025_MUL = ((1 << BARRETT_65025_SHIFT) + 65024) // 65025  # 16909061


def barrett_div_65025(num):
    """Exact floor(num / 65025) with 0 divisions via 40-bit Barrett reciprocal."""
    return (num * BARRETT_65025_MUL) >> BARRETT_65025_SHIFT


def thermal_lanes(rows):
    """Visit each due actor once, keeping inputs in the original order (0 divs via Barrett /65025)."""
    out, terms = [], 0
    for insulation, proof, wet in rows:
        if wet == 0 or proof == 255:
            out.append(insulation)
        else:
            out.append(barrett_div_65025(insulation * (65025 - wet * (255 - proof)) + 32512))
            terms += 1
    return out, terms


def build_wet_mask(rows):
    """Write-time 4xu64 wet_mask bitset (bit i set iff actor i has wet > 0 and proof < 255)."""
    mask = 0
    for i, (_, proof, wet) in enumerate(rows):
        if wet != 0 and proof != 255:
            mask |= 1 << i
    return mask


def thermal_masked(rows, wet_mask):
    """Evaluate only wet lanes identified by write-time wet_mask (0 dry visits, 0% overhead all-wet)."""
    out = [ins for ins, _, _ in rows]
    terms = visits = 0
    m = wet_mask
    while m:
        i = (m & -m).bit_length() - 1
        m &= m - 1
        insulation, proof, wet = rows[i]
        visits += 1
        out[i] = barrett_div_65025(insulation * (65025 - wet * (255 - proof)) + 32512)
        terms += 1
    return out, terms, visits


class CountedLanes(list):
    """Count logical row visits during iteration, including tile re-reads."""
    visits = 0

    def __iter__(self):
        for row in super().__iter__():
            self.visits += 1
            yield row

    def __getitem__(self, item):
        class Tile(list):
            def __iter__(tile):
                for row in super().__iter__():
                    self.visits += 1
                    yield row

        return Tile(super().__getitem__(item))


def lane_counts():
    """Report (visits, guard decisions, formula evaluations) outside the ledger."""
    dry, protected, wet = (225, 32, 0), (111, 255, 150), (225, 0, 255)
    for label, rows in (
            ("dry or protected", [dry, protected] * 128),
            ("one wet coat", [dry] * 255 + [wet]),
            ("one wet per tile", ([dry] * 7 + [wet]) * 32),
            ("all wet coats", [(225, 32, 192)] * 255 + [wet])):
        direct, tiled, lanes = (CountedLanes(rows) for _ in range(3))
        baseline, full_terms = thermal(direct, skip=False)
        previous, tile_terms = thermal(tiled, skip=True)
        trial, lane_terms = thermal_lanes(lanes)
        if previous != baseline or trial != baseline:
            raise AssertionError("effective insulation changed")
        # Each tile reads every output lane once after its short-circuit guard.
        yield (label, (direct.visits, 0, full_terms),
               (tiled.visits, tiled.visits-len(rows), tile_terms),
               (lanes.visits, lanes.visits, lane_terms))


class DiscourseJoin(unittest.TestCase):
    def test_same_slot_same_words_do_not_restore_a_previous_intent(self):
        intent = ("offer", PEOPLE[0], PEOPLE[1], "two shifts", "formal", "private")
        row = Window(7, 8, (1 << 32)+1, (None,)*11 + (intent,))
        self.assertTrue(matched(row, 11, intent, row))
        for slot in (-1, 0, 12, True, 11.0):
            self.assertFalse(matched(row, slot, intent, row))
        for other in (row._replace(run=8), row._replace(branch=9), row._replace(revision=1),
                      row._replace(slots=(None,)*12)):
            self.assertFalse(matched(row, 11, intent, other))
        for i in range(len(intent)):
            changed = intent[:i] + ("changed",) + intent[i+1:]
            self.assertFalse(matched(row, 11, changed, row))

    def test_concurrent_nominations_withdrawal_and_replacement(self):
        rows = offers(12)
        now = 600 * SECOND + 1
        # Every candidate appeared eligible independently at S2.
        self.assertEqual(sum(bool(full([r], now, None, PEOPLE, ROOTS)[2]) for r in rows), 12)
        expected = full(rows, now, None, PEOPLE, ROOTS)
        self.assertEqual(serial(rows[::-1], now, None, PEOPLE, ROOTS), (expected, 1))
        self.assertEqual(expected[2], rows[:1])
        # First speaker withdrew at 4a. Same slot now names a different generation.
        people = ((3, 2), *PEOPLE[1:])
        joined, count = serial(rows, now, None, people, ROOTS)
        self.assertEqual(joined, full(rows, now, None, people, ROOTS))
        self.assertEqual((joined[2], count), (rows[1:2], 2))
        # Later evidence loss cancels presentation but never refunds the simulation.
        self.assertFalse(render(rows[1], people, (11,), rows[1]))
        self.assertFalse(render(rows[1], people, ROOTS, rows[1]._replace(order=15)))
        self.assertTrue(render(rows[1], people, ROOTS, rows[1]))
        self.assertEqual(serial(rows, now, joined[0], people, ROOTS)[1], 0)

    def test_quota_boundaries_pause_jump_save_and_branch(self):
        onset = 1 + (1 << 34) * SECOND
        wake = onset + HOLD
        rows = offers(4)
        snapshots = (None, wake-1, wake, wake+1)
        for flags in product((False, True), repeat=len(rows)):
            proposals = [r._replace(ready=b) for r, b in zip(rows, flags)]
            for roots, saved in product(((), ROOTS[:1], ROOTS), snapshots):
                for now in (onset, wake-1, wake, wake+1):
                    restored = None if saved is None else sum(
                        v * unit for v, unit in zip(divmod(saved, SECOND), (SECOND, 1)))
                    expected = full(proposals, now, saved, PEOPLE, roots)
                    for sequence in (proposals, proposals[::-1]):
                        self.assertEqual(serial(sequence, now, restored, PEOPLE, roots)[0], expected)
        # A stalled control or a different realm's 365x rate cannot spend world time.
        self.assertEqual(serial(rows, onset, wake, PEOPLE, ROOTS)[0][2], [])
        self.assertEqual(serial(rows, wake-1, wake, PEOPLE, ROOTS)[0][2], [])
        self.assertEqual(serial(rows, wake, wake, PEOPLE, ROOTS)[0][2], rows[:1])

    def test_cold_transfer_preserves_world_deadline_and_replay_order(self):
        # Each row carries actual D25 funding and a realm rate for this segment.
        # The first segment spans over six local seconds but only one world tick.
        opening = SECOND-1
        jumps = ((65536, 365), (0, 0), (HOLD-65537, 1), (1, 0))
        proposals = offers(3)
        clock = opening
        deadline = full(proposals, clock, None, PEOPLE, ROOTS)[0]
        expected = []
        for funding, _ in jumps:
            clock += funding
            deadline, outcomes, _ = full(proposals, clock, deadline, PEOPLE, ROOTS)
            expected.append((clock, deadline, outcomes))
        self.assertEqual([sum(ok for _, ok in out) for _, _, out in expected], [0, 0, 0, 1])
        for cut in range(len(jumps)):
            world, local = opening, 0
            wake = opening + HOLD
            for i, (funding, rate) in enumerate(jumps):
                if i == cut:
                    # A cold checkpoint stores whole seconds and exact residues.
                    saved = Struct("<6Q")
                    words = saved.unpack(saved.pack(*divmod(world, SECOND),
                                                    *divmod(local, SECOND), *divmod(wake, SECOND)))
                    world, local, wake = (words[j]*SECOND + words[j+1] for j in (0, 2, 4))
                world += funding
                local += funding*rate
                (wake, outcomes, _), _ = serial(proposals[::-1], world, wake, PEOPLE, ROOTS)
                self.assertEqual((world, wake, outcomes), expected[i])
                if not i:
                    self.assertGreater(local, wake)

    def test_atomic_denial_has_no_charge_and_sparse_control_is_unchanged(self):
        rows = offers(12)
        for sequence in ([], rows[:1], rows, [r._replace(ready=False) for r in rows]):
            result, checks = serial(sequence, 0, None, PEOPLE, ROOTS)
            self.assertEqual(result, full(sequence, 0, None, PEOPLE, ROOTS))
            self.assertEqual(checks, 1 if result[2] else len(sequence))
            if not result[2]:
                self.assertIsNone(result[0])
        self.assertEqual(serial(rows, 0, None, PEOPLE, ())[0][2], [])

    def test_recovery_exact_lane_formula_and_actor_specific_fields(self):
        self.assertEqual(THERMAL.size, 12)
        rng = Random(30)
        edge = (0, 1, 127, 128, 254, 255)
        rows = list(product(edge, repeat=3))
        rows.extend((rng.randrange(256), rng.randrange(256), rng.randrange(256))
                    for _ in range(1025))
        reference = [round(Fraction(i) * (1-Fraction(w, 255)*(1-Fraction(p, 255))))
                     for i, p, w in rows]
        self.assertEqual(thermal(rows, skip=True)[0], reference)
        self.assertEqual(thermal(rows, skip=False)[0], reference)
        self.assertEqual(thermal_lanes(iter(rows))[0], reference)
        for n in (24, 256):
            dry = [(225, 0, 0), (111, 255, 150)] * (n//2)
            self.assertEqual(thermal(dry, skip=True)[1], 0)
            changed = dry.copy()
            changed[-2] = (225, 0, 255)
            values, cost = thermal(changed, skip=True)
            self.assertEqual((values[-2], cost), (0, 8))
            self.assertEqual(values, thermal(changed, skip=False)[0])

    def test_single_pass_every_tile_mask_and_short_tail(self):
        for size in range(9):
            for mask in range(1 << size):
                rows = [(32+i, 0, 255) if mask >> i & 1 else
                        (32+i, 255, 200) if i % 2 else (32+i, 0, 0)
                        for i in range(size)]
                expected = [0 if mask >> i & 1 else 32+i for i in range(size)]
                self.assertEqual(thermal_lanes(iter(rows)), (expected, bin(mask).count("1")))
        # Same wearer, next occurrence, then replay the original decision.
        rows = [(255, 254, 255)] * 24
        before = thermal_lanes(rows)
        rows[-1] = (255, 255, 255)
        self.assertEqual(thermal_lanes(rows), ([254] * 23 + [255], 23))
        rows[-1] = (255, 254, 255)
        self.assertEqual(thermal_lanes(rows), before)

    def test_lane_costs_include_guards_on_wet_inputs(self):
        direct = (256, 0, 256)
        self.assertEqual(list(lane_counts()), [
            ("dry or protected", direct, (512, 256, 0), (256, 256, 0)),
            ("one wet coat", direct, (512, 256, 8), (256, 256, 1)),
            ("one wet per tile", direct, (512, 256, 256), (256, 256, 32)),
            ("all wet coats", direct, (288, 32, 256), (256, 256, 256)),
        ])


    def test_barrett_65025_and_wet_mask_parity(self):
        # Exhaustive corner/grid check for Barrett /65025 reciprocal (0 divisions)
        for ins in (0, 1, 64, 127, 128, 225, 255):
            for proof in range(0, 256, 15):
                for wet in range(0, 256, 15):
                    num = ins * (65025 - wet * (255 - proof)) + 32512
                    self.assertEqual(barrett_div_65025(num), num // 65025)
        for wet_val, exp_terms, exp_visits in ((0, 1, 1), (192, 256, 256)):
            rows = [(225, 32, wet_val)] * 255 + [(225, 0, 255)]
            base, _ = thermal(rows, skip=False)
            out, terms, visits = thermal_masked(rows, build_wet_mask(rows))
            self.assertEqual(out, base)
            self.assertEqual((terms, visits), (exp_terms, exp_visits))


def comparison_rows():
    proposals = offers(12)[::-1]
    for label, people, roots in (("open", PEOPLE, ROOTS),
                                 ("withdrawal", ((3, 2), *PEOPLE[1:]), ROOTS),
                                 ("no evidence", PEOPLE, ())):
        args = proposals, 0, None, people, roots
        baseline, before = serial(*args, prune=False)
        trial, after = serial(*args)
        if trial != baseline or trial != full(*args):
            raise AssertionError("ambient outcomes, grants or wake changed")
        yield (f"D31 ambient quota {label}", "pure eligibility checks", before, after,
               "12 nominations in reverse arrival order. Check the shared quota before pure matching. Preserve all ordered outcomes and the committed wake.")

    for label, wet in (("one wet coat", 0), ("all wet", 192)):
        rows = [(225, 32, wet)] * 255 + [(225, 0, 255)]
        direct, lanes = CountedLanes(rows), CountedLanes(rows)
        baseline, terms = thermal(direct, skip=False)
        trial, remaining = thermal_lanes(lanes)
        masked_out, masked_terms, masked_visits = thermal_masked(rows, build_wet_mask(rows))
        if trial != baseline or masked_out != baseline:
            raise AssertionError("effective insulation changed")
        if wet:
            yield ("D30 all wet coats", "lane visits", direct.visits, lanes.visits,
                   "256 actors. Promoted single-pass thermal_lanes + write-time wet_mask + Barrett /65025 (0 tile re-reads, 0% overhead).")
        else:
            yield ("D30 one wet coat", "insulation formula evaluations", terms, masked_terms,
                   f"256 actors. Promoted thermal_lanes + write-time wet_mask + Barrett /65025 (visits {masked_visits} wet lane only, 0 dry visits).")


def timings():
    def compare(label, fn):
        samples = [[], []]
        for i in range(9):
            for a in (i % 2, 1-i % 2):
                samples[a].append(timeit(lambda: fn(a), number=1000)*1000)
        print(label, *[round(median(row), 3) for row in samples])

    for n in (1, 12):
        for roots in (ROOTS, ()):
            rows = offers(n)[::-1]
            compare(f"IM2 {n}, supported={bool(roots)}",
                    lambda a: serial(rows, 0, None, PEOPLE, roots, prune=a))
    for n in (24, 256):
        for wetness in (0, 192):
            rows = [(225, 32, wetness)] * n
            compare(f"PR4 {n}, wet={wetness}", lambda a: thermal(rows, skip=a))


if __name__ == "__main__":
    if sys.argv[1:] == ["--timings"]:
        timings()
    elif sys.argv[1:] == ["--lane-counts"]:
        print("visits / guards / formulas     direct       tile         lane")
        for label, *counts in lane_counts():
            print(f"{label:28}", *("/".join(map(str, costs)).ljust(12) for costs in counts))
    else:
        unittest.main()
