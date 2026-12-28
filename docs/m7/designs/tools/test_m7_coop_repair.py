"""D40 Wire v3 fixed Cauchy pair. Offline GF(256) differential and host probe.

Only authenticated, normalized 22-byte symbols from one bound window enter
this arithmetic. The two parity rows cannot replace reliable side records.
Run with --bench for paired scalar vs byte-table host timings.
"""
from itertools import combinations, permutations
from pathlib import Path
from statistics import median
import sys
from time import perf_counter_ns
import unittest

if __package__:
    from . import test_m7_coop as wire
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_coop as wire


WIDTH = wire.SYMBOL.size
A, B = wire.inv(2), wire.inv(3)
# Wire row order: previous, current, then checks 0 and 1. For one
# erasure p = x/2 XOR y/3 => x = 2*p XOR (2/3)*y. With neither
# original, the inverse has diagonal 10 and off-diagonal 12.
TWO_THIRDS, THREE_HALVES = wire.mul(2, B), wire.mul(3, A)
FACTORS = (A, B, 2, 3, TWO_THIRDS, THREE_HALVES, 10, 12)
TABLES = {k: bytes(wire.mul(k, n) for n in range(256)) for k in FACTORS}


def scalar(a, x, b, y):
    return bytes(wire.mul(a, u) ^ wire.mul(b, v) for u, v in zip(x, y))


def table(a, x, b, y):
    left = int.from_bytes(x.translate(TABLES[a]), "little")
    right = int.from_bytes(y.translate(TABLES[b]), "little")
    return (left ^ right).to_bytes(WIDTH, "little")


def solve(rows, combine=table):
    """Checked reduction of a *single* fixed window. None means missing.

    No partial publication. On bad evidence freeze the window. Duplicate
    row identities, reordering and new windows are handled by the caller.
    """
    if (type(rows) is not tuple or len(rows) != 4
            or any(r is not None and (type(r) is not bytes or len(r) != WIDTH) for r in rows)):
        raise ValueError("malformed repair window")
    x, y, p, q = rows
    if x is None and y is None:
        if p is None or q is None:
            return None
        x, y = combine(10, p, 12, q), combine(12, p, 10, q)
    elif x is None or y is None:
        if p is None and q is None:
            return None
        known = y if x is None else x
        parity = p if p is not None else q
        if (x is None) == (p is not None):
            missing = combine(2, parity, TWO_THIRDS, known)
        else:
            missing = combine(3, parity, THREE_HALVES, known)
        if x is None:
            x = missing
        else:
            y = missing
    if ((p is not None and combine(A, x, B, y) != p)
            or (q is not None and combine(B, x, A, y) != q)):
        raise ValueError("contradictory evidence")
    return x, y


def sample(i):
    """Distinct columns across the complete byte domain. Arithmetic only."""
    x = bytes((i + 11*j) & 255 for j in range(WIDTH))
    y = bytes((157*i + 31*j + 19) & 255 for j in range(WIDTH))
    return x, y, scalar(A, x, B, y), scalar(B, x, A, y)


def subset(rows, mask):
    return tuple(r if mask >> i & 1 else None for i, r in enumerate(rows))


class Window:
    """One pinned pair in a single admitted direction. No command publication."""
    def __init__(self, group, combine=table):
        if type(group) is not int or not 0 <= group < 2**32:
            raise ValueError("group")
        self.group, self.combine = group, combine
        self.rows = (None if group else bytes(WIDTH), None, None, None)
        self.frozen = False

    def add(self, group, slot, body):
        if self.frozen:
            raise ValueError("frozen")
        if (type(group) is not int or group != self.group or type(slot) is not int
                or not 0 <= slot < 4 or type(body) is not bytes or len(body) != WIDTH):
            raise ValueError("wrong repair row")
        old = self.rows[slot]
        if old is not None:
            if old != body:
                self.frozen = True
                raise ValueError("contradictory row")
            return None
        staged = self.rows[:slot] + (body,) + self.rows[slot+1:]
        x, y = self.rows[:2]
        if x is not None and y is not None:
            # Both sources are immutable and all earlier parity rows passed.
            # Only the new check needs evaluating, including after recovery.
            a, b = (A, B) if slot == 2 else (B, A)
            if self.combine(a, x, b, y) != body:
                self.frozen = True
                raise ValueError("contradictory check")
            self.rows = staged
            return None
        result = solve(staged, self.combine)
        self.rows = staged if result is None else result + staged[2:]
        return result


