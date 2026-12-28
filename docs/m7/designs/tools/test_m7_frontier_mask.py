"""WS2 selector controls. Run with --report for counts per attempt and peak slice.

Keep the grouped tournament as the default under the hard comparison budget.
A 4,096-bit mask saves label comparisons on narrow frontiers but can rescan a
wide one thousands of times. Switching once saves 66.84% of corridor comparisons
against the tree, below 70%, and concentrates the rebuild in one slice, raising
both fan peaks. The counters do not predict runtime. Charge bit enumeration,
memory accesses and common relaxation and validation work separately.
"""
from array import array
from dataclasses import dataclass
from pathlib import Path
import sys
import unittest

if __package__:
    from .experiments import world
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import world


N = 4096
LIMIT = 17  # At most 16 key comparisons, the price of one dirty group.


@dataclass
class Work:
    comparisons: int = 0
    probes: int = 0
    reads: int = 0
    updates: int = 0
    visits: int = 0
    builds: int = 0


def bits(word):
    while word:
        yield (word & -word).bit_length() - 1
        word &= word - 1


class Active:
    """64 u64 words and one u64 directory of nonempty words, initially empty.

    Charge 65 initialization stores once, then count scan reads and modifying
    read/write pairs separately. The known source never enters this index.
    """

    def __init__(self):
        self.words = array("Q", [0]) * 64
        self.directory = self.size = 0

    def toggle(self, node, work):
        # Called only for first discovery and removal. A decrease changes
        # the backing key in place and leaves the membership bit alone.
        i, bit = divmod(node, 64)
        old = self.words[i]
        new = old ^ (1 << bit)
        self.words[i] = new
        self.size += 1 if new > old else -1
        work.updates += 1
        if not old or not new:
            self.directory ^= 1 << i
            work.updates += 1

    def minimum(self, labels, work):
        work.probes += 1
        work.reads += 1
        winner = None
        for i in bits(self.directory):
            work.reads += 1
            for bit in bits(self.words[i]):
                candidate = labels[64 * i + bit]
                work.visits += 1
                if winner is None:
                    winner = candidate
                else:
                    work.comparisons += 1
                    if candidate < winner:
                        winner = candidate
        return world.EMPTY if winner is None else winner[3]


