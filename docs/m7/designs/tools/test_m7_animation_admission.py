"""AK19 ranked admission over prevalidated alternatives. Counts are offline work only."""
from dataclasses import dataclass
from itertools import product
from math import prod
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


class Need(NamedTuple):
    # One column per additive limit. IDs refer to immutable physical allocations.
    slots: tuple = (0, 0, 0, 0, 0)  # search, solved, Full, ClipOnly, rings
    bank: frozenset = frozenset()
    scene: frozenset = frozenset()  # same pages, also charged to D2


EMPTY = Need()
MIB = 1 << 20
ML = (1, 4, 1, 1, 2, 32*MIB, 24*MIB)


def validate(rows, sizes, base, caps):
    """Reject malformed input before taking minima, indexing pages or using zip."""
    def counts(values, width=None):
        return (isinstance(values, (tuple, list)) and (width is None or len(values) == width)
                and all(type(v) is int and v >= 0 for v in values))

    def check(item):
        if not isinstance(item, Need) or not counts(item.slots, 5):
            raise ValueError("invalid additive demand")
        for pool in (item.bank, item.scene):
            if not isinstance(pool, frozenset) or any(
                    type(p) is not int or not 0 <= p < len(sizes) for p in pool):
                raise ValueError("invalid physical page")
        if not item.scene <= item.bank:
            raise ValueError("scene pages must be in the shared bank")

    if not counts(sizes) or not counts(caps, 7):
        raise ValueError("invalid page sizes or caps")
    if not isinstance(rows, (tuple, list)):
        raise ValueError("missing ordered batch")
    check(base)
    for row in rows:
        if not isinstance(row, (tuple, list)):
            raise ValueError("missing ordered alternatives")
        for item in row:
            check(item)


def oracle(rows, sizes, base=EMPTY, caps=ML):
    """First feasible vector in the full Cartesian product, rebuilt from scratch."""
    validate(rows, sizes, base, caps)
    for rank in product(*(range(len(row)) for row in rows)):
        chosen = [base] + [row[i] for row, i in zip(rows, rank)]
        cost = [sum(column) for column in zip(*(item.slots for item in chosen))]
        for pool in ("bank", "scene"):
            cost.append(sum(size for k, size in enumerate(sizes)
                            if any(k in getattr(item, pool) for item in chosen)))
        if all(a <= b for a, b in zip(cost, caps)):
            return rank
    return None


def add(a, b):
    if len(a.slots) != 5 or len(b.slots) != 5:
        raise ValueError("invalid additive width")
    return Need(tuple(x+y for x, y in zip(a.slots, b.slots)),
                a.bank | b.bank, a.scene | b.scene)


def extra_bytes(rows, sizes, fixed, mandatory, pool, *, tight=None):
    """Lower bound on suffix bytes outside the prefix and common-page unions."""
    first = dict.fromkeys(getattr(fixed, pool) | getattr(mandatory, pool), -1)
    floor = [0] * (len(rows)+1)
    for i, row in enumerate(rows):
        least = None
        least_at_minimum = None
        for option in row:
            charge = 0
            for page in getattr(option, pool):
                # All alternatives at first mention can claim this page.
                # No earlier prefix can hold it. Later rows cannot claim it.
                if first.setdefault(page, i) == i:
                    charge += sizes[page]
            least = charge if least is None else min(least, charge)
            if tight is not None:
                # Preserve first mention over ALL original options. An
                # earlier search may have paid for one of these pages.
                pair = (option.slots[0], charge)
                if least_at_minimum is None or pair < least_at_minimum:
                    least_at_minimum = pair
        floor[i] = least
        if tight is not None:
            tight[i] = least_at_minimum[1]
    for i in reversed(range(len(rows))):
        floor[i] += floor[i+1]
        if tight is not None:
            tight[i] += tight[i+1]
    return floor


