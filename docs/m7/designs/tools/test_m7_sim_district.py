"""D24 single-field trial using only uninitialized DistrictMacroGrid96 shadow bytes."""
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .experiments.world import _district_slice
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments.world import _district_slice


ROWS, STRIDE, CAPACITY = 256, 96, 368
TAIL = ROWS * STRIDE - 1024
# Complete 2- and 4-row slices before the borrowed byte range.
STOP = TAIL // STRIDE // 4 * 4


class Index(NamedTuple):
    width: int
    frozen: tuple
    words: memoryview

    def retire(self):
        self.words.release()


def validate(width, frozen):
    if (type(width) is not int or width not in (2, 4)
            or type(frozen) is not tuple or len(frozen) > CAPACITY):
        raise ValueError("extent")
    for row in frozen:
        if (type(row) is not tuple or len(row) != 2
                or type(row[0]) is not int or not 0 <= row[0] < ROWS
                or type(row[1]) is not int or not -(1 << 31) <= row[1] < 1 << 31):
            raise ValueError("invalid district record")


def build(shadow, width, frozen):
    """Validate before borrowing any of the unpublished shadow."""
    validate(width, frozen)
    if type(shadow) is not bytearray or len(shadow) != ROWS * STRIDE:
        raise ValueError("extent")
    return _index(shadow, width, frozen)


def _index(shadow, width, frozen):
    """Native u16 scratch, never a wire view. Frozen records are already validated."""
    heads = STOP // width
    work = memoryview(shadow)[TAIL:].cast("H")
    shadow[TAIL:TAIL + 2 * heads] = bytes(2 * heads)
    for i in reversed(range(len(frozen))):
        district, _ = frozen[i]
        if district < STOP:
            group = district // width
            work[heads + i] = work[group]
            work[group] = i + 1
    return Index(width, frozen, work)