def mask_slices(graph, goal, hybrid, blocked):
    """Replay a frozen graph independently, keeping a partially expanded row."""
    labels = [world.INF] * N
    labels[0] = (0, 0, 0, 0)
    settled = set()
    active = Active()
    tree = key = None
    node = 0
    while node != world.EMPTY:
        extracted = []
        inspections = 0
        work = Work()
        while node != world.EMPTY and max(len(extracted), inspections) < world.QUOTA:
            dirty = 0
            if key is None:
                key = labels[node]
                extracted.append(key)
                if node == goal:
                    node = world.EMPTY
                    break
                settled.add(node)
                labels[node] = world.INF
                if tree is not None:
                    dirty = 1 << (node // 8)
                elif node:
                    active.toggle(node, work)
                cursor = 0

            row = graph[node]
            room = world.QUOTA - inspections if len(extracted) < world.QUOTA else 0
            stop = min(len(row), cursor + room)
            for index in range(cursor, stop):
                dest, weight, edge = row[index]
                if dest in settled or edge in blocked:
                    continue
                cost, hops, first, _ = key
                new = (cost + weight, hops + 1, first if hops else edge, dest)
                if new < labels[dest]:
                    if tree is not None:
                        dirty |= 1 << (dest // 8)
                    elif labels[dest] == world.INF:
                        active.toggle(dest, work)
                    labels[dest] = new
            inspections += stop - cursor
            cursor = stop
            complete = cursor == len(row)
            # No probe during a partial row. On promotion reuse the mask's
            # workspace and rebuild once from labels, even for a dense fan.
            if hybrid and complete and active is not None and active.size > LIMIT:
                active = None
                tree = world._Winners(labels)
                dirty = (1 << tree.width) - 1
                work.builds += 1
            if tree is not None:
                winner = tree.repair(dirty)
                work.comparisons += tree.comparisons
                tree.comparisons = 0
            if complete:
                node = winner if tree is not None else active.minimum(labels, work)
                key = None
        yield extracted, inspections, work


def cases():
    corridor = [[((i + d) % N, d, 4 * i + j)
                 for j, d in enumerate((9, 3, 2, 1))] for i in range(N)]
    yield "corridor", corridor, N - 1
    fan = [[] for _ in range(N)]
    fan[0] = [(j, 1, j) for j in range(1, N)]
    yield "fan-first", fan, 1
    yield "fan-last", fan, N - 1


def compare(graph, goal, blocked=()):
    scan = list(world._route_slices(graph, goal, False, blocked=blocked))
    tree = list(world._route_slices(graph, goal, True, blocked=blocked))
    # The heap sees the traversable graph. Every sliced implementation still
    # has to inspect the blocked arcs in their original positions.
    open_graph = [[arc for arc in row if arc[2] not in blocked] for row in graph]
    if [key for s in scan for key in s.extracted] != world._heap_order(open_graph, goal):
        raise AssertionError("flat scan disagrees with heap")
    expected = [(s.extracted, s.inspections) for s in scan]
    if [(s.extracted, s.inspections) for s in tree] != expected:
        raise AssertionError("tournament changed slice order")
    rows = {"full": [Work(s.comparisons) for s in scan],
            "tree": [Work(s.comparisons) for s in tree]}
    for hybrid in (False, True):
        steps = list(mask_slices(graph, goal, hybrid, blocked))
        if [(keys, arcs) for keys, arcs, _ in steps] != expected:
            raise AssertionError("mask changed slice order")
        rows["hybrid" if hybrid else "mask"] = [work for _, _, work in steps]
    return rows


class FrontierMask(unittest.TestCase):
    def test_work_per_slice(self):
        totals = {"corridor": (16_769_025, 98_647, 32_709, 32_709),
                  "fan-first": (4_095, 4_127, 4_094, 4_095),
                  "fan-last": (16_769_025, 69_631, 8_382_465, 69_599)}
        word_cost = {"corridor": (8_694, 8_316), "fan-first": (65, 4_159),
                     "fan-last": (137_151, 8_316)}
        for name, graph, goal in cases():
            with self.subTest(name=name):
                rows = compare(graph, goal)
                self.assertEqual(tuple(sum(s.comparisons for s in steps)
                                       for steps in rows.values()), totals[name])
                self.assertEqual((sum(s.reads for s in rows["mask"]),
                                  sum(s.updates for s in rows["mask"])), word_cost[name])
                self.assertLessEqual(sum(s.builds for s in rows["hybrid"]), 1)
                for step in rows["mask"] + rows["hybrid"]:
                    # A carried row may finish before all 1,800 new rows.
                    # At least the source has settled before the first probe.
                    # Each insertion/removal touches at most two words.
                    self.assertLessEqual(step.probes, world.QUOTA + 1)
                    self.assertLessEqual(step.reads, 65 * step.probes)
                    self.assertLessEqual(step.visits, (N - 1) * step.probes)
                    self.assertLessEqual(step.updates, 4 * world.QUOTA)
                for step in rows["mask"]:
                    self.assertLessEqual(step.comparisons, (N - 2) * step.probes)
                for step in rows["hybrid"]:
                    # Each completed sparse row costs <=16. Charge it to
                    # its extraction, plus one resumed row. Tree repairs
                    # charge only later extractions and improved arcs. One
                    # promotion adds 4,095. Restore rebuilds are off-step.
                    bound = 16 * (2 * world.QUOTA + 1) + N - 1
                    self.assertLessEqual(step.comparisons, bound)
                    self.assertLessEqual(bound, 65_536)
                    self.assertLessEqual(step.reads, (LIMIT + 1) * step.probes)
                    self.assertLessEqual(step.visits, LIMIT * step.probes)
                if name == "fan-last":
                    # Finish the source, then expand 1,800 empty rows.
                    peak = rows["mask"][2]
                    self.assertEqual(peak.probes, world.QUOTA + 1)
                    self.assertEqual(peak.comparisons, sum(range(2294, 4095)))
                    self.assertGreater(peak.comparisons, 65_536)
                    self.assertGreater(rows["hybrid"][2].comparisons,
                                       rows["tree"][2].comparisons)

    def test_promotion_preserves_existing_keys_and_subsequent_decreases(self):
        graph = [[] for _ in range(N)]
        graph[0] = [(64 * i, i, i) for i in range(1, 18)]
        graph[64] = [(1, 1, 18), (2, 1, 19)]  # 16 survivors + 2 new.
        graph[1] = [(64 * 17, 0, 20)]
        step, = compare(graph, 64 * 17)["hybrid"]
        self.assertEqual((step.probes, step.visits, step.reads), (1, 17, 18))
        self.assertEqual(step.builds, 1)

    def test_decrease_after_yield_and_tied_unreachable(self):
        graph = [[] for _ in range(N)]
        graph[0] = [(1, 2, 10), (1, 2, 7), (64, 1, 8)]
        graph[64] = [(4095, 1, 9), (65, 3, 11)] + [
            (65, 4, i) for i in range(12, 1807)] + [(65, 1, 1807)]
        for blocked in ((), (1807,)):
            rows = compare(graph, 2, blocked)
            self.assertEqual([s.probes for s in rows["mask"]], [1, 4])
            self.assertEqual(rows["mask"][0].reads, 3)
            self.assertEqual(rows["mask"][0].updates, 10)


if __name__ == "__main__":
    if sys.argv[1:] == ["--report"]:
        print("Peak is comparisons per slice. Probes through visits count only mask work.")
        print("Reads include the directory. Updates are modifying word read/write pairs.")
        print("Mask and hybrid additionally initialize 65 words per attempt.")
        print("case       selector    comparisons    peak  probes   reads  updates   visits")
        for name, graph, goal in cases():
            for method, steps in compare(graph, goal).items():
                print(f"{name:10} {method:8} {sum(s.comparisons for s in steps):14}"
                      f"{max(s.comparisons for s in steps):8} {sum(s.probes for s in steps):7}"
                      f"{sum(s.reads for s in steps):8} {sum(s.updates for s in steps):8}"
                      f"{sum(s.visits for s in steps):9}")
    else:
        unittest.main()