def minimum_solves(rows, searches, solved):
    """Exact two-resource suffix cost with one byte per entry, or no table."""
    if searches > 255 or solved >= 255:
        return None
    impossible = solved + 1
    table = [None] * (len(rows)+1)
    table[-1] = bytearray(searches+1)
    for i in reversed(range(len(rows))):
        following = table[i+1]
        current = bytearray([impossible]) * (searches+1)
        for option in rows[i]:
            take, cost = option.slots[:2]
            for left in range(take, searches+1):
                current[left] = min(current[left], cost + following[left-take])
        table[i] = current
    return table


@dataclass
class SearchScreen:
    """Optional per-decision work counters for fixed and prefix search commitments."""
    minimum_visits: int = 0
    filter_visits: int = 0
    saved_ordinals: int = 0
    conditional_visits: int = 0
    page_tests: int = 0

    def apply(self, rows, fixed, limit):
        """If all search slots are committed, every row must take its minimum."""
        remaining = limit - fixed
        if remaining < 0:
            return (), {}
        minima = [0] * len(rows)
        if remaining:
            for i, row in enumerate(rows):
                self.minimum_visits += len(row)
                minima[i] = min(a.slots[0] for a in row)
                remaining -= minima[i]
                if remaining < 0:
                    return (), {}
            if remaining:
                # A prefix may still consume the slack. Keep every ordinal.
                return rows, None
        # Fixed reservations include continuing owners. Options describe
        # incremental searches only, never another charge for the same owner.
        filtered = list(rows)
        ordinals = {}
        for i, row in enumerate(rows):
            self.filter_visits += len(row)
            keep = tuple(k for k, option in enumerate(row) if option.slots[0] == minima[i])
            if not keep:
                return (), {}
            if len(keep) < len(row):
                filtered[i] = tuple(row[k] for k in keep)
                ordinals[i] = keep
                self.saved_ordinals += len(keep)
        return filtered, ordinals

    def mandatory_pages(self, row, floor, following):
        """Extra pages common to all minimum-search choices, per physical pool."""
        self.conditional_visits += len(row)
        choices = [a for a in row if a.slots[0] == floor.slots[0]]
        if len(choices) == len(row):
            return following
        bank = frozenset.intersection(*(a.bank for a in choices)) - floor.bank
        scene = frozenset.intersection(*(a.scene for a in choices)) - floor.scene
        return following[0] | bank, following[1] | scene