def indexed_slice(visible, first, width, frozen, index, shadow, trace=None):
    """One already admitted service. The caller pins the matching immutable cut."""
    if (type(first) is not int or not 0 <= first < ROWS or first % width):
        raise ValueError("slice cursor")
    if first >= STOP or index is None:
        return _district_slice(visible, first, width, frozen)
    work = index.words
    if index.frozen is not frozen or index.width != width or work.obj is not shadow:
        raise ValueError("stale shadow index")
    sums = list(visible[first:first + width])
    heads = STOP // width
    code = work[first // width]
    previous = 0
    while code:
        if not previous < code <= len(frozen):
            raise ValueError("invalid shadow link")
        district, delta = frozen[code - 1]
        if not first <= district < first + width:
            raise ValueError("wrong shadow slice")
        sums[district - first] += delta
        if trace is not None:
            trace.append(code - 1)
        previous, code = code, work[heads + code - 1]
    return tuple(min(255, max(0, value)) for value in sums)


def fixture():
    rng = Random(365)
    visible = bytes(rng.randrange(256) for _ in range(ROWS))
    frozen = tuple((i % ROWS, rng.randint(-300, 300)) for i in range(CAPACITY))
    return visible, frozen


def sweep(visible, width, frozen, indexed, *, restart=None, traces=None):
    """Write the single field of each row into an existing physical bank.

    Poison stands for unrelated fields. They must be initialized before
    publication as well, so use a known constant for their fixture output.
    """
    validate(width, frozen)
    if type(visible) is not bytes or len(visible) != ROWS or (
            restart is not None and (type(restart) is not int or not 0 <= restart < ROWS or restart % width)):
        raise ValueError("visible bank or restart cursor")
    shadow = bytearray(b"\xa5" * (ROWS * STRIDE))
    work = _index(shadow, width, frozen) if indexed and frozen else None
    for first in range(0, ROWS, width):
        if work is not None and (first == STOP or restart == first):
            work.retire()
            work = None
        if restart == first:
            # Restore only initialized rows. The stale bank bytes must not matter.
            start = first * STRIDE
            shadow[start:] = b"\xff" * (len(shadow) - start)
            work = _index(shadow, width, frozen) if indexed and frozen and first < STOP else None
        trace = [] if traces is not None else None
        if indexed:
            values = indexed_slice(visible, first, width, frozen, work, shadow, trace)
        else:
            values = _district_slice(visible, first, width, frozen)
        for offset, value in enumerate(values):
            at = (first + offset) * STRIDE
            shadow[at:at + STRIDE] = bytes([value]) + bytes(STRIDE - 1)
        if traces is not None:
            traces.append(trace)
    return shadow


class DistrictIndexTests(unittest.TestCase):
    def test_refuse_invalid_cuts_before_borrowing_the_first_byte(self):
        visible, _ = fixture()
        bank = bytearray(b"\x5a" * (ROWS * STRIDE))
        for row in ((-1, 3), (256, 1), (True, 7), (1, 2**31), (1, -2**31-1),
                    (1, True), (1, 0.0), [0, 4]):
            frozen = (row, (1, 8))
            with self.assertRaises(ValueError):
                build(bank, 2, frozen)
            for indexed in (False, True):
                with self.assertRaises(ValueError):
                    sweep(visible, 2, frozen, indexed)
        self.assertEqual(bank, b"\x5a" * len(bank))
        for width, restart in ((2.0, None), (1, None), (2, 1), (4, 2), (2, ROWS), (4, False)):
            with self.assertRaises(ValueError):
                sweep(visible, width, (), True, restart=restart)

    def test_index_is_local_to_cut_bank_and_width_and_never_follows_cycles(self):
        visible, frozen = fixture()
        bank = bytearray(ROWS * STRIDE)
        index = build(bank, 2, frozen)
        for width, cut, target in ((4, frozen, bank), (2, tuple(list(frozen)), bank),
                                   (2, frozen, bank.copy())):
            with self.assertRaisesRegex(ValueError, "stale"):
                indexed_slice(visible, 0, width, cut, index, target)
        for code in (1, 3, CAPACITY + 1):
            index.words[STOP // 2] = code
            with self.assertRaisesRegex(ValueError, "shadow"):
                indexed_slice(visible, 0, 2, frozen, index, bank)
        index.retire()
        with self.assertRaises(ValueError):
            indexed_slice(visible, 0, 2, frozen, index, bank)
        self.assertEqual(indexed_slice(visible, 0, 2, frozen, None, bank),
                         _district_slice(visible, 0, 2, frozen))

    def test_both_bank_roles_include_every_dirty_stripe(self):
        for width in (2, 4):
            length = 2 * (STOP // width + CAPACITY)
            stripes = set()
            for base in range(0, 512, 64):
                first = base + TAIL
                last = first + length - 1
                stripes.add(last // 512 - first // 512 + 1)
            self.assertEqual(stripes, {2, 3})

    def test_exact_full_cost_and_order(self):
        visible, frozen = fixture()
        self.assertEqual((STOP, TAIL), (244, 23552))
        for width, before, after in ((2, 47104, 2932), (4, 23552, 1828)):
            reference = sweep(visible, width, frozen, False)
            traces = []
            actual = sweep(visible, width, frozen, True, traces=traces)
            self.assertEqual(actual, reference)
            for group, trace in enumerate(traces[:STOP // width]):
                self.assertEqual(trace, [i for i, (d, _) in enumerate(frozen)
                                         if d // width == group])
            self.assertEqual(before, len(traces) * len(frozen))
            visits = sum(map(len, traces))
            self.assertEqual(visits, 356)
            self.assertEqual(after, len(frozen) * (1 + (ROWS - STOP) // width) + visits)
            self.assertLessEqual(2 * (CAPACITY + STOP // width), 1024)

    def test_restart_at_every_cursor_and_discard_the_unused_tail(self):
        visible, frozen = fixture()
        for width in (2, 4):
            expected = sweep(visible, width, frozen, False)
            for restart in range(0, ROWS, width):
                self.assertEqual(sweep(visible, width, frozen, True, restart=restart), expected)
            self.assertEqual(sweep(visible, width, frozen, True)[::STRIDE], expected[::STRIDE])

    def test_empty_sparse_concentrated_and_adverse_tail(self):
        visible, _ = fixture()
        for width in (2, 4):
            for d in (0, 1, STOP - 1, STOP, 255):
                for n in (0, 1, 3, CAPACITY):
                    values = ((1 << 31) - 1, -(1 << 31), 2)
                    frozen = tuple((d, values[i % 3]) for i in range(n))
                    expected = sweep(visible, width, frozen, False)
                    traces = []
                    self.assertEqual(sweep(visible, width, frozen, True, traces=traces), expected)
                    self.assertEqual(sum(map(len, traces)), n if d < STOP else 0)
                    if n == 3:
                        self.assertEqual(expected[d * STRIDE], min(255, visible[d] + 1))
        with self.assertRaises(ValueError):
            build(bytearray(ROWS * STRIDE), 2, ((0, 1),) * (CAPACITY + 1))


def benchmark():
    """Force both arms even for sparse cuts. No timing pass threshold."""
    from statistics import median
    from time import process_time_ns

    visible, mixed = fixture()
    cases = (("mixed", mixed), ("empty", ()), ("one", mixed[:1]),
             ("first", ((0, 7),) * CAPACITY), ("last", ((255, 9),) * CAPACITY))
    print("width case scan_us trial_us reduction_pct")
    for width in (2, 4):
        for name, frozen in cases:
            def run(indexed):
                return sweep(visible, width, frozen, indexed)

            if run(True) != run(False):
                raise ValueError("unequal district images")
            samples = ([], [])
            for pair in range(11):
                for arm in (pair % 2, 1 - pair % 2):
                    start = process_time_ns()
                    for _ in range(30):
                        run(arm)
                    samples[arm].append((process_time_ns() - start) / 30_000)
            scan, trial = map(median, samples)
            print(width, name, round(scan, 2), round(trial, 2), round(100 * (1 - trial / scan), 2))


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