class FixedRecovery(unittest.TestCase):
    def test_adjacent_windows_share_one_immutable_source(self):
        # One directed epoch. Retire the solved checks, then restore the
        # neighbor from the very same pinned source before taking late rows.
        a, b = sample(5)[:2]
        c = sample(6)[1]
        for first, second, x, y, shared, other in (
                (8, 7, b, c, 1, a),  # current recovered as next window's predecessor
                (7, 8, a, b, 0, c)):
            solved = Window(first)
            solved.add(first, 2, scalar(A, x, B, y))
            solved.add(first, 3, scalar(B, x, A, y))
            pinned = solved.rows[1-shared]
            self.assertEqual(pinned, b)
            del solved
            for check, u, v in ((2, A, B), (3, B, A)):
                left, right = (other, b) if shared else (b, other)
                correct = scalar(u, left, v, right)
                alternate = bytes([b[0] ^ 1]) + b[1:]
                wrong = scalar(u, other, v, alternate) if shared else scalar(u, alternate, v, other)
                for bad in (False, True):
                    neighbor = Window(second)
                    neighbor.add(second, shared, pinned)
                    self.assertIs(neighbor.rows[shared], pinned)
                    self.assertEqual(neighbor.add(second, 1-shared, other), (left, right))
                    if bad:
                        saved = neighbor.rows
                        self.assertRaisesRegex(ValueError, "contradictory", neighbor.add,
                                               second, check, wrong)
                        self.assertEqual(neighbor.rows, saved)
                        self.assertRaisesRegex(ValueError, "frozen", neighbor.add,
                                               second, check, correct)
                    else:
                        self.assertIsNone(neighbor.add(second, check, correct))

    def test_arrival_cut_retains_reconstructed_rows_and_late_contradictions(self):
        rows = sample(41)
        for order in permutations(range(4)):
            window = Window(1)
            for i, slot in enumerate(order):
                self.assertEqual(window.add(1, slot, rows[slot]), rows[:2] if i == 1 else None)
                self.assertIsNone(window.add(1, slot, rows[slot]))
            self.assertEqual(window.rows, rows)
            # Late originals cannot replace values recovered from parity.
            for slot in range(4):
                partial = Window(1)
                for index in order[:2]:
                    partial.add(1, index, rows[index])
                saved = partial.rows
                bad = bytes([rows[slot][0] ^ 1]) + rows[slot][1:]
                self.assertRaisesRegex(ValueError, "contradictory", partial.add, 1, slot, bad)
                self.assertEqual(saved, partial.rows)
                self.assertRaisesRegex(ValueError, "frozen", partial.add, 1, slot, rows[slot])

    def test_first_window_zero_predecessor_and_fenced_rows(self):
        window = Window(0)
        y = sample(0)[1]
        zero = bytes(WIDTH)
        for g, i, data in ((1, 1, y), (False, 1, y), (0, True, y), (0, 4, y), (0, 1, y[:-1])):
            self.assertRaisesRegex(ValueError, "wrong", window.add, g, i, data)
        self.assertEqual(window.add(0, 3, scalar(B, zero, A, y)), (zero, y))
        self.assertRaisesRegex(ValueError, "contradictory", window.add, 0, 0, y)

    def test_every_factor_and_input_against_polynomial_reduction(self):
        self.assertEqual((len(TABLES), sum(map(len, TABLES.values()))), (8, 2048))
        for k, values in TABLES.items():
            for x, result in enumerate(values):
                product = 0
                for bit in range(8):
                    if (x >> bit) & 1:
                        product ^= k << bit
                while product >= 256:
                    product ^= 0x11D << (product.bit_length() - 9)
                self.assertEqual(result, product)

    def test_every_availability_mask_and_general_inverse(self):
        for i in range(256):
            rows = sample(i)
            for mask in range(16):
                selected = subset(rows, mask)
                expected = rows[:2] if bin(mask).count("1") >= 2 else None
                self.assertEqual(solve(selected), expected)
                self.assertEqual(solve(selected, scalar), expected)
            if i < 8:
                independent = ((1, 0, rows[0]), (0, 1, rows[1]), (A, B, rows[2]), (B, A, rows[3]))
                for pair in combinations(independent, 2):
                    self.assertEqual(wire.recover(pair), rows[:2])

    def test_ordered_and_late_evidence(self):
        rows = sample(23)
        for order in permutations(range(4)):
            mask = 0
            for count, index in enumerate(order, 1):
                mask |= 1 << index
                self.assertEqual(solve(subset(rows, mask)), None if count < 2 else rows[:2])
        for i, row in enumerate(rows):
            for pos in range(WIDTH):
                damage = bytearray(row)
                damage[pos] ^= 1
                altered = rows[:i] + (bytes(damage),) + rows[i+1:]
                for mask in (7, 11, 13, 14, 15):
                    if mask >> i & 1:
                        with self.assertRaisesRegex(ValueError, "contradictory"):
                            solve(subset(altered, mask))
        for bad in (rows[:3], rows + (None,), (rows[0][:-1], *rows[1:]),
                    (*rows[:3], bytearray(rows[3])), (False, *rows[1:])):
            with self.assertRaisesRegex(ValueError, "malformed"):
                solve(bad)

    def test_real_loss_masks_and_unrecovered_tail(self):
        # Count every original at the first sufficient repair, including
        # windows that reconstruct two originals at once. No look-ahead.
        columns = tuple(sample(i)[0] for i in range(256))
        previous = bytes(WIDTH)
        windows = []
        for i in range(2500):
            current = columns[i % len(columns)]
            windows.append((previous, current, scalar(A, previous, B, current),
                            scalar(B, previous, A, current)))
            previous = current
        for p in (2, 5):
            found = {}
            for seed in range(1, 13):
                known = bytes(WIDTH)
                for g, (lost, drop_p, drop_q) in enumerate(wire.lost_groups(seed-1, p)):
                    x, y, a, b = windows[g]
                    if lost:
                        found[seed, g] = None
                    current = None if lost else y
                    for repair, erased in enumerate((drop_p, drop_q)):
                        if erased:
                            continue
                        result = solve((known, current, None if drop_p else a, b if repair else None))
                        if result is not None:
                            self.assertEqual(result, (x, y))
                            if known is None:
                                found[seed, g-1] = (1, repair)
                            if current is None:
                                found[seed, g] = (0, repair)
                            known, current = result
                    known = current
            self.assertEqual(found, wire.repair_opportunities(p))
        # A tail without two columns cannot borrow an imaginary successor.
        self.assertIsNone(solve((previous, None, None, None)))


