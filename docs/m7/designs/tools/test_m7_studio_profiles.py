"""D20/D41. Committed edits overtaking PIE and per-request LiveLink results.

Resolved, immutable inputs. No I/O, asset decoding, digest or device timing.
Use --benchmark to compare host bookkeeping on one successful push.
"""
from bisect import bisect_left
from pathlib import Path
from random import Random
from statistics import median
import sys
from time import process_time_ns
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_studio_remount as mount
    from . import test_m7_held_reload as gate
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_studio_remount as mount
    import test_m7_held_reload as gate


def between(active, target):
    """Pinned source directories in one validated ordinal and lookup context."""
    if type(target) is not tuple or len(target) != len(active.sources):
        raise ValueError("incomplete directory")
    for page, (old, new) in enumerate(zip(active.sources, target)):
        if old is not new:
            if type(new) is not tuple or len(new) != 64:
                raise ValueError("incomplete page")
            yield from enumerate(new, page * 64)


class Work(NamedTuple):
    asset: bytes
    kind: int
    generation: int
    remove: bool = False


class Batch:
    """One owner. Object identity models the exact request and pinned job tokens."""

    def __init__(self, roster):
        if type(roster) is not tuple:
            raise ValueError("expected an immutable roster")
        last = b""
        for row in roster:
            if (type(row) is not Work or type(row.asset) is not bytes or len(row.asset) != 16
                    or row.asset <= last or type(row.kind) is not int
                    or not (1 <= row.kind <= 42 or 64 <= row.kind <= 98)
                    or type(row.generation) is not int or not 0 <= row.generation < 2**64
                    or type(row.remove) is not bool):
                raise ValueError("invalid roster")
            last = row.asset
        self.roster = roster
        self.left = len(roster)
        self.done = bytearray(self.left)
        self.closed = False

    def record(self, owner, i, job, success):
        if (self.closed or owner is not self or type(i) is not int or not 0 <= i < len(self.roster)
                or job is not self.roster[i] or type(success) is not bool or self.done[i]):
            return False
        self.done[i] = 1
        self.left -= 1
        if not success:
            self.closed = True
        return True

    def publish(self, current, history):
        # The writer owns history exclusively and rechecks the active request at the cut.
        if self is not current:
            self.closed = True
        if self.closed or self.left:
            return None
        self.closed = True
        if len(self.roster) <= 1:
            for row in self.roster:
                replace(history, row)
            return self.roster, history
        # Avoid copying a long status list for sparse edits to known entries.
        if len(self.roster) * len(history).bit_length() <= len(history):
            slots = []
            for row in self.roster:
                i = bisect_left(history, (row.asset,))
                if row.remove or i == len(history) or history[i].asset != row.asset:
                    break
                slots.append(i)
            else:
                for i, row in zip(slots, self.roster):
                    history[i] = row
                return self.roster, history
        merged = []
        pos = 0
        for row in self.roster:
            while pos < len(history) and history[pos].asset < row.asset:
                merged.append(history[pos])
                pos += 1
            if pos < len(history) and history[pos].asset == row.asset:
                pos += 1
            if not row.remove:
                merged.append(row)
        merged.extend(history[pos:])
        return self.roster, merged


def replace(history, row):
    i = bisect_left(history, (row.asset,))
    present = i < len(history) and history[i].asset == row.asset
    if row.remove:
        if present:
            del history[i]
    elif present:
        history[i] = row
    else:
        history.insert(i, row)
    return len(history) - i - 1 if not present and not row.remove else 0


def control(rows, order, history):
    """Successful M6 tracker shape, one push. Count retain visits and insert shifts."""
    results = []
    visits = shifts = 0
    for i in order:
        row = rows[i]
        shifts += replace(history, row)
        visits += len(results)
        results = [old for old in results if old.asset != row.asset]
        results.append(row)
    return results, history, visits, shifts


def tracked(rows, order, history):
    batch = Batch(rows)
    for i in order:
        batch.record(batch, i, rows[i], True)
    return batch.publish(batch, history)


def work(i, generation=1, remove=False):
    return Work(i.to_bytes(16, "big"), 2, generation, remove)


