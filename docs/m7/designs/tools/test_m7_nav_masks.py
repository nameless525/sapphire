"""D18 nearest-outline candidates in one pinned tile, layer and revision."""
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .test_m7_biome import cell_representatives, scan_cells
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_biome import cell_representatives, scan_cells


def encode(rows):
    """Trial only. Return None for ordinary enumeration if order would change."""
    masks = []
    for row in rows:
        prior = -1
        word = 0
        for rank in row:
            if type(rank) is not int or not prior < rank < 64:
                return None
            word |= 1 << rank
            prior = rank
        masks.append(word)
    return tuple(masks) if len(masks) == 64 else None


def population(word):
    return bin(word).count("1")  # Python 3.9 model of popcount


def packed(page, order, budget):
    """Yield exact candidate and completed-occurrence prefixes at each cut."""
    if (type(budget) is not int or budget <= 0 or type(page) is not tuple
            or len(page) != 64 or any(type(w) is not int or not 0 <= w < 1 << 64 for w in page)):
        raise ValueError("invalid budget or unproved page")
    seen = debit = splits = reads = 0
    calls = []
    for cell in order:
        if type(cell) is not int or not 0 <= cell < 64:
            raise ValueError("invalid cell")
        remaining = page[cell]
        reads += 1
        while remaining:
            room = budget - debit % budget
            take = population(remaining)
            if take <= room:
                prefix, remaining = remaining, 0
            else:
                # Remove exactly the original prefix, including duplicates.
                # Apply the seen filter only after fixing this cut.
                tail = remaining
                for _ in range(room):
                    tail &= tail - 1
                splits += room
                take, prefix, remaining = room, remaining ^ tail, tail
            fresh = prefix & ~seen
            while fresh:
                calls.append((fresh & -fresh).bit_length() - 1)
                fresh &= fresh - 1
            seen |= prefix
            debit += take
            if debit % budget == 0:
                yield debit, tuple(calls), (reads, splits)
    yield debit, tuple(calls), (reads, splits)


def reference(rows, order, budget):
    """Direct first occurrences. Charge every original list entry."""
    debit = 0
    seen = {}
    for cell in order:
        for rank in rows[cell]:
            debit += 1
            seen[rank] = None
            if debit % budget == 0:
                yield debit, tuple(seen)
    yield debit, tuple(seen)


def windows(width):
    return tuple(tuple(p for p in range(64) if (p-c) % 64 < width) for c in range(64))


class NavMasks(unittest.TestCase):
    def check(self, rows, order, budget):
        events = list(packed(encode(rows), order, budget))
        self.assertEqual([e[:2] for e in events], list(reference(rows, order, budget)))
        return events[-1]

    def test_dense_and_sparse_distinct_lists_and_repeated_controls(self):
        for width in (1, 16, 64):
            rows = windows(width)
            masks = {p: sum(1 << c for c, row in enumerate(rows) if p in row)
                     for p in range(64)}
            for order in (range(64), range(63, -1, -1)):
                calls, charged, reads = scan_cells(rows, order, masks, cell_representatives(rows))
                count, result, (words, splits) = self.check(rows, order, 4096)
                self.assertEqual((charged, tuple(calls)), (count, result))
                self.assertEqual((count, len(result), words, splits), (64*width, 64, 64, 0))
                self.assertEqual((reads, 8*words),
                                 {1: (64, 512), 16: (1024, 512), 64: (64, 512)}[width])

    def test_prior_duplicates_must_consume_the_next_slice(self):
        rows = ((0, 1), (0, 1, 2, 63)) + ((),)*62
        trial = list(packed(encode(rows), (0, 1), 3))
        self.assertEqual(trial[0], (3, (0, 1), (2, 1)))
        self.assertEqual(trial[1], (6, (0, 1, 2, 63), (2, 1)))
        for width in (1, 16, 64):
            for budget in (1, 2, 3, 15, 16, 17, 63, 64, 65):
                self.check(windows(width), (63, 0, 63, 1), budget)

    def test_unsorted_duplicate_and_unrepresentable_use_original(self):
        for bad in ((1, 0), (4, 4), (64,), (-1,), (True,), (2.0,)):
            self.assertIsNone(encode(((),)*63 + (bad,)))
        for bad in (True, -1, 64, 1.0):
            with self.assertRaises(ValueError):
                list(packed(encode(((),)*64), (0, bad), 1))
        for bad in (True, -1, 1 << 64, 1.0):
            with self.assertRaises(ValueError):
                list(packed((0,)*63 + (bad,), (0, 63), 1))

    def test_rebind_while_suspended_and_random_prefixes(self):
        rows = [[0, 4], [4, 63]] + [[] for _ in range(62)]
        replay = packed(encode(rows), (0, 1), 1)
        self.assertEqual(next(replay)[:2], (1, (0,)))
        rows[0][1] = 1
        rows[1].append(2)
        self.assertEqual(list(replay)[-1][:2], (4, (0, 4, 63)))
        self.assertIsNone(encode(rows))
        rng = Random(1807)
        for _ in range(100):
            source = tuple(tuple(sorted(rng.sample(range(64), rng.randrange(65))))
                           for _ in range(64))
            order = tuple(rng.randrange(64) for _ in range(rng.randrange(65)))
            self.check(source, order, rng.randrange(1, 100))


if __name__ == "__main__":
    unittest.main()