def benchmark():
    """Thirty-one alternating paired trials. Time validation and full parity rechecks."""
    rows = tuple(sample(i) for i in range(256))
    for name, masks in (("both direct, no checks", (3,)), ("one missing", (13, 14)),
                        ("both missing", (12,)), ("full receipt", (15,))):
        cases = tuple(subset(row, masks[i % len(masks)]) for i, row in enumerate(rows))
        times = {scalar: [], table: []}
        expected = tuple(r[:2] for r in rows)
        for trial in range(32):
            for fn in ((scalar, table) if trial % 2 else (table, scalar)):
                begin = perf_counter_ns()
                actual = tuple(solve(r, fn) for r in cases)
                elapsed = perf_counter_ns()-begin
                if actual != expected:
                    raise AssertionError(name)
                if trial:
                    times[fn].append(elapsed/len(cases)/1000)
        print(name, "median/p95 us per window",
              *(f"{median(seq):.3f}/{sorted(seq)[29]:.3f}" for seq in times.values()))


def stream_trial():
    """Replay all arrivals in the same order on both paths. Time CPU once."""
    from time import process_time_ns
    # Exclude generation of source and parity, and loss masks, on both arms.
    pairs = []
    x = bytes(WIDTH)
    for i in range(2500):
        # Four changing hardware button levels, legal signed axes and
        # no urgent or extension records. Test actual normalized rows.
        controls = []
        for j in range(4*i, 4*i + 4):
            controls.extend((j % 512, j % 255 - 127, 127 - (j * 3 % 255), 0))
        y = wire.SYMBOL.pack(0, 0, *controls)
        pairs.append((y, table(A, x, B, y), table(B, x, A, y)))
        x = y
    for percent in (2, 5):
        losses = [wire.lost_groups(i, percent) for i in range(12)]
        expected = wire.repair_opportunities(percent)
        for fn in (scalar, table):
            calls = 0

            def combine(*args):
                nonlocal calls
                calls += 1
                return fn(*args)

            start = process_time_ns()
            found = {}
            for seed, trace in enumerate(losses, 1):
                previous = bytes(WIDTH)
                for group, mask in enumerate(trace):
                    window = Window(group, combine)
                    if previous is not None:
                        window.add(group, 0, previous)
                    if mask[0]:
                        found[seed, group] = None
                    for slot, erased in enumerate(mask, 1):
                        if not erased:
                            result = window.add(group, slot, pairs[group][slot-1])
                            if result is not None:
                                prior = pairs[group-1][0] if group else bytes(WIDTH)
                                if result != (prior, pairs[group][0]):
                                    raise AssertionError("different reconstructed pair")
                                if previous is None:
                                    found[seed, group-1] = (1, slot-2)
                                if mask[0]:
                                    found[seed, group] = (0, slot-2)
                    previous = window.rows[1]
                    if previous is not None and previous != pairs[group][0]:
                        raise AssertionError("different source")
            elapsed = process_time_ns() - start
            if found != expected:
                raise AssertionError("different repair frontier")
            print(percent, fn.__name__, len(found), "losses", calls, "combinations",
                  round(elapsed/1e6, 3), "ms")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    elif sys.argv[1:] == ["--stream"]:
        stream_trial()
    else:
        unittest.main()