class StudioProfiles(unittest.TestCase):
    def test_superseded_preview_includes_both_committed_edits(self):
        rows = mount.fixture()
        rows[1001] = None
        ui = mount.Preview(mount.build(rows))
        base = ui.active
        first = [(mount.TEXTURES, mount.Source(3, b"texels"))]
        second = [(1000, None), (1001, rows[1000])]
        b = mount.studio._patch(base.sources, first)
        pending = ui.stage(base, between(base, b))
        c = mount.studio._patch(b, second)
        target = ui.stage(base, between(base, c))
        self.assertFalse(ui.activate(pending))
        self.assertTrue(ui.activate(target))
        for key, value in first + second:
            rows[key] = value
        self.assertEqual(ui.active, mount.build(rows, reuse=False))
        missed = mount.edit(base, second).snapshot.tree
        self.assertEqual([i for i in range(mount.CELLS)
                          if mount.at(missed.cells, i) != mount.at(ui.active.tree.cells, i)],
                         list(range(8)))
        self.assertEqual(len(base.sources), 192)
        self.assertEqual(len(list(between(base, c))), 128)
        self.assertEqual(target[1].dirty, {mount.TEXTURES, mount.CELLS, mount.CELLS+1,
                                          *range(8), 1000, 1001})
        # If B won the cut, no A-based list may install C. Restage from B.
        other = mount.Preview(base)
        self.assertTrue(other.activate(other.stage(base, between(base, b))))
        with self.assertRaisesRegex(ValueError, "stale base"):
            other.stage(base, between(base, c))
        retry = other.stage(other.active, between(other.active, c))
        self.assertEqual(retry[1].dirty, {1000, 1001})
        self.assertTrue(other.activate(retry))
        self.assertEqual(other.active, ui.active)

    def test_undo_gap_and_dense_source_directories(self):
        rows = mount.fixture()
        ui = mount.Preview(mount.build(rows))
        base = ui.active
        b = mount.studio._patch(base.sources, [(0, None)])
        c = mount.studio._patch(b, [(0, rows[0])])
        ticket = ui.stage(base, between(base, c))
        self.assertTrue(ui.activate(ticket))
        self.assertIsNot(ui.active, base)
        self.assertIs(ui.active.tree, base.tree)
        self.assertEqual(ticket[1].hashes, 0)
        for bad in (b[:-1], b[:-1] + ((),), list(b), b[:-1] + (list(b[-1]),)):
            with self.assertRaises(ValueError):
                ui.stage(ui.active, between(ui.active, bad))
        # All pages differ. Full discovery in edit must still match a fresh build.
        dense = mount.studio._patch(c, mount.edits(rows, range(len(rows))))
        ticket = ui.stage(ui.active, between(ui.active, dense))
        fresh = ui.stage(ui.active, [], replacement=(row for page in dense for row in page))
        self.assertEqual(ticket[1].path, "scan")
        self.assertEqual(ticket[1][:3], fresh[1][:3])
        self.assertFalse(ui.activate(ticket))
        self.assertTrue(ui.activate(fresh))

    def test_overlapping_pushes_and_unrelated_streaming(self):
        rows = (work(1), work(2))
        old, pending = Batch(rows), Batch(rows)
        foreign = Batch((work(9),))
        history = [work(2, 0)]
        for bad in (-1, False, 0.0, 2):
            self.assertFalse(pending.record(pending, bad, rows[0], True))
        for owner, job, result in ((old, rows[0], True), (foreign, rows[0], False),
                                   (pending, rows[1], True), (pending, work(1), True),
                                   (pending, rows[0], 1)):
            self.assertFalse(pending.record(owner, 0, job, result))
        self.assertTrue(pending.record(pending, 1, rows[1], True))
        self.assertFalse(pending.record(pending, 1, rows[1], False))
        self.assertIsNone(pending.publish(pending, history))
        self.assertTrue(old.record(old, 1, rows[1], True))
        self.assertTrue(old.record(old, 0, rows[0], False))
        self.assertFalse(old.record(old, 0, rows[0], True))
        self.assertIsNone(old.publish(old, history))
        self.assertEqual(history, [work(2, 0)])
        self.assertTrue(pending.record(pending, 0, rows[0], True))
        stale = Batch(rows)
        for i, row in enumerate(rows):
            self.assertTrue(stale.record(stale, i, row, True))
        self.assertIsNone(stale.publish(pending, history))
        self.assertIsNone(stale.publish(stale, history))
        # An independent commit after registration must survive the status merge.
        history.append(work(4))
        self.assertEqual(pending.publish(pending, history), (rows, [*rows, work(4)]))
        self.assertIsNone(pending.publish(pending, history))
        self.assertEqual(foreign.left, 1)
        # Pack readiness cannot stand in for a gameplay carry or first draw.
        receipts = [("pack", gate.TARGET, 5), ("persisted", gate.TARGET, 20),
                    ("present", gate.TARGET, 30), ("tick", gate.TARGET, 80)]
        for missing in ("present", "tick", "persisted", None):
            observed = [r for r in receipts if r[0] != missing]
            self.assertEqual(gate.s38(200, {"tick"}, observed, True), "miss" if missing else "pass")

    def test_reverse_arrival_and_mixed_status_updates(self):
        rows = tuple(map(work, range(4096)))
        order = range(len(rows)-1, -1, -1)
        results, status = tracked(rows, order, [])
        self.assertEqual((results, status), (rows, list(rows)))
        # Check the control by enumeration on a smaller reverse run.
        self.assertEqual(control(rows, range(63, -1, -1), [])[2:], (2016, 2016))
        self.assertEqual(control(rows, range(64), [])[2:], (2016, 0))
        self.assertEqual(sum(order), 8_386_560)
        rng = Random(20)
        expected = {row.asset: row for row in status}
        for generation, n in enumerate((0, 1, 2, 64, 1024, 5000, 1), 2):
            edits = tuple(work(i, generation, bool(rng.randrange(2)))
                          for i in sorted(rng.sample(range(5000), n)))
            results, status = tracked(edits, rng.sample(range(n), n), status)
            for row in edits:
                if row.remove:
                    expected.pop(row.asset, None)
                else:
                    expected[row.asset] = row
            self.assertEqual(results, edits)
            self.assertEqual(status, sorted(expected.values()))

    def test_sparse_replacement_and_late_insertion(self):
        history = list(map(work, range(4096)))
        for n in (0, 1, 64):
            rows = tuple(work(i, 2) for i in range(n))
            self.assertIs(tracked(rows, range(n), history)[1], history)
            self.assertEqual(history[:n], list(rows))
        old = history.copy()
        rows = (work(1, 3), work(5000, 3))
        _, updated = tracked(rows, [1, 0], history)
        self.assertEqual(history, old)
        self.assertEqual(updated, [old[0], rows[0], *old[2:], rows[1]])

    def test_bad_rows_rejected_before_dispatch(self):
        a = work(1)
        for rows in ([a], (a, a), (a, work(0)), (a._replace(asset=b""),), (a._replace(kind=43),),
                     (work(1, True),), (work(1, 2**64),), (work(1, 1, 0),)):
            with self.assertRaises(ValueError):
                Batch(rows)


def benchmark():
    print("jobs initial_status_rows control_us tracked_us")
    for n, warm in ((1, False), (64, False), (64, True), (4096, False)):
        rows = tuple(work(i, 2) for i in range(n))
        initial = list(map(work, range(4096))) if warm else []
        order = range(n-1, -1, -1)
        costs = [[], []]
        repeats = max(1, 1024 // n)
        for turn in range(8):
            for i in (turn % 2, 1 - turn % 2):
                method = (control, tracked)[i]
                histories = [initial.copy() for _ in range(repeats)]
                start = process_time_ns()
                for history in histories:
                    result = method(rows, order, history)
                elapsed = process_time_ns() - start
                if turn >= 2:
                    costs[i].append(elapsed / repeats / 1000)
                if (sorted(result[0]) != list(rows) or result[1] != [*rows, *initial[n:]]
                        or (not i and result[2:] != (sum(order), 0 if warm else sum(order)))):
                    raise AssertionError("incomplete generation")
        print(n, len(initial), *map(median, costs))


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