def ranked(rows, sizes, base=EMPTY, caps=ML, *, prune=True, greedy=False,
           byte_floor=True, joint_floor=True, exact_pair=False, search_screen=None):
    """Return rank and candidate probes. Greedy mode is a failure control."""
    def fits(taken, i):
        if pair is not None:
            left = caps[0] - taken.slots[0]
            if left < 0 or pair[i][left] > caps[1] - taken.slots[1]:
                return False
        if joint is not None and taken.slots[0] + taken.slots[1] + joint[i] > joint_cap:
            return False
        need = add(taken, suffix[i])
        bank_floor, scene_floor = bank, scene
        if tight is not None and need.slots[0] == caps[0]:
            # No remaining request can exceed its individual search minimum.
            # Check this union independently: the normal first-mention byte
            # floor may already charge the very same physical page.
            for pool, extra, limit in ((need.bank, tight[i][0], caps[-2]),
                                       (need.scene, tight[i][1], caps[-1])):
                if extra:
                    search_screen.page_tests += 1
                    if sum(sizes[p] for p in pool | extra) > limit:
                        return False
            if byte_floor:
                bank_floor, scene_floor = tight_bank, tight_scene
        return (all(a <= b for a, b in zip(need.slots, caps))
                and bank_floor[i] + sum(sizes[p] for p in need.bank) <= caps[-2]
                and scene_floor[i] + sum(sizes[p] for p in need.scene) <= caps[-1])

    validate(rows, sizes, base, caps)
    if not all(rows):
        return None, 0
    ordinals = tight = None
    if prune and search_screen is not None and rows:
        rows, ordinals = search_screen.apply(rows, base.slots[0], caps[0])
        if not rows:
            return None, 0
        if ordinals is not None:
            # Fixed search use within each surviving row leaves the
            # independent solve minimum exact for this pair of resources.
            exact_pair = joint_floor = False
        elif sizes:
            tight = [(frozenset(), frozenset())] * (len(rows) + 1)
    suffix = [EMPTY] * (len(rows)+1)
    bank = scene = [0] * len(suffix)
    pair = minimum_solves(rows, *caps[:2]) if prune and exact_pair else None
    joint = [0] * len(suffix) if prune and joint_floor and pair is None else None
    if prune:
        for i in reversed(range(len(rows))):
            row = rows[i]
            floor = Need(tuple(map(min, zip(*(a.slots for a in row)))),
                         frozenset.intersection(*(a.bank for a in row)),
                         frozenset.intersection(*(a.scene for a in row)))
            suffix[i] = add(floor, suffix[i+1])
            if tight is not None:
                tight[i] = search_screen.mandatory_pages(row, floor, tight[i+1])
            if joint is not None:
                # A request can trade a search for a solve, so minimize the
                # sum on a single alternative before adding across requests.
                joint[i] = joint[i+1] + min(a.slots[0] + a.slots[1] for a in row)
        if joint is not None:
            joint_cap = caps[0] + caps[1]
            if joint[0] == suffix[0].slots[0] + suffix[0].slots[1]:
                # Each row's gap is nonnegative. Zero total means no suffix gains.
                joint = None
        if byte_floor:
            tight_bank = [0] * len(suffix) if tight is not None else None
            tight_scene = [0] * len(suffix) if tight is not None else None
            bank = extra_bytes(rows, sizes, base, suffix[0], "bank", tight=tight_bank)
            scene = extra_bytes(rows, sizes, base, suffix[0], "scene", tight=tight_scene)

    probes = 0

    def walk(i, taken):
        nonlocal probes
        if i == len(rows):
            return ()
        for rank, choice in enumerate(rows[i]):
            probes += 1
            prefix = add(taken, choice)
            if fits(prefix, i+1):
                tail = walk(i+1, prefix)
                if tail is not None:
                    original = ordinals[i][rank] if ordinals and i in ordinals else rank
                    return (original,) + tail
                if greedy:
                    break
        return None

    result = walk(0, base) if fits(base, 0) else None
    return result, probes


SEARCH = Need((1, 0, 0, 0, 0))
SOLVE = Need((0, 1, 0, 0, 0))
FULL = Need((0, 2, 1, 0, 1))
CLIP = Need((0, 0, 0, 1, 1))


def clip(i, scene=True):
    page = frozenset((i,))
    return Need(bank=page, scene=page if scene else frozenset())


def search_or_page(mib, *, first=None, fixed_search=True, pinned=True):
    """Six alternatives share a page. The last request needs a search or its own page."""
    options = (clip(0), EMPTY)
    rows = (options if first is None else first,) + (options,) * 5 + ((SEARCH, clip(1)),)
    base = SEARCH if fixed_search else EMPTY
    if pinned:
        base = add(base, clip(0, False))
    return rows, (16 * MIB, mib * MIB), base


def admission_controls():
    """Inputs shared with the paired report, including one case without pruning."""
    yield "AK19 occupied search refusal", search_or_page(17), (
        "Pair table vs search screen. A retained 16 MiB page and another 17 MiB exceed the bank. "
        "Screen all 14 options before refusing.")
    yield "AK19 occupied search acceptance", search_or_page(16), (
        "Pair table vs search screen. Both 16 MiB pages fit the bank but only one fits the scene. "
        "Check 14 options and keep the original clip rank.")
    yield "AK19 last search in prefix", search_or_page(
        17, first=(SEARCH, clip(0, False)), fixed_search=False), (
        "Pair table vs conditional page unions. The first choice takes the last search. "
        "Charge two passes over 14 options and an extra bank test.")
    yield "AK19 spare search", search_or_page(17, fixed_search=False), (
        "Pair table vs conditional page unions. A search remains free until the last choice. "
        "The screen adds two passes and saves no probes.")


class AnimationAdmission(unittest.TestCase):
    def test_reject_malformed_demand_before_pruning(self):
        page = frozenset((0,))
        with self.assertRaises(ValueError):
            add(Need((0,)*6), EMPTY)
        for item in (Need((0,)*4), Need((0,)*6), Need((-1,)*5), Need((False,)*5),
                     Need((1.5,)*5), Need(bank=frozenset((-1,))), Need(scene=page),
                     Need(bank=frozenset((1,))), Need(bank=frozenset((False,)))):
            for method in (oracle, ranked):
                with self.assertRaises(ValueError):
                    method(((EMPTY, item),), (7,))
                with self.assertRaises(ValueError):
                    method(((),), (7,), item)
        for caps, sizes in ((ML[:-1], ()), (ML+(8,), ()), (ML, (-1,)),
                            (ML, (True,)), ((-1,)+ML[1:], ())):
            for method in (oracle, ranked):
                with self.assertRaises(ValueError):
                    method((), sizes, caps=caps)

    def test_pair_table_skew_and_page_conflict(self):
        middle = ((clip(0), EMPTY),)*5
        for first, base, rank, old, new in (
                (middle[0], Need((1, 3, 0, 0, 0)), None, 254, 0),
                ((SEARCH, clip(0)), Need((0, 3, 0, 0, 0)), (1,)+(0,)*6, 134, 8)):
            rows = (first,) + middle + ((SEARCH, FULL),)
            self.assertEqual(oracle(rows, (8192,), base), rank)
            self.assertEqual(ranked(rows, (8192,), base), (rank, old))
            self.assertEqual(ranked(rows, (8192,), base, exact_pair=True), (rank, new))
            table = minimum_solves(rows, *ML[:2])
            self.assertEqual(sum(map(len, table)), 16)
            self.assertEqual(tuple(table[-2]), (2, 0))
            # Count all feasible transitions, including those later saturated.
            self.assertEqual(sum(max(0, 2-a.slots[0]) for row in rows for a in row),
                             27 if rank is None else 26)

        # Each allowed page choice consumes the occupied search slot.
        # The additive projection alone sees a free but unfunded clip.
        rows, sizes, fixed = search_or_page(17)
        for exact_pair in (False, True):
            self.assertEqual(ranked(rows, sizes, fixed, exact_pair=exact_pair), (None, 254))
        self.assertIsNone(oracle(rows, sizes, fixed))

    def test_pair_table_saturation_and_fallback(self):
        huge = Need((2, 1 << 32, 0, 0, 0))
        rows = ((huge, SOLVE), (FULL,))
        self.assertEqual(tuple(minimum_solves(rows, 2, 1)[0]), (2, 2, 2))
        for s, v in ((0, 0), (0, 2), (1, 3), (255, 254), (256, 4), (1, 255)):
            caps = (s, v)+ML[2:]
            self.assertEqual(minimum_solves(rows, s, v) is None, s > 255 or v >= 255)
            for base in (EMPTY, SEARCH, SOLVE):
                self.assertEqual(ranked(rows, (), base, caps, exact_pair=True)[0],
                                 oracle(rows, (), base, caps))

    def test_search_screen_coupled_pages_and_work(self):
        expected = (
            (None, 254, 0, SearchScreen(0, 14, 1)),
            ((1,)*7, 254, 13, SearchScreen(0, 14, 1)),
            ((1,) + (0,)*6, 134, 8, SearchScreen(14, 0, 0, 14, 1)),
            ((0,)*7, 7, 7, SearchScreen(14, 0, 0, 14)),
        )
        controls = list(admission_controls())
        self.assertEqual(len(controls), len(expected))
        for (label, args, _), (rank, old, new, cost) in zip(controls, expected):
            with self.subTest(case=label):
                work = SearchScreen()
                self.assertEqual(oracle(*args), rank)
                self.assertEqual(ranked(*args, exact_pair=True), (rank, old))
                self.assertEqual(ranked(*args, exact_pair=True, search_screen=work), (rank, new))
                self.assertEqual(work, cost)
        # No retained page. A preferred clip in any earlier row still
        # consumes the room needed by the last actor.
        args = search_or_page(17, pinned=False)
        self.assertEqual(ranked(*args, exact_pair=True, search_screen=SearchScreen()), ((1,)*7, 13))

    def test_minimum_search_commitments_preserve_ordinals(self):
        args = search_or_page(16, first=(SEARCH,), fixed_search=False)
        work = SearchScreen()
        rank = (0,) + (1,)*6
        self.assertEqual(oracle(*args), rank)
        self.assertEqual(ranked(*args, exact_pair=True), (rank, 127))
        self.assertEqual(ranked(*args, exact_pair=True, search_screen=work), (rank, 12))
        self.assertEqual(work, SearchScreen(13, 13, 1))
        # A fixed co-user needs no incremental slot. Preserve duplicate
        # alternatives, a noncontiguous survivor and the optional decline.
        rows = ((SEARCH, FULL, SEARCH, FULL, EMPTY), (SEARCH, clip(0), clip(0)))
        for cap, fixed in ((0, EMPTY), (1, SEARCH), (256, Need((256, 0, 0, 0, 0)))):
            args = rows, (1,), add(fixed, FULL), (cap,) + ML[1:]
            self.assertEqual(oracle(*args), (4, 1))
            self.assertEqual(ranked(*args, exact_pair=True, search_screen=SearchScreen())[0], (4, 1))
        # Full validation includes a malformed late option that the screen
        # would never visit after rejecting the first request.
        work = SearchScreen()
        with self.assertRaisesRegex(ValueError, "physical page"):
            ranked(((SEARCH,), (EMPTY, add(SEARCH, clip(2)))), (1,), SEARCH, search_screen=work)
        self.assertEqual(work, SearchScreen())

    def test_conditional_lower_bound_does_not_duplicate_a_page_charge(self):
        # Both alternatives cost five bytes. With no search left the
        # first page is compulsory and is also in the ordinary byte floor.
        rows = ((SEARCH, EMPTY), (add(SOLVE, clip(0)), add(SEARCH, clip(1))))
        for held in (EMPTY, clip(0, False), clip(0)):
            args = rows, (5, 5), held, ML[:5] + (5, 5)
            self.assertEqual(oracle(*args), (0, 0))
            self.assertEqual(ranked(*args, exact_pair=True, search_screen=SearchScreen())[0], (0, 0))
        # Disjoint pages have no conditional intersection. The first-mention
        # bound still forces at least 17 MiB after the last search is used.
        rows, sizes, base = search_or_page(17, first=(SEARCH, EMPTY), fixed_search=False)
        args = rows[:-1] + ((SEARCH, clip(1), clip(2)),), sizes + (17*MIB,), base
        old = ranked(*args, exact_pair=True)
        self.assertEqual(old[1], 166)
        self.assertEqual(old[0], oracle(*args))
        self.assertEqual(ranked(*args, exact_pair=True, byte_floor=False, search_screen=SearchScreen()), old)
        self.assertEqual(ranked(*args, exact_pair=True, search_screen=SearchScreen()), (old[0], 8))
        # Filtering the first row before assigning first mentions would
        # double bill page zero already taken by the search in that prefix.
        rows = ((add(SEARCH, clip(0)), EMPTY), (SEARCH, clip(0), clip(1)))
        args = rows, (5, 5), EMPTY, ML[:5] + (5, 5)
        self.assertEqual(oracle(*args), (0, 1))
        self.assertEqual(ranked(*args, exact_pair=True, search_screen=SearchScreen())[0], (0, 1))

    def test_search_screen_mixed_caps_and_shared_pages(self):
        rng = Random(194516)
        for trial in range(360):
            sizes = tuple(rng.choice((0, 1, 3, 11)) for _ in range(4))
            def demand():
                bank = frozenset(i for i in range(4) if not rng.randrange(3))
                scene = frozenset(i for i in bank if rng.randrange(2))
                return Need((rng.randrange(3), rng.randrange(3), 0, 0, 0), bank, scene)
            rows = tuple(tuple(demand() for _ in range(rng.randint(1, 3))) for _ in range(rng.randrange(6)))
            caps = (rng.randrange(5), rng.randrange(7), 1, 1, 2, rng.randrange(20), rng.randrange(20))
            args = rows, sizes, demand(), caps
            expected = oracle(*args)
            for exact, byte in product((False, True), repeat=2):
                answer, _ = ranked(*args, exact_pair=exact, byte_floor=byte, search_screen=SearchScreen())
                self.assertEqual(answer, expected, (trial, args))

    def test_owner_ticks_and_event_wakes(self):
        # Each bit is one owner's eligible tick. Retain every wake cause,
        # including support loss on a periodic turn, but run one query.
        for width, phase, stagger, owners in product((1, 2, 4), range(4), (0, 1), (1, 2, 7)):
            mask = (1 << width) - 1
            for forced in product((0, 1, mask), (0, mask), (0, mask), (0, mask)):
                calls = []
                for owner in range(owners):
                    offset = (phase + stagger*owner) % 4
                    turn, style, support, selection = forced
                    periodic = 1 << offset
                    due = (periodic | turn | style | support | selection) & mask
                    while due:
                        bit = due & -due
                        causes = tuple(bool(bit & flags) for flags in (periodic, *forced))
                        calls.append((owner, bit.bit_length()-1, causes))
                        due ^= bit
                expected = []
                for a, t in product(range(owners), range(width)):
                    scheduled = (t-phase-stagger*a) % 4 == 0
                    causes = (scheduled,) + tuple(bool(flags >> t & 1) for flags in forced)
                    if any(causes):
                        expected.append((a, t, causes))
                self.assertEqual(calls, expected)
                if support == mask:
                    self.assertEqual(len(calls)*18_000, {1: 18_000, 2: 36_000, 4: 72_000}[width]*owners)

    def test_local_first_fit_and_independent_minima_can_both_fail(self):
        # A player alternative consumes the only search slot. A later
        # protected actor can only search or use a solve that no longer fits.
        rows = ((SEARCH, clip(0)), (SEARCH, SOLVE))
        base = Need((0, 4, 0, 0, 0))
        for prune in (False, True):
            self.assertIsNone(ranked(rows, (8192,), base, prune=prune, greedy=True,
                                     joint_floor=False)[0])
        self.assertEqual(ranked(rows, (8192,), base)[0], (1, 0))
        # Preserve the best player rank if a compatible completion exists.
        self.assertEqual(ranked(rows, (8192,))[0], (0, 1))

    def test_shared_bank_nested_limit_and_retiring_reader(self):
        sizes = (24*MIB, 8*MIB, 16384)
        old = add(clip(0, False), clip(1, False))
        self.assertEqual(ranked(((clip(0),),)*2, sizes, old)[0], (0, 0))
        self.assertIsNone(ranked(((clip(0),), (clip(1),)), sizes, old)[0])
        # A new generation with independent backing has to overlap.
        self.assertIsNone(ranked(((clip(2),),), sizes, old)[0])
        self.assertEqual(ranked(((clip(2),),), sizes, clip(0, False))[0], (0,))
        self.assertIsNone(ranked(((),), sizes)[0])

    def test_ml_scene_lifetimes(self):
        rider = add(SEARCH, SOLVE)
        rows = ((FULL,), (CLIP,), (CLIP, EMPTY))
        self.assertEqual(ranked(rows, (), rider)[0], (0, 0, 1))
        # Even with a free scene type, a retained marker ring blocks reuse.
        retiring = Need((0, 0, 0, 0, 1))
        self.assertEqual(ranked(((FULL,), (CLIP, EMPTY)), (), add(rider, retiring))[0],
                         (0, 1))

    def test_suffix_work_and_worst_case(self):
        # Six preferred options share a page. Both final choices need a
        # different page. Only one page fits in the residual bank.
        base = clip(2, False)
        sizes = (16384, 16384, 32*MIB-16384)
        rows = ((clip(0), EMPTY),)*6 + ((clip(1), add(clip(1), SOLVE)),)
        rank = (1,)*6 + (0,)
        self.assertEqual(oracle(rows, sizes, base), rank)
        self.assertEqual(ranked(rows, sizes, base, prune=False), (rank, 253))
        self.assertEqual(ranked(rows, sizes, base, byte_floor=False), (rank, 13))
        self.assertEqual(ranked(rows, sizes, base), (rank, 13))
        # No common final page, but either option requires 16 KiB.
        hard = rows[:-1] + ((clip(1), clip(3)),)
        sizes += (16384,)
        for fixed, expected, old, new in ((base, rank, 253, 13),
                                          (add(base, clip(0)), None, 254, 0)):
            self.assertEqual(oracle(hard, sizes, fixed), expected)
            self.assertEqual(ranked(hard, sizes, fixed, byte_floor=False), (expected, old))
            self.assertEqual(ranked(hard, sizes, fixed), (expected, new))
        # All prefixes fit, but the last actor must search or solve.
        blocked = rows[:-1] + ((SEARCH, SOLVE),)
        full = Need((1, 4, 0, 0, 0))
        self.assertIsNone(oracle(blocked, sizes, full))
        self.assertEqual(ranked(blocked, sizes, full, joint_floor=False), (None, 254))
        self.assertEqual(ranked(blocked, sizes, full), (None, 0))
        # One solve left meets the combined minimum, but neither option fits.
        skew = rows[:-1] + ((SEARCH, FULL),)
        one_solve = Need((1, 3, 0, 0, 0))
        self.assertIsNone(oracle(skew, sizes, one_solve))
        self.assertEqual(ranked(skew, sizes, one_solve, joint_floor=False), (None, 254))
        self.assertEqual(ranked(skew, sizes, one_solve), (None, 254))

    def test_joint_floor_preserves_rank_and_backtracking(self):
        # Keep the last search slot for a required actor. Five intervening
        # optional decisions would otherwise be revisited for every prefix.
        rows = ((SEARCH, clip(0)),) + ((clip(0), EMPTY),)*5 + ((SEARCH, SOLVE),)
        base = Need((0, 4, 0, 0, 0))
        rank = (1,) + (0,)*6
        self.assertEqual(oracle(rows, (8192,), base), rank)
        self.assertEqual(ranked(rows, (8192,), base, joint_floor=False), (rank, 134))
        self.assertEqual(ranked(rows, (8192,), base), (rank, 8))
        # With one solve free the preferred prefix passes the joint test,
        # but still needs backtracking to make room for a search or Full.
        skew = rows[:-1] + ((SEARCH, FULL),)
        base = Need((0, 3, 0, 0, 0))
        self.assertEqual(oracle(skew, (8192,), base), rank)
        self.assertIsNone(ranked(skew, (8192,), base, greedy=True)[0])
        self.assertEqual(ranked(skew, (8192,), base, joint_floor=False), (rank, 134))
        self.assertEqual(ranked(skew, (8192,), base), (rank, 134))

    def test_joint_floor_dense_boundary(self):
        # Every actor can use either resource. Five just fit on ML.
        for count, rank, old, new in ((5, (0, 1, 1, 1, 1), 9, 9), (6, None, 40, 0)):
            rows = ((SEARCH, SOLVE),)*count
            self.assertEqual(oracle(rows, ()), rank)
            self.assertEqual(ranked(rows, (), joint_floor=False), (rank, old))
            self.assertEqual(ranked(rows, ()), (rank, new))

    def test_joint_floor_exhaustive(self):
        menu = ((SEARCH, SOLVE), (SEARCH, FULL), (add(SEARCH, SOLVE), FULL),
                (SOLVE, EMPTY))
        totals = [0, 0, 0]
        for rows in product(menu, repeat=3):
            for search, solved in product(range(3), range(5)):
                caps = (search, solved) + ML[2:]
                reference, old = ranked(rows, (), caps=caps, joint_floor=False)
                answer, probes = ranked(rows, (), caps=caps)
                self.assertEqual(answer, oracle(rows, (), caps=caps), (rows, caps))
                self.assertEqual(answer, reference)
                self.assertLessEqual(probes, old)
                exact, count = ranked(rows, (), caps=caps, exact_pair=True)
                self.assertEqual(exact, answer)
                self.assertLessEqual(count, probes)
                self.assertEqual(ranked(rows, (), caps=caps, exact_pair=True,
                                        search_screen=SearchScreen())[0], answer)
                totals[0] += old
                totals[1] += probes
                totals[2] += count
        self.assertEqual(totals, [3_876, 2_502, 2_146])

    def test_page_sharing_across_choices_rows_and_pools(self):
        sizes = (9, 3, 5)
        rows = ((clip(0), clip(1)), (clip(1), clip(2)))
        # Cheapest completion repeats page 1. It may already be retained
        # by a non-scene reader. The scene still pays its full local charge.
        for base in (EMPTY, clip(1, False), clip(1)):
            for bank, scene in product((2, 3, 8, 9, 12, 17), repeat=2):
                caps = ML[:5] + (bank, scene)
                result = ranked(rows, sizes, base, caps)[0]
                self.assertEqual(result, oracle(rows, sizes, base, caps))
        # A later mandatory page cannot also contribute to the extra floor.
        required = rows[:1] + ((clip(1),),)
        self.assertEqual(ranked(required, sizes, caps=ML[:5]+(3, 3)), ((1, 0), 3))
        # Both IDs occur in the bank before the first scene request.
        held = add(clip(1, False), clip(2, False))
        self.assertEqual(ranked(rows[1:], sizes, held, ML[:5]+(8, 2)), (None, 0))
        self.assertEqual(ranked(rows[1:], sizes, held, ML[:5]+(8, 3)), ((0,), 1))

    def test_disjoint_rows_sum_actual_bytes(self):
        # Identical IDs within one row contribute to every option using them.
        sizes = (9, 2, 4, 3)
        rows = ((clip(0), clip(1), add(clip(1), SOLVE)), (clip(2), clip(3)))
        for limit in range(14):
            caps = ML[:5] + (limit, limit)
            rank, probes = ranked(rows, sizes, caps=caps)
            self.assertEqual(rank, oracle(rows, sizes, caps=caps))
            self.assertEqual(probes == 0, limit < 5)

    def test_exhaustive_rank_parity(self):
        menu = ((SEARCH,), (FULL,), (CLIP, EMPTY), (clip(0), SEARCH),
                (clip(1), clip(0)), (add(clip(1), SOLVE), EMPTY),
                (add(SEARCH, SOLVE), clip(0, False)), (SOLVE, FULL))
        sizes = (16*MIB, 12*MIB, 8*MIB)
        totals = [0, 0, 0]
        for rows in product(menu, repeat=4):
            base = clip(2, False)
            reference, old = ranked(rows, sizes, base, byte_floor=False, joint_floor=False)
            self.assertEqual(ranked(rows, sizes, base, joint_floor=False), (reference, old))
            self.assertEqual(ranked(rows, sizes, base, byte_floor=False), (reference, old))
            answer, probes = ranked(rows, sizes, base)
            self.assertEqual(answer, oracle(rows, sizes, base), rows)
            self.assertEqual(answer, reference, rows)
            self.assertLessEqual(probes, old)
            exact, count = ranked(rows, sizes, base, exact_pair=True)
            self.assertEqual(exact, answer)
            self.assertLessEqual(count, probes)
            saturated = add(base, SEARCH)
            self.assertEqual(ranked(rows, sizes, base, exact_pair=True, search_screen=SearchScreen())[0],
                             answer)
            self.assertEqual(ranked(rows, sizes, saturated, exact_pair=True, search_screen=SearchScreen())[0],
                             oracle(rows, sizes, saturated))
            self.assertLessEqual(old, sum(prod(map(len, rows[:i])) for i in range(1, 5)))
            totals[0] += old
            totals[1] += probes
            totals[2] += count
        self.assertEqual(totals, [18_687, 18_687, 18_687])  # No gain on this mix.


def comparison_rows():
    for name, args, scope in admission_controls():
        reference, old = ranked(*args, exact_pair=True)
        candidate, new = ranked(*args, exact_pair=True, search_screen=SearchScreen())
        if reference != candidate or candidate != oracle(*args):
            raise AssertionError(f"{name} changed the complete admission rank")
        yield "D2 " + name, "candidate probes", old, new, scope


if __name__ == "__main__":
    unittest.main()
